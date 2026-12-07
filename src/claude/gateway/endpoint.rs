//! `gateway serve --http`: the gateway as one address on this computer that any MCP client
//! can use (MCP Streamable HTTP, without sessions). It listens on 127.0.0.1 only, at
//! `/mcp/KEY`; the key comes from `gateway/address.json`, read for every request, so a new
//! key works at once and the old one stops.
//!
//! What it refuses, and why:
//! - a request with an `Origin` header: a web page must never reach it, and MCP clients send
//!   none. No CORS header is ever sent;
//! - a `Host` other than `127.0.0.1:PORT` or `localhost:PORT`: a web page could otherwise
//!   reach it through a name that points at 127.0.0.1;
//! - a wrong or missing key: 404, the same as any other path, with no hint.

use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, StatusCode};

use super::Ctx;
use super::address::Address;
use super::serve::{self, Core, Step};
use crate::ui;

/// The largest request body taken.
pub const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Settings {
    pub core: serve::Settings,
    /// How often an open event stream gets a comment line, so a client that is gone shows.
    pub keep_alive: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            core: serve::Settings::default(),
            keep_alive: Duration::from_secs(15),
        }
    }
}

/// The open event streams: one sender per stream.
#[derive(Default)]
struct Streams {
    senders: Mutex<Vec<Sender<String>>>,
    /// Held by every stream while it runs, so its strong count tells how many do.
    live: Arc<()>,
}

impl Streams {
    /// A new stream: what it gets, and a token it holds while it runs.
    fn open(&self) -> (Receiver<String>, Arc<()>) {
        let (sender, receiver) = channel();
        self.lock().push(sender);
        (receiver, self.live.clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Sender<String>>> {
        self.senders
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Send `message` to every open stream, and forget the ones that are gone.
    fn broadcast(&self, message: &Value) {
        let text = message.to_string();
        self.lock()
            .retain(|sender| sender.send(text.clone()).is_ok());
    }

    fn count(&self) -> usize {
        Arc::strong_count(&self.live) - 1
    }

    fn close_all(&self) {
        self.lock().clear();
    }
}

/// The key of the address. The file is read for every request: it is small, and a new key
/// then works at once and the old one stops, whatever the file system's clock does.
struct Key {
    home: PathBuf,
}

impl Key {
    /// Whether `given` is the key, compared in constant time.
    fn matches(&self, given: &str) -> bool {
        let Ok(Some(address)) = Address::load(&self.home) else {
            return false;
        };
        same(address.token.as_bytes(), given.as_bytes())
    }
}

/// Equal or not, in a time that depends on neither: both are hashed first, so even their
/// lengths do not show.
fn same(a: &[u8], b: &[u8]) -> bool {
    let a = Sha256::digest(a);
    let b = Sha256::digest(b);
    a.iter()
        .zip(b.iter())
        .fold(0u8, |diff, (x, y)| diff | (x ^ y))
        == 0
}

/// Stops a running [`Endpoint`] from another thread.
#[derive(Clone)]
pub struct Handle {
    stop: Arc<AtomicBool>,
    streams: Arc<Streams>,
}

impl Handle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.streams.close_all();
    }

    /// How many event streams are open now.
    pub fn streams(&self) -> usize {
        self.streams.count()
    }
}

pub struct Endpoint {
    server: tiny_http::Server,
    port: u16,
    shared: Arc<Shared>,
    handle: Handle,
}

struct Shared {
    core: Core,
    key: Key,
    port: u16,
    streams: Arc<Streams>,
    keep_alive: Duration,
}

pub fn port_taken(port: u16) -> anyhow::Error {
    ui::reasoned(
        "port_taken",
        format!(
            "Port {port} on this computer is in use by another program. Pick another one with chatkeep claude gateway address port PORT."
        ),
    )
}

impl Endpoint {
    /// Listen on `port` of 127.0.0.1; port 0 takes a free one.
    pub fn bind(ctx: Ctx, port: u16, settings: Settings) -> Result<Endpoint> {
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(listener) => listener,
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                return Err(port_taken(port));
            }
            Err(err) => {
                return Err(ui::reasoned(
                    "port_unavailable",
                    format!("chatkeep cannot listen on port {port} of this computer: {err}."),
                ));
            }
        };
        let port = listener.local_addr()?.port();
        let server = tiny_http::Server::from_listener(listener, None)
            .map_err(|err| anyhow::anyhow!("chatkeep cannot listen on port {port}: {err}"))?;
        let streams = Arc::new(Streams::default());
        let notify = {
            let streams = streams.clone();
            Box::new(move |message: &Value| streams.broadcast(message))
        };
        let key = Key {
            home: ctx.home.clone(),
        };
        let core = Core::start(ctx, settings.core, false, notify);
        let handle = Handle {
            stop: Arc::new(AtomicBool::new(false)),
            streams: streams.clone(),
        };
        Ok(Endpoint {
            server,
            port,
            shared: Arc::new(Shared {
                core,
                key,
                port,
                streams,
                keep_alive: settings.keep_alive,
            }),
            handle,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn handle(&self) -> Handle {
        self.handle.clone()
    }

    /// Answer requests, each on its own thread, until the handle stops it.
    pub fn run(self) {
        while !self.handle.stop.load(Ordering::SeqCst) {
            let request = match self.server.recv_timeout(Duration::from_millis(200)) {
                Ok(Some(request)) => request,
                Ok(None) => continue,
                Err(_) => break,
            };
            let shared = self.shared.clone();
            std::thread::spawn(move || handle(&shared, request));
        }
        self.shared.core.stop();
        self.shared.streams.close_all();
    }
}

fn header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.as_str())
}

fn make_header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a valid header")
}

fn empty(request: Request, status: u16) {
    let _ = request.respond(Response::empty(StatusCode(status)));
}

fn not_allowed(request: Request, allow: &str) {
    let response = Response::empty(StatusCode(405)).with_header(make_header("Allow", allow));
    let _ = request.respond(response);
}

fn send_json(request: Request, status: u16, body: &Value) {
    let response = Response::from_string(body.to_string())
        .with_status_code(StatusCode(status))
        .with_header(make_header("Content-Type", "application/json"));
    let _ = request.respond(response);
}

fn host_allowed(request: &Request, port: u16) -> bool {
    let Some(host) = header(request, "Host") else {
        return false;
    };
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")]
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn handle(shared: &Shared, request: Request) {
    if header(&request, "Origin").is_some() || !host_allowed(&request, shared.port) {
        return empty(request, 403);
    }
    let path = request
        .url()
        .split('?')
        .next()
        .unwrap_or_default()
        .to_string();
    if path == "/health" {
        if *request.method() != Method::Get {
            return not_allowed(request, "GET");
        }
        return send_json(
            request,
            200,
            &json!({"name": "chatkeep", "version": env!("CARGO_PKG_VERSION")}),
        );
    }
    let Some(given) = path.strip_prefix("/mcp/") else {
        return empty(request, 404);
    };
    if !shared.key.matches(given) {
        return empty(request, 404);
    }
    if let Some(version) = header(&request, "MCP-Protocol-Version")
        && !serve::VERSIONS.contains(&version)
    {
        return send_json(
            request,
            400,
            &serve::error(
                Value::Null,
                serve::INVALID_REQUEST,
                "Unsupported MCP-Protocol-Version",
            ),
        );
    }
    match request.method() {
        Method::Post => post(shared, request),
        Method::Get => stream(shared, request),
        _ => not_allowed(request, "GET, POST"),
    }
}

fn post(shared: &Shared, mut request: Request) {
    if request
        .body_length()
        .is_some_and(|length| length > MAX_BODY)
    {
        return empty(request, 413);
    }
    let mut body = Vec::new();
    if request
        .as_reader()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut body)
        .is_err()
    {
        return empty(request, 400);
    }
    if body.len() > MAX_BODY {
        return empty(request, 413);
    }
    let text = String::from_utf8_lossy(&body);
    match shared.core.step(text.trim()) {
        Step::Reply(message) => send_json(request, 200, &message),
        Step::Refused(message) => send_json(request, 400, &message),
        Step::Quiet => empty(request, 202),
        Step::Call { id, params } => {
            let message = shared.core.call(id, &params);
            send_json(request, 200, &message);
        }
    }
}

/// An event stream that carries what the server sends by itself, until the client goes.
fn stream(shared: &Shared, request: Request) {
    let accepts = header(&request, "Accept")
        .is_some_and(|accept| accept.to_ascii_lowercase().contains("text/event-stream"));
    if !accepts {
        return empty(request, 406);
    }
    let (messages, _live) = shared.streams.open();
    let mut out = request.into_writer();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n: open\n\n";
    if write_all(&mut out, head).is_err() {
        return;
    }
    loop {
        let text = match messages.recv_timeout(shared.keep_alive) {
            Ok(message) => format!("event: message\ndata: {message}\n\n"),
            Err(RecvTimeoutError::Timeout) => ": keep-alive\n\n".to_string(),
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if write_all(&mut out, &text).is_err() {
            return;
        }
    }
}

fn write_all(out: &mut Box<dyn Write + Send>, text: &str) -> std::io::Result<()> {
    out.write_all(text.as_bytes())?;
    out.flush()
}
