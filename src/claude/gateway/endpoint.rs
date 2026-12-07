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
//!
//! Every request at the address, refused or not, gets a line in the traffic log (see
//! [`traffic`](super::traffic)), written before the answer goes out. Notifications, the event
//! stream and `/health` get none.

use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, StatusCode};

use super::Ctx;
use super::address::Address;
use super::serve::{self, Called, Core, Step};
use super::traffic::{self, Entry, Kind, Target};
use crate::ui;

/// The largest request body taken.
pub const MAX_BODY: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Settings {
    pub core: serve::Settings,
    /// How often an open event stream gets a comment line, so a client that is gone shows.
    pub keep_alive: Duration,
    /// How long the traffic log may grow.
    pub traffic: traffic::Limits,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            core: serve::Settings::default(),
            keep_alive: Duration::from_secs(15),
            traffic: traffic::Limits::default(),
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
    traffic: traffic::Log,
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
        let traffic = traffic::Log::new(&ctx.home, settings.traffic);
        let core = Core::start(ctx, settings.core, notify);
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
                traffic,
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

/// The reason words of a refused request.
mod refused {
    pub const WRONG_KEY: &str = "wrong_key";
    pub const ORIGIN: &str = "origin";
    pub const HOST: &str = "host";
    pub const METHOD: &str = "method";
    pub const ACCEPT: &str = "accept";
    pub const TOO_LARGE: &str = "too_large";
    pub const PROTOCOL_VERSION: &str = "protocol_version";
    pub const INVALID_JSON: &str = "invalid_json";
}

/// A request as the traffic log sees it: when it came, and the client's own `User-Agent`.
struct Visit {
    at: String,
    arrived: Instant,
    agent: Option<String>,
}

impl Visit {
    fn of(request: &Request) -> Self {
        Self {
            at: traffic::now(),
            arrived: Instant::now(),
            agent: header(request, "User-Agent")
                .and_then(|agent| traffic::clean(agent, traffic::CLIENT_MAX)),
        }
    }
}

/// One line for the traffic log.
struct Line {
    kind: Kind,
    /// A name the request gave itself, before the `User-Agent`.
    client: Option<String>,
    connector: Option<Target>,
    tool: Option<String>,
    reason: Option<&'static str>,
}

impl Line {
    fn of(kind: Kind) -> Self {
        Self {
            kind,
            client: None,
            connector: None,
            tool: None,
            reason: None,
        }
    }

    fn refused(reason: &'static str) -> Self {
        Self {
            reason: Some(reason),
            ..Self::of(Kind::Refused)
        }
    }
}

fn record(shared: &Shared, visit: &Visit, line: Line, status: u16) {
    let entry = Entry {
        at: visit.at.clone(),
        kind: line.kind,
        client: line.client.or_else(|| visit.agent.clone()),
        connector: line.connector,
        tool: line.tool,
        ok: line.reason.is_none(),
        reason: line.reason.map(str::to_string),
        duration_ms: u64::try_from(visit.arrived.elapsed().as_millis()).unwrap_or(u64::MAX),
        status,
    };
    shared.traffic.write(&entry);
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

/// Turn the request away with `status` and no body, and log it.
fn refuse(shared: &Shared, visit: &Visit, request: Request, status: u16, reason: &'static str) {
    record(shared, visit, Line::refused(reason), status);
    empty(request, status);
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
    let visit = Visit::of(&request);
    let path = request
        .url()
        .split('?')
        .next()
        .unwrap_or_default()
        .to_string();
    // The health check is no request at the address: it carries no key and is not logged.
    let health = path == "/health";
    if header(&request, "Origin").is_some() {
        if health {
            return empty(request, 403);
        }
        return refuse(shared, &visit, request, 403, refused::ORIGIN);
    }
    if !host_allowed(&request, shared.port) {
        if health {
            return empty(request, 403);
        }
        return refuse(shared, &visit, request, 403, refused::HOST);
    }
    if health {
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
        return refuse(shared, &visit, request, 404, refused::WRONG_KEY);
    };
    if !shared.key.matches(given) {
        return refuse(shared, &visit, request, 404, refused::WRONG_KEY);
    }
    if let Some(version) = header(&request, "MCP-Protocol-Version")
        && !serve::VERSIONS.contains(&version)
    {
        record(
            shared,
            &visit,
            Line::refused(refused::PROTOCOL_VERSION),
            400,
        );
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
        Method::Post => post(shared, &visit, request),
        Method::Get => stream(shared, &visit, request),
        _ => {
            record(shared, &visit, Line::refused(refused::METHOD), 405);
            not_allowed(request, "GET, POST")
        }
    }
}

/// The name and version a client gives in `initialize`.
fn client_info(message: &Value) -> Option<String> {
    let info = message.get("params")?.get("clientInfo")?;
    let name = info.get("name")?.as_str()?;
    let whole = match info.get("version").and_then(Value::as_str) {
        Some(version) => format!("{name} {version}"),
        None => name.to_string(),
    };
    traffic::clean(&whole, traffic::CLIENT_MAX)
}

fn post(shared: &Shared, visit: &Visit, mut request: Request) {
    if request
        .body_length()
        .is_some_and(|length| length > MAX_BODY)
    {
        return refuse(shared, visit, request, 413, refused::TOO_LARGE);
    }
    let mut body = Vec::new();
    if request
        .as_reader()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut body)
        .is_err()
    {
        return refuse(shared, visit, request, 400, refused::INVALID_JSON);
    }
    if body.len() > MAX_BODY {
        return refuse(shared, visit, request, 413, refused::TOO_LARGE);
    }
    let text = String::from_utf8_lossy(&body);
    let message = match serve::parse(text.trim()) {
        Ok(message) => message,
        Err(refused) => {
            let step = Step::Refused(refused);
            return answer(shared, visit, request, step, Line::of(Kind::Other));
        }
    };
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let line = match method.as_str() {
        "initialize" => Line {
            client: client_info(&message),
            ..Line::of(Kind::Start)
        },
        "tools/list" => Line::of(Kind::List),
        "tools/call" => Line::of(Kind::Call),
        _ => Line::of(Kind::Other),
    };
    let step = shared.core.step_value(message);
    answer(shared, visit, request, step, line)
}

/// Send what the server made of one message, and log it.
fn answer(shared: &Shared, visit: &Visit, request: Request, step: Step, line: Line) {
    match step {
        Step::Reply(message) => {
            let line = Line {
                reason: message
                    .get("error")
                    .is_some()
                    .then_some(serve::UNKNOWN_METHOD),
                ..line
            };
            record(shared, visit, line, 200);
            send_json(request, 200, &message);
        }
        Step::Refused(message) => {
            record(shared, visit, Line::refused(refused::INVALID_JSON), 400);
            send_json(request, 400, &message);
        }
        Step::Quiet => empty(request, 202),
        Step::Call { id, params } => {
            let Called {
                message,
                connector,
                tool,
                reason,
            } = shared.core.call(id, &params);
            let line = Line {
                connector: connector.map(|(key, name)| Target { key, name }),
                tool,
                reason,
                ..line
            };
            record(shared, visit, line, 200);
            send_json(request, 200, &message);
        }
    }
}

/// An event stream that carries what the server sends by itself, until the client goes.
fn stream(shared: &Shared, visit: &Visit, request: Request) {
    let accepts = header(&request, "Accept")
        .is_some_and(|accept| accept.to_ascii_lowercase().contains("text/event-stream"));
    if !accepts {
        return refuse(shared, visit, request, 406, refused::ACCEPT);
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
