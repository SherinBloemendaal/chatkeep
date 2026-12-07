//! The gateway on a fake home: a fake MCP server and a fake sign-in service on 127.0.0.1
//! inside the test, a Keychain in memory, and a browser that follows the sign-in page by
//! itself. Nothing here reaches the real Keychain, a real browser or a real server.

#![cfg(unix)]

mod common;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chatkeep::claude::gateway::address::{self, Address};
use chatkeep::claude::gateway::args::{AddressArgs, GatewayAction, GatewayArgs, LogArgs};
use chatkeep::claude::gateway::endpoint::{self, Endpoint};
use chatkeep::claude::gateway::secrets::{Keychain, Memory, Secret, Tokens, Unsupported};
use chatkeep::claude::gateway::store::{Auth, Connector, State, Store};
use chatkeep::claude::gateway::{self, Ctx, KeyInput, serve, service, tokens, traffic};
use chatkeep::cli::Tools;
use chatkeep::json;
use common::claude_home::Home;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------
// A small HTTP server: one thread per connection, one request per connection.

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string(),
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: String::new(),
        }
    }

    fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).ok()?;
    let url = url::Url::parse(&format!("http://x{target}")).ok()?;
    Some(Request {
        method,
        path: url.path().to_string(),
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "Other",
    }
}

fn serve_http(handler: Arc<dyn Fn(Request) -> Reply + Send + Sync>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let handler = handler.clone();
            std::thread::spawn(move || {
                let Some(request) = read_request(&mut stream) else {
                    return;
                };
                let reply = handler(request);
                let mut head = format!("HTTP/1.1 {} {}\r\n", reply.status, reason(reply.status));
                for (name, value) in &reply.headers {
                    head.push_str(&format!("{name}: {value}\r\n"));
                }
                head.push_str(&format!(
                    "Content-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.body.len()
                ));
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(reply.body.as_bytes());
            });
        }
    });
    base
}

// ---------------------------------------------------------------------------------------
// The fake MCP server and sign-in service, on one origin.

#[derive(Default)]
struct FakeState {
    // MCP
    require_auth: bool,
    valid_tokens: Vec<String>,
    key: Option<String>,
    sse: bool,
    sessions: Vec<String>,
    drop_next: bool,
    initializes: usize,
    methods: Vec<String>,
    auth_seen: Vec<String>,
    tools: Vec<Value>,
    list_delay_ms: u64,
    // Sign-in
    prm: bool,
    prm_resource: Option<String>,
    challenge_metadata: bool,
    as_meta: bool,
    registration: bool,
    registrations: usize,
    codes: BTreeMap<String, (String, String, String)>,
    refresh_tokens: Vec<String>,
    refreshes: usize,
    refresh_delay_ms: u64,
    omit_refresh: bool,
    refuse_refresh: bool,
    busy_refresh: bool,
    expires_in: i64,
    issued: usize,
    exchanges: usize,
}

#[derive(Clone)]
struct Fake {
    base: String,
    state: Arc<Mutex<FakeState>>,
}

fn sse(message: &Value) -> String {
    format!(
        "event: message\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{{}}}}\n\nevent: message\ndata: {message}\n\n"
    )
}

impl Fake {
    fn start() -> Fake {
        let state = Arc::new(Mutex::new(FakeState {
            prm: true,
            challenge_metadata: true,
            as_meta: true,
            registration: true,
            expires_in: 3600,
            tools: vec![
                json!({"name": "echo", "description": "Says it back", "inputSchema": {"type": "object"}}),
                json!({"name": "slow", "description": "Takes a while", "inputSchema": {"type": "object"}}),
                json!({"name": "fail", "inputSchema": {"type": "object"}}),
            ],
            ..FakeState::default()
        }));
        let base = Arc::new(Mutex::new(String::new()));
        let handler = {
            let state = state.clone();
            let base = base.clone();
            Arc::new(move |request: Request| {
                let base = base.lock().unwrap().clone();
                route(&state, &base, request)
            })
        };
        let url = serve_http(handler);
        *base.lock().unwrap() = url.clone();
        Fake { base: url, state }
    }

    fn mcp(&self) -> String {
        format!("{}/mcp", self.base)
    }

    fn with<T>(&self, change: impl FnOnce(&mut FakeState) -> T) -> T {
        change(&mut self.state.lock().unwrap())
    }
}

fn route(state: &Arc<Mutex<FakeState>>, base: &str, request: Request) -> Reply {
    match (request.method.as_str(), request.path.as_str()) {
        ("POST", "/mcp") => mcp(state, base, request),
        ("GET", "/.well-known/oauth-protected-resource/mcp") => {
            let s = state.lock().unwrap();
            if !s.prm {
                return Reply::empty(404);
            }
            Reply::json(
                200,
                json!({
                    "resource": s.prm_resource.clone().unwrap_or(format!("{base}/mcp")),
                    "authorization_servers": [base],
                    "scopes_supported": ["read", "write"],
                }),
            )
        }
        ("GET", "/.well-known/oauth-authorization-server") => {
            let s = state.lock().unwrap();
            if !s.as_meta {
                return Reply::empty(404);
            }
            let mut meta = json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "code_challenge_methods_supported": ["S256"],
                "authorization_response_iss_parameter_supported": true,
            });
            if s.registration {
                meta["registration_endpoint"] = json!(format!("{base}/register"));
            }
            Reply::json(200, meta)
        }
        ("POST", "/register") => {
            let mut s = state.lock().unwrap();
            s.registrations += 1;
            let body: Value = serde_json::from_str(&request.body).unwrap();
            assert_eq!(body["token_endpoint_auth_method"], "none");
            assert_eq!(body["client_name"], "Chatkeep");
            Reply::json(
                201,
                json!({"client_id": format!("client-{}", s.registrations)}),
            )
        }
        ("POST", "/token") => token(state, request),
        _ => Reply::empty(404),
    }
}

fn token(state: &Arc<Mutex<FakeState>>, request: Request) -> Reply {
    let form: BTreeMap<String, String> = url::form_urlencoded::parse(request.body.as_bytes())
        .into_owned()
        .collect();
    let delay = state.lock().unwrap().refresh_delay_ms;
    if form.get("grant_type").map(String::as_str) == Some("refresh_token") && delay > 0 {
        std::thread::sleep(Duration::from_millis(delay));
    }
    let mut s = state.lock().unwrap();
    match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            s.exchanges += 1;
            let code = form.get("code").cloned().unwrap_or_default();
            let Some((challenge, redirect, client)) = s.codes.remove(&code) else {
                return Reply::json(400, json!({"error": "invalid_grant"}));
            };
            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
            let made = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if made != challenge
                || form.get("redirect_uri") != Some(&redirect)
                || form.get("client_id") != Some(&client)
            {
                return Reply::json(400, json!({"error": "invalid_grant"}));
            }
            s.issued += 1;
            let access = format!("at-{}", s.issued);
            let refresh = format!("rt-{}", s.issued);
            s.valid_tokens.push(access.clone());
            s.refresh_tokens = vec![refresh.clone()];
            Reply::json(
                200,
                json!({"access_token": access, "refresh_token": refresh, "token_type": "Bearer", "expires_in": s.expires_in}),
            )
        }
        Some("refresh_token") => {
            s.refreshes += 1;
            let given = form.get("refresh_token").cloned().unwrap_or_default();
            if s.busy_refresh {
                return Reply::json(429, json!({"error": "slow_down"}));
            }
            if s.refuse_refresh || !s.refresh_tokens.contains(&given) {
                return Reply::json(400, json!({"error": "invalid_grant"}));
            }
            s.issued += 1;
            let access = format!("at-{}", s.issued);
            s.valid_tokens.push(access.clone());
            let mut answer =
                json!({"access_token": access, "token_type": "bearer", "expires_in": s.expires_in});
            if !s.omit_refresh {
                // Rotation: the old refresh token stops working.
                let refresh = format!("rt-{}", s.issued);
                s.refresh_tokens = vec![refresh.clone()];
                answer["refresh_token"] = json!(refresh);
            }
            Reply::json(200, answer)
        }
        _ => Reply::json(400, json!({"error": "unsupported_grant_type"})),
    }
}

fn mcp(state: &Arc<Mutex<FakeState>>, base: &str, request: Request) -> Reply {
    let message: Value = serde_json::from_str(&request.body).unwrap_or(Value::Null);
    let method = message["method"].as_str().unwrap_or_default().to_string();
    let auth = request
        .headers
        .get("authorization")
        .cloned()
        .unwrap_or_default();
    let (delay, sse_mode) = {
        let mut s = state.lock().unwrap();
        s.methods.push(method.clone());
        s.auth_seen.push(auth.clone());
        if s.require_auth {
            let token = auth.strip_prefix("Bearer ").unwrap_or_default();
            let ok = s.valid_tokens.iter().any(|t| t == token) || s.key.as_deref() == Some(token);
            if !ok {
                let challenge = if s.challenge_metadata {
                    format!(
                        "Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\", scope=\"read write\""
                    )
                } else {
                    "Bearer".to_string()
                };
                return Reply::empty(401).header("WWW-Authenticate", &challenge);
            }
        }
        (s.list_delay_ms, s.sse)
    };
    let id = message.get("id").cloned();
    if method == "initialize" {
        let mut s = state.lock().unwrap();
        s.initializes += 1;
        let session = format!("s-{}", s.initializes);
        s.sessions.push(session.clone());
        return Reply::json(
            200,
            json!({"jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake", "version": "1"},
            }}),
        )
        .header("Mcp-Session-Id", &session);
    }
    if id.is_none() {
        return Reply::empty(202);
    }
    {
        let mut s = state.lock().unwrap();
        let session = request
            .headers
            .get("mcp-session-id")
            .cloned()
            .unwrap_or_default();
        if !s.sessions.contains(&session) {
            return Reply::empty(404);
        }
        if s.drop_next {
            s.drop_next = false;
            s.sessions.retain(|known| *known != session);
            return Reply::empty(404);
        }
    }
    let result = match method.as_str() {
        "tools/list" => {
            std::thread::sleep(Duration::from_millis(delay));
            json!({"tools": state.lock().unwrap().tools.clone()})
        }
        "tools/call" => match message["params"]["name"].as_str() {
            Some("slow") => {
                std::thread::sleep(Duration::from_millis(1500));
                json!({"content": [{"type": "text", "text": "slow done"}]})
            }
            Some("flop") => {
                json!({"content": [{"type": "text", "text": "flop-answer-5d1e"}], "isError": true})
            }
            Some("whisper") => {
                json!({"content": [{"type": "text", "text": "connector-answer-7f3a"}]})
            }
            Some("echo") => {
                let text = message["params"]["arguments"]["text"].clone();
                json!({
                    "content": [
                        {"type": "text", "text": text},
                        {"type": "image", "data": "aGk=", "mimeType": "image/png"},
                    ],
                    "structuredContent": {"echo": text},
                })
            }
            _ => {
                let answer = json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "boom\nsecond line"}});
                return Reply::json(200, answer);
            }
        },
        _ => {
            let answer =
                json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "nope"}});
            return Reply::json(200, answer);
        }
    };
    let answer = json!({"jsonrpc": "2.0", "id": id, "result": result});
    if sse_mode {
        Reply {
            status: 200,
            headers: vec![("Content-Type".into(), "text/event-stream".into())],
            body: sse(&answer),
        }
    } else {
        Reply::json(200, answer)
    }
}

// ---------------------------------------------------------------------------------------
// A browser that follows the sign-in page by itself.

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Approve,
    /// A page with another state comes first; it must be turned away.
    WrongStateFirst,
    Deny,
    /// From another sign-in service.
    WrongIssuer,
    Never,
}

struct FakeBrowser {
    fake: Fake,
    choice: Choice,
    opened: Arc<Mutex<Vec<BTreeMap<String, String>>>>,
}

impl gateway::Browser for FakeBrowser {
    fn open(&self, page: &str) -> anyhow::Result<()> {
        let url = url::Url::parse(page).unwrap();
        assert_eq!(url.path(), "/authorize");
        let query: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        self.opened.lock().unwrap().push(query.clone());
        if self.choice == Choice::Never {
            return Ok(());
        }
        let redirect = query["redirect_uri"].clone();
        let state = query["state"].clone();
        let fake = self.fake.clone();
        let choice = self.choice;
        std::thread::spawn(move || {
            let get = |url: String| {
                ureq::get(&url)
                    .call()
                    .map(|r| r.status())
                    .unwrap_or_else(|e| match e {
                        ureq::Error::Status(code, _) => code,
                        _ => 0,
                    })
            };
            if choice == Choice::WrongStateFirst {
                assert_eq!(get(format!("{redirect}?code=stolen&state=other")), 400);
                assert_eq!(
                    get(format!(
                        "{}/favicon.ico",
                        redirect.trim_end_matches("/callback")
                    )),
                    404
                );
            }
            let issuer = if choice == Choice::WrongIssuer {
                "https://evil.test".to_string()
            } else {
                fake.base.clone()
            };
            if choice == Choice::Deny {
                get(format!(
                    "{redirect}?error=access_denied&state={state}&iss={issuer}"
                ));
                return;
            }
            let code = format!("code-{}", fake.with(|s| s.codes.len() + s.exchanges + 1));
            fake.with(|s| {
                s.codes.insert(
                    code.clone(),
                    (
                        query["code_challenge"].clone(),
                        redirect.clone(),
                        query["client_id"].clone(),
                    ),
                )
            });
            let callback = url::Url::parse_with_params(
                &redirect,
                &[
                    ("code", code.as_str()),
                    ("state", state.as_str()),
                    ("iss", issuer.as_str()),
                ],
            )
            .unwrap();
            get(callback.to_string());
        });
        Ok(())
    }
}

struct GivenKey(String);

impl KeyInput for GivenKey {
    fn read(&self, _interactive: bool) -> anyhow::Result<String> {
        Ok(self.0.clone())
    }
}

// ---------------------------------------------------------------------------------------

struct Fixture {
    home: Home,
    keychain: Arc<Memory>,
    fake: Fake,
    opened: Arc<Mutex<Vec<BTreeMap<String, String>>>>,
}

impl Fixture {
    fn new() -> Self {
        let mut home = Home::new();
        let keychain = Arc::new(Memory::default());
        home.rt.gateway.keychain = keychain.clone();
        let fake = Fake::start();
        let opened = Arc::new(Mutex::new(Vec::new()));
        let mut fx = Self {
            home,
            keychain,
            fake,
            opened,
        };
        fx.browser(Choice::Approve);
        fx
    }

    fn browser(&mut self, choice: Choice) {
        self.home.rt.gateway.browser = Arc::new(FakeBrowser {
            fake: self.fake.clone(),
            choice,
            opened: self.opened.clone(),
        });
    }

    fn key_input(&mut self, key: &str) {
        self.home.rt.gateway.input = Arc::new(GivenKey(key.to_string()));
    }

    fn ctx(&self) -> Ctx {
        Ctx::of(&self.home.rt)
    }

    fn json(&self, args: &[&str]) -> (Value, i32) {
        let tools = Tools::new(None, Some(self.home.rt.clone()));
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let response = json::respond(&args, || Ok(tools.clone()));
        (response.body, response.code)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (body, code) = self.json(args);
        assert_eq!(code, 0, "{body}");
        body["results"][0]["data"].clone()
    }

    fn reason(&self, args: &[&str]) -> String {
        let (body, code) = self.json(args);
        assert_eq!(code, 1, "{body}");
        assert_eq!(body["error"]["kind"], "failed", "{body}");
        body["error"]["reason"]
            .as_str()
            .unwrap_or("none")
            .to_string()
    }

    fn store(&self) -> Store {
        Store::load(&self.home.rt.layout.chatkeep_home).unwrap()
    }

    fn connector(&self, key: &str) -> Connector {
        self.store().find(key).unwrap().clone()
    }

    /// Add the fake server as `name`, needing a sign-in.
    fn add_protected(&self, name: &str) -> String {
        self.fake.with(|s| s.require_auth = true);
        let data = self.ok(&[
            "claude",
            "gateway",
            "add",
            "-y",
            "--json",
            "--name",
            name,
            "--url",
            &self.fake.mcp(),
        ]);
        data["connector"]["key"].as_str().unwrap().to_string()
    }

    fn signed_in(&self, name: &str) -> String {
        let key = self.add_protected(name);
        self.ok(&[
            "claude", "gateway", "sign-in", "-y", "--json", "--wait", "20", &key,
        ]);
        key
    }

    fn tokens(&self, key: &str) -> Tokens {
        match self.keychain.read(key).unwrap() {
            Some(Secret::Oauth(tokens)) => tokens,
            other => panic!("no sign-in: {other:?}"),
        }
    }

    fn expire(&self, key: &str) {
        let mut tokens = self.tokens(key);
        tokens.expires_at = Some(0);
        self.keychain.write(key, &Secret::Oauth(tokens)).unwrap();
    }
}

fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if check() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{what} did not happen in time");
}

/// A connector in the store as if added and read before, at `url`.
fn stored(fx: &Fixture, key: &str, name: &str, url: &str, auth: Auth, tools: Vec<Value>) {
    Store::update(&fx.home.rt.layout.chatkeep_home, |store| {
        store.connectors.push(Connector {
            key: key.into(),
            name: name.into(),
            url: url.into(),
            auth,
            state: State::Ready,
            enabled: true,
            disabled_tools: Vec::new(),
            tools,
            tools_read_at: Some("2026-12-07T10:00:00Z".into()),
            oauth: None,
            last_error: None,
            added_at: "2026-12-07T10:00:00Z".into(),
        });
        Ok(())
    })
    .unwrap();
}

// ---------------------------------------------------------------------------------------
// Adding and managing.

#[test]
fn add_asks_the_server_once_and_reads_the_tools_of_an_open_one() {
    let fx = Fixture::new();
    let data = fx.ok(&[
        "claude",
        "gateway",
        "add",
        "-y",
        "--json",
        "--name",
        "Docs Server",
        "--url",
        &fx.fake.mcp(),
    ]);
    let connector = &data["connector"];
    assert_eq!(connector["key"], "docs_server");
    assert_eq!(connector["auth"], "none");
    assert_eq!(connector["state"], "ready");
    assert_eq!(connector["listed"], true);
    assert_eq!(connector["tools_total"], 3);
    assert_eq!(connector["tools"][0]["exposed_name"], "docs_server__echo");
    assert_eq!(data["next_step"], Value::Null);
    assert_eq!(fx.keychain.uses(), 0);
    // A dry run asks the server too, and writes nothing.
    let fx2 = Fixture::new();
    fx2.fake.with(|s| s.require_auth = true);
    let dry = fx2.ok(&[
        "claude",
        "gateway",
        "add",
        "-n",
        "--json",
        "--name",
        "Linear",
        "--url",
        &fx2.fake.mcp(),
    ]);
    assert_eq!(dry["connector"]["auth"], "oauth");
    assert_eq!(dry["connector"]["state"], "signed_out");
    assert!(fx2.store().connectors.is_empty());
}

#[test]
fn add_refuses_an_address_it_has_already() {
    let fx = Fixture::new();
    fx.ok(&[
        "claude",
        "gateway",
        "add",
        "-y",
        "--json",
        "--name",
        "One",
        "--url",
        &fx.fake.mcp(),
    ]);
    let again = format!("{}/", fx.fake.mcp());
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "add", "-y", "--json", "--name", "Two", "--url", &again
        ]),
        "duplicate_address"
    );
    assert_eq!(
        fx.reason(&[
            "claude",
            "gateway",
            "add",
            "-y",
            "--json",
            "--name",
            "one",
            "--url",
            "https://other.example.test/mcp",
            "--auth",
            "none"
        ]),
        "name_taken"
    );
    assert_eq!(fx.store().connectors.len(), 1);
}

#[test]
fn add_refuses_what_is_no_safe_address_or_name() {
    let fx = Fixture::new();
    for url in [
        "http://mcp.example.test/mcp",
        "https://me:pw@mcp.example.test/mcp",
        "nothing",
    ] {
        assert_eq!(
            fx.reason(&[
                "claude", "gateway", "add", "-y", "--json", "--name", "X", "--url", url
            ]),
            "bad_address"
        );
    }
    assert_eq!(
        fx.reason(&[
            "claude",
            "gateway",
            "add",
            "-y",
            "--json",
            "--name",
            " ",
            "--url",
            &fx.fake.mcp()
        ]),
        "bad_name"
    );
    // Nothing listens there.
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!(
            "http://127.0.0.1:{}/mcp",
            listener.local_addr().unwrap().port()
        )
    };
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "add", "-y", "--json", "--name", "X", "--url", &closed
        ]),
        "unreachable"
    );
    let wrong = format!("{}/nothing-here", fx.fake.base);
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "add", "-y", "--json", "--name", "X", "--url", &wrong
        ]),
        "bad_answer"
    );
}

#[test]
fn writes_need_a_yes_and_serve_has_no_json() {
    let fx = Fixture::new();
    let (body, code) = fx.json(&[
        "claude",
        "gateway",
        "add",
        "--json",
        "--name",
        "X",
        "--url",
        &fx.fake.mcp(),
    ]);
    assert_eq!(code, 1);
    assert_eq!(body["error"]["kind"], "needs_confirmation");
    let (body, _) = fx.json(&["claude", "gateway", "serve", "--json"]);
    assert_eq!(body["error"]["kind"], "unsupported_in_json");
    // Reads need neither.
    let (body, code) = fx.json(&["claude", "gateway", "ls", "--json"]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["command"], "claude gateway ls");
}

#[test]
fn managing_a_connector_and_its_tools() {
    let fx = Fixture::new();
    fx.ok(&[
        "claude",
        "gateway",
        "add",
        "-y",
        "--json",
        "--name",
        "Docs",
        "--url",
        &fx.fake.mcp(),
    ]);
    let renamed = fx.ok(&[
        "claude", "gateway", "rename", "-y", "--json", "docs", "--name", "Docs EU",
    ]);
    assert_eq!(renamed["connector"]["key"], "docs");
    assert_eq!(renamed["connector"]["prefix"], "docs_eu");
    let off = fx.ok(&["claude", "gateway", "off", "-y", "--json", "docs"]);
    assert_eq!(off["connector"]["listed"], false);
    let on = fx.ok(&["claude", "gateway", "on", "-y", "--json", "Docs EU"]);
    assert_eq!(on["connector"]["enabled"], true);
    let tools = fx.ok(&[
        "claude", "gateway", "tools", "-y", "--json", "docs", "--off", "slow", "fail",
    ]);
    assert_eq!(tools["connector"]["tools_enabled"], 1);
    let only = fx.ok(&[
        "claude", "gateway", "tools", "-y", "--json", "docs", "--only", "slow",
    ]);
    let enabled: Vec<&str> = only["connector"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|tool| tool["enabled"] == true)
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(enabled, ["slow"]);
    let all = fx.ok(&[
        "claude", "gateway", "tools", "-y", "--json", "docs", "--all",
    ]);
    assert_eq!(all["connector"]["tools_enabled"], 3);
    // Showing the tools changes nothing and needs no yes.
    let shown = fx.ok(&["claude", "gateway", "tools", "--json", "docs"]);
    assert_eq!(shown["applied"], json!([]));
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "tools", "-y", "--json", "docs", "--off", "nope"
        ]),
        "unknown_tool"
    );
    assert_eq!(
        fx.reason(&["claude", "gateway", "on", "-y", "--json", "nothing"]),
        "unknown_connector"
    );
    let removed = fx.ok(&["claude", "gateway", "remove", "-y", "--json", "docs"]);
    assert_eq!(removed["connector"], Value::Null);
    assert!(fx.store().connectors.is_empty());
    // Every change was kept in the history, without the address.
    let history = fs::read_to_string(fx.home.rt.layout.history_file()).unwrap();
    assert!(history.contains("claude gateway"), "{history}");
    assert!(!history.contains("127.0.0.1"), "{history}");
}

#[test]
fn ls_says_where_claude_has_the_same_server() {
    let fx = Fixture::new();
    fx.ok(&[
        "claude",
        "gateway",
        "add",
        "-y",
        "--json",
        "--name",
        "Docs",
        "--url",
        &fx.fake.mcp(),
    ]);
    let app = fx.home.rt.layout.desktop_dir.clone().unwrap();
    let records = app
        .join("claude-code-sessions")
        .join("acct-1")
        .join("org-1");
    fs::create_dir_all(&records).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    fs::write(
        records.join("local_one.json"),
        json!({"sessionId": "local_one", "lastActivityAt": now, "remoteMcpServersConfig": [
            {"uuid": "u1", "name": "Docs in Claude", "url": format!("{}/", fx.fake.mcp())}
        ]})
        .to_string(),
    )
    .unwrap();
    let data = fx.ok(&["claude", "gateway", "ls", "--json"]);
    let also = &data["connectors"][0]["also_in_claude"];
    assert_eq!(also[0]["member"], "acct-1/org-1");
    assert_eq!(also[0]["name"], "Docs in Claude");
    assert_eq!(data["keychain"], true);
    // The Claude app no longer starts the gateway: ls says nothing about its settings.
    assert!(data.get("app").is_none(), "{data}");
    assert_eq!(
        data.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["store_path", "keychain", "connectors"]
    );
}

// ---------------------------------------------------------------------------------------
// The entry an older version of chatkeep put in the Claude app's settings.

#[test]
fn install_is_gone() {
    let (body, code) = Fixture::new().json(&["claude", "gateway", "install", "-y", "--json"]);
    assert_eq!(code, 2, "{body}");
    assert_eq!(body["error"]["kind"], "usage");
}

#[test]
fn uninstall_removes_the_old_entry_keeps_every_other_setting_and_makes_a_backup() {
    let fx = Fixture::new();
    let app = fx.home.rt.layout.desktop_dir.clone().unwrap();
    fs::create_dir_all(&app).unwrap();
    let config = app.join("claude_desktop_config.json");
    let original = json!({
        "globalShortcut": "Alt+Space",
        "mcpServers": {
            "books": {"command": "/bin/books", "env": {"KEY": "kept"}},
            "Chatkeep": {"command": "/old/chatkeep", "args": ["claude", "gateway", "serve"]},
        },
        "preferences": {"menuBarEnabled": true},
    });
    let text = serde_json::to_string_pretty(&original).unwrap();
    fs::write(&config, &text).unwrap();
    // Writes need a yes or a dry run.
    let (body, code) = fx.json(&["claude", "gateway", "uninstall", "--json"]);
    assert_eq!(code, 1);
    assert_eq!(body["error"]["kind"], "needs_confirmation");
    let dry = fx.ok(&["claude", "gateway", "uninstall", "-n", "--json"]);
    assert_eq!(dry["title"], "Gateway uninstall");
    assert_eq!(dry["applied"].as_array().unwrap().len(), 1, "{dry}");
    assert_eq!(dry["backup_path"], Value::Null);
    assert_eq!(dry["next_step"], Value::Null);
    assert_eq!(fs::read_to_string(&config).unwrap(), text);
    let data = fx.ok(&["claude", "gateway", "uninstall", "-y", "--json"]);
    assert!(
        data["applied"][0]
            .as_str()
            .unwrap()
            .contains("an older version of chatkeep"),
        "{data}"
    );
    assert!(data.get("app").is_none(), "{data}");
    assert_eq!(data["config_path"], config.to_string_lossy().as_ref());
    assert!(data["next_step"].is_string());
    let written: Value = serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
    assert!(written["mcpServers"].get("Chatkeep").is_none());
    assert_eq!(
        written["mcpServers"]["books"],
        original["mcpServers"]["books"]
    );
    assert_eq!(written["globalShortcut"], original["globalShortcut"]);
    assert_eq!(written["preferences"], original["preferences"]);
    let keys: Vec<&String> = written.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["globalShortcut", "mcpServers", "preferences"]);
    let backup = std::path::PathBuf::from(data["backup_path"].as_str().unwrap());
    assert!(backup.starts_with(&fx.home.rt.layout.chatkeep_home));
    assert_eq!(fs::read_to_string(&backup).unwrap(), text);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        fs::metadata(&config).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Once it is gone there is nothing to remove, and nothing is written.
    let again = fx.ok(&["claude", "gateway", "uninstall", "-y", "--json"]);
    assert_eq!(again["applied"], json!([]));
    assert_eq!(
        again["skipped"],
        json!(["Chatkeep is not in the Claude app's settings: there is nothing to remove"])
    );
    assert_eq!(again["backup_path"], Value::Null);
    assert_eq!(again["next_step"], Value::Null);
}

#[test]
fn uninstall_has_nothing_to_remove_without_settings_or_the_app() {
    let mut fx = Fixture::new();
    let app = fx.home.rt.layout.desktop_dir.clone().unwrap();
    let config = app.join("claude_desktop_config.json");
    // No settings file: nothing to remove, and none is made.
    let data = fx.ok(&["claude", "gateway", "uninstall", "-y", "--json"]);
    assert_eq!(data["applied"], json!([]));
    assert_eq!(data["skipped"].as_array().unwrap().len(), 1, "{data}");
    assert!(!config.exists());
    // No desktop app at all: the same, said plainly.
    fx.home.rt.layout.desktop_dir = None;
    let data = fx.ok(&["claude", "gateway", "uninstall", "-y", "--json"]);
    assert_eq!(data["applied"], json!([]));
    assert_eq!(data["config_path"], Value::Null);
    assert!(
        data["skipped"][0]
            .as_str()
            .unwrap()
            .contains("nothing to remove"),
        "{data}"
    );
}

#[test]
fn uninstall_refuses_settings_it_cannot_read() {
    let fx = Fixture::new();
    let app = fx.home.rt.layout.desktop_dir.clone().unwrap();
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join("claude_desktop_config.json"), "{ broken").unwrap();
    assert_eq!(
        fx.reason(&["claude", "gateway", "uninstall", "-y", "--json"]),
        "config_unreadable"
    );
    assert_eq!(
        fs::read_to_string(app.join("claude_desktop_config.json")).unwrap(),
        "{ broken"
    );
}

// ---------------------------------------------------------------------------------------
// Signing in.

#[test]
fn sign_in_finds_the_service_registers_and_trades_the_code_with_pkce() {
    let mut fx = Fixture::new();
    fx.browser(Choice::WrongStateFirst);
    let key = fx.add_protected("Linear");
    assert_eq!(fx.connector(&key).state, State::SignedOut);
    let dry = fx.ok(&["claude", "gateway", "sign-in", "-n", "--json", &key]);
    assert_eq!(dry["authorization"]["issuer"], fx.fake.base);
    assert_eq!(fx.fake.with(|s| s.registrations), 0);
    let data = fx.ok(&[
        "claude", "gateway", "sign-in", "-y", "--json", "--wait", "20", &key,
    ]);
    assert_eq!(data["authorization"]["scopes"], json!(["read", "write"]));
    assert_eq!(data["authorization"]["renewable"], true);
    assert_eq!(data["authorization"]["reused_registration"], false);
    assert_eq!(data["connector"]["state"], "ready");
    assert_eq!(data["connector"]["tools_total"], 3);
    let opened = fx.opened.lock().unwrap()[0].clone();
    assert_eq!(opened["code_challenge_method"], "S256");
    assert_eq!(opened["resource"], fx.fake.mcp());
    assert_eq!(opened["scope"], "read write");
    assert!(opened["redirect_uri"].starts_with("http://127.0.0.1:"));
    let tokens = fx.tokens(&key);
    assert_eq!(tokens.access_token, "at-1");
    assert_eq!(tokens.client_id, "client-1");
    // The list of connectors holds no secret.
    let raw = fs::read_to_string(chatkeep::claude::gateway::store::path(
        &fx.home.rt.layout.chatkeep_home,
    ))
    .unwrap();
    assert!(!raw.contains("at-1") && !raw.contains("rt-1"), "{raw}");
    assert!(raw.contains("client-1"));
    // Nor does the output.
    assert!(!data.to_string().contains("at-1"));
}

#[test]
fn a_second_sign_in_reuses_the_registration() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    fx.ok(&[
        "claude", "gateway", "sign-in", "-y", "--json", "--wait", "20", &key,
    ]);
    assert_eq!(fx.fake.with(|s| s.registrations), 1);
    let opened = fx.opened.lock().unwrap().clone();
    assert_eq!(opened[0]["redirect_uri"], opened[1]["redirect_uri"]);
    assert_eq!(opened[1]["client_id"], "client-1");
}

#[test]
fn sign_in_finds_the_service_without_a_hint_in_the_challenge() {
    let fx = Fixture::new();
    fx.fake.with(|s| s.challenge_metadata = false);
    let key = fx.signed_in("Linear");
    assert_eq!(fx.connector(&key).state, State::Ready);
}

#[test]
fn sign_in_errors() {
    let mut fx = Fixture::new();
    let key = fx.add_protected("Linear");
    fx.browser(Choice::Deny);
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "sign-in", "-y", "--json", "--wait", "20", &key
        ]),
        "sign_in_refused"
    );
    fx.browser(Choice::WrongIssuer);
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "sign-in", "-y", "--json", "--wait", "20", &key
        ]),
        "sign_in_failed"
    );
    fx.browser(Choice::Never);
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "sign-in", "-y", "--json", "--wait", "1", &key
        ]),
        "sign_in_timeout"
    );
    assert_eq!(fx.connector(&key).state, State::SignedOut);
    assert!(fx.keychain.accounts().is_empty());
    // A resource that names another server is not trusted.
    fx.fake
        .with(|s| s.prm_resource = Some("https://elsewhere.example.test/mcp".into()));
    assert_eq!(
        fx.reason(&["claude", "gateway", "sign-in", "-y", "--json", &key]),
        "sign_in_failed"
    );
    fx.fake.with(|s| s.prm_resource = None);
    // No registration, or no metadata at all: the app asks for a key instead.
    fx.fake.with(|s| s.registration = false);
    assert_eq!(
        fx.reason(&["claude", "gateway", "sign-in", "-y", "--json", &key]),
        "no_sign_in"
    );
    fx.fake.with(|s| {
        s.registration = true;
        s.prm = false;
        s.as_meta = false;
    });
    assert_eq!(
        fx.reason(&["claude", "gateway", "sign-in", "-y", "--json", &key]),
        "no_sign_in"
    );
}

#[test]
fn without_a_keychain_every_sign_in_fails_plainly() {
    let mut fx = Fixture::new();
    let key = fx.add_protected("Linear");
    fx.home.rt.gateway.keychain = Arc::new(Unsupported);
    for args in [
        vec!["claude", "gateway", "sign-in", "-y", "--json", key.as_str()],
        vec!["claude", "gateway", "set-key", "-y", "--json", key.as_str()],
        vec![
            "claude",
            "gateway",
            "sign-out",
            "-y",
            "--json",
            key.as_str(),
        ],
    ] {
        assert_eq!(fx.reason(&args), "keychain_unavailable");
    }
    let data = fx.ok(&["claude", "gateway", "ls", "--json"]);
    assert_eq!(data["keychain"], false);
}

#[test]
fn a_key_comes_from_stdin_is_checked_and_kept() {
    let mut fx = Fixture::new();
    let key = fx.add_protected("Sentry");
    fx.fake.with(|s| s.key = Some("good-key".into()));
    fx.key_input("bad-key\n");
    assert_eq!(
        fx.reason(&["claude", "gateway", "set-key", "-y", "--json", &key]),
        "key_refused"
    );
    fx.key_input("two words");
    assert_eq!(
        fx.reason(&["claude", "gateway", "set-key", "-y", "--json", &key]),
        "bad_key"
    );
    fx.key_input("good-key\n");
    let data = fx.ok(&["claude", "gateway", "set-key", "-y", "--json", &key]);
    assert_eq!(data["connector"]["auth"], "key");
    assert_eq!(data["connector"]["state"], "ready");
    assert_eq!(data["connector"]["tools_total"], 3);
    assert!(!data.to_string().contains("good-key"));
    assert_eq!(
        fx.keychain.read(&key).unwrap(),
        Some(Secret::Key {
            key: "good-key".into()
        })
    );
    let out = fx.ok(&["claude", "gateway", "sign-out", "-y", "--json", &key]);
    assert_eq!(out["connector"]["state"], "signed_out");
    assert!(fx.keychain.accounts().is_empty());
    assert_eq!(
        fx.reason(&["claude", "gateway", "refresh", "--json", &key]),
        "sign_in_needed"
    );
}

// ---------------------------------------------------------------------------------------
// Renewal.

#[test]
fn an_old_token_is_renewed_and_the_new_refresh_token_kept() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    fx.expire(&key);
    let data = fx.ok(&["claude", "gateway", "refresh", "--json", &key]);
    assert_eq!(data["connectors"][0]["ok"], true);
    assert_eq!(fx.fake.with(|s| s.refreshes), 1);
    let tokens = fx.tokens(&key);
    assert_eq!(tokens.access_token, "at-2");
    assert_eq!(tokens.refresh_token.as_deref(), Some("rt-2"));
    // A server that leaves the refresh token out: the old one is kept.
    fx.fake.with(|s| s.omit_refresh = true);
    fx.expire(&key);
    tokens::access_token(&fx.ctx(), &key, None).unwrap();
    assert_eq!(fx.tokens(&key).refresh_token.as_deref(), Some("rt-2"));
}

#[test]
fn two_processes_renewing_at_once_renew_once() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    fx.expire(&key);
    fx.fake.with(|s| s.refresh_delay_ms = 400);
    // Two contexts that share only the Keychain and the files, as two processes do.
    let ctxs = [fx.ctx(), fx.ctx()];
    let handles: Vec<_> = ctxs
        .into_iter()
        .map(|ctx| {
            let key = key.clone();
            std::thread::spawn(move || tokens::access_token(&ctx, &key, None))
        })
        .collect();
    let got: Vec<String> = handles
        .into_iter()
        .map(|h| h.join().unwrap().unwrap())
        .collect();
    assert_eq!(got[0], got[1]);
    assert_eq!(fx.fake.with(|s| s.refreshes), 1);
    assert_eq!(fx.connector(&key).state, State::Ready);
}

#[test]
fn a_refused_renewal_asks_to_sign_in_again() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    fx.expire(&key);
    fx.fake.with(|s| s.refuse_refresh = true);
    let data = fx.ok(&["claude", "gateway", "refresh", "--json"]);
    assert_eq!(data["connectors"][0]["ok"], false);
    assert_eq!(data["connectors"][0]["reason"], "sign_in_needed");
    assert_eq!(
        data["connectors"][0]["error"],
        "Sign in to Linear again in Chatkeep."
    );
    let connector = fx.connector(&key);
    assert_eq!(connector.state, State::SignInAgain);
    assert!(!connector.listed());
    let listed = fx.ok(&["claude", "gateway", "ls", "--json"]);
    assert_eq!(
        listed["connectors"][0]["last_error"]["reason"],
        "sign_in_needed"
    );
    assert_eq!(listed["connectors"][0]["sign_in"]["renewable"], true);
}

#[test]
fn a_busy_sign_in_service_does_not_end_the_sign_in() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    fx.expire(&key);
    fx.fake.with(|s| s.busy_refresh = true);
    let data = fx.ok(&["claude", "gateway", "refresh", "--json"]);
    assert_eq!(data["connectors"][0]["ok"], false);
    assert_eq!(data["connectors"][0]["reason"], "bad_answer");
    assert_eq!(fx.connector(&key).state, State::Ready);
    // Once the service answers again, the same sign-in is renewed.
    fx.fake.with(|s| s.busy_refresh = false);
    let data = fx.ok(&["claude", "gateway", "refresh", "--json"]);
    assert_eq!(data["connectors"][0]["ok"], true);
    assert_eq!(fx.connector(&key).state, State::Ready);
}

#[test]
fn a_401_renews_once_and_tries_again() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    // The server stops taking the token before it runs out.
    fx.fake.with(|s| s.valid_tokens.clear());
    let data = fx.ok(&["claude", "gateway", "refresh", "--json", &key]);
    assert_eq!(data["connectors"][0]["ok"], true);
    assert_eq!(fx.fake.with(|s| s.refreshes), 1);
    // Refused again after the renewal: the user signs in again.
    fx.fake.with(|s| {
        s.valid_tokens.clear();
        s.refresh_tokens.clear();
    });
    let (body, _) = fx.json(&["claude", "gateway", "refresh", "--json", &key]);
    assert_eq!(body["error"]["reason"], "sign_in_needed");
    assert_eq!(fx.connector(&key).state, State::SignInAgain);
}

// ---------------------------------------------------------------------------------------
// The gateway's address: MCP over HTTP on 127.0.0.1. Every server here listens on a port
// the system picks; the background service is the fake of the test home.

struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
}

/// One HTTP request on its own connection. `Host` is the right one unless `extra` sets it.
fn exchange(port: u16, method: &str, path: &str, extra: &[(&str, &str)], body: &[u8]) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\n");
    if !extra
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        head.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (name, value) in extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    ));
    stream.write_all(head.as_bytes()).unwrap();
    let _ = stream.write_all(body);
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let status: u16 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut headers = BTreeMap::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).unwrap();
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap();
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).unwrap();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    }
}

struct Http {
    port: u16,
    home: std::path::PathBuf,
    handle: endpoint::Handle,
    done: Option<std::thread::JoinHandle<()>>,
}

impl Http {
    fn start(fx: &Fixture) -> Http {
        Http::with(fx, Duration::from_secs(15))
    }

    fn with(fx: &Fixture, keep_alive: Duration) -> Http {
        Http::serving(
            fx,
            endpoint::Settings {
                core: quiet(),
                keep_alive,
                ..endpoint::Settings::default()
            },
        )
    }

    fn serving(fx: &Fixture, settings: endpoint::Settings) -> Http {
        let home = fx.home.rt.layout.chatkeep_home.clone();
        Address::ensure(&home).unwrap();
        let endpoint = Endpoint::bind(fx.ctx(), 0, settings).unwrap();
        let port = endpoint.port();
        let handle = endpoint.handle();
        let done = std::thread::spawn(move || endpoint.run());
        Http {
            port,
            home,
            handle,
            done: Some(done),
        }
    }

    fn token(&self) -> String {
        Address::load(&self.home).unwrap().unwrap().token
    }

    fn path(&self) -> String {
        format!("/mcp/{}", self.token())
    }

    fn post(&self, message: &Value) -> Answer {
        exchange(
            self.port,
            "POST",
            &self.path(),
            &[("Content-Type", "application/json")],
            message.to_string().as_bytes(),
        )
    }

    fn request(&self, id: u64, method: &str, params: Value) -> Value {
        let answer =
            self.post(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        assert_eq!(answer.status, 200, "{}", answer.body);
        assert_eq!(answer.headers["content-type"], "application/json");
        serde_json::from_str(&answer.body).unwrap()
    }

    fn init(&self) {
        let answer = self.request(1, "initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
        assert_eq!(answer["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(
            answer["result"]["capabilities"]["tools"]["listChanged"],
            true
        );
        let quiet = self.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        assert_eq!(quiet.status, 202);
        assert!(quiet.body.is_empty());
    }

    fn tool_names(&self, id: u64) -> Vec<String> {
        self.request(id, "tools/list", json!({}))["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_string())
            .collect()
    }

    /// Open an event stream and read up to its first comment.
    fn open_stream(&self) -> BufReader<TcpStream> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "GET {} HTTP/1.1\r\nHost: localhost:{}\r\nAccept: text/event-stream\r\n\r\n",
            self.path(),
            self.port
        )
        .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("HTTP/1.1 200"), "{line}");
        let mut content_type = String::new();
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).unwrap();
            let header = header.trim_end().to_ascii_lowercase();
            if header.is_empty() {
                break;
            }
            assert!(!header.starts_with("access-control-"), "{header}");
            if let Some(value) = header.strip_prefix("content-type:") {
                content_type = value.trim().to_string();
            }
        }
        assert_eq!(content_type, "text/event-stream");
        let mut open = String::new();
        reader.read_line(&mut open).unwrap();
        assert_eq!(open.trim_end(), ": open");
        let mut blank = String::new();
        reader.read_line(&mut blank).unwrap();
        assert_eq!(blank, "\n");
        reader
    }
}

/// A server that looks at the store often and never refreshes by itself.
fn quiet() -> serve::Settings {
    serve::Settings {
        watch: Duration::from_millis(50),
        refresh_every: None,
        ..serve::Settings::default()
    }
}

impl Drop for Http {
    fn drop(&mut self) {
        self.handle.stop();
        if let Some(done) = self.done.take() {
            done.join().unwrap();
        }
    }
}

/// The next event of a stream, comments left out.
fn next_event(reader: &mut BufReader<TcpStream>) -> Value {
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).unwrap();
        assert!(read > 0, "the stream ended");
        if let Some(data) = line.trim_end().strip_prefix("data: ") {
            return serde_json::from_str(data).unwrap();
        }
    }
}

fn add_docs(fx: &Fixture) {
    fx.ok(&[
        "claude",
        "gateway",
        "add",
        "-y",
        "--json",
        "--name",
        "Docs",
        "--url",
        &fx.fake.mcp(),
    ]);
}

#[test]
fn http_initializes_lists_and_calls_a_connector_for_many_clients_at_once() {
    let fx = Fixture::new();
    add_docs(&fx);
    let http = Http::start(&fx);
    http.init();
    assert_eq!(http.request(2, "ping", json!({}))["result"], json!({}));
    let tools: Vec<String> = http.request(3, "tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(tools, ["docs__echo", "docs__slow", "docs__fail"]);
    // A slow call holds up no other client.
    let slow = {
        let port = http.port;
        let path = http.path();
        std::thread::spawn(move || {
            let answer = exchange(
                port,
                "POST",
                &path,
                &[],
                json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "docs__slow", "arguments": {}}})
                    .to_string()
                    .as_bytes(),
            );
            (Instant::now(), answer)
        })
    };
    std::thread::sleep(Duration::from_millis(200));
    let echo = http.request(
        11,
        "tools/call",
        json!({"name": "docs__echo", "arguments": {"text": "hi"}}),
    );
    let echoed = Instant::now();
    assert_eq!(echo["id"], 11);
    assert_eq!(echo["result"]["structuredContent"], json!({"echo": "hi"}));
    let (slow_done, slow) = slow.join().unwrap();
    assert!(echoed < slow_done, "the quick call waits for no slow one");
    let slow: Value = serde_json::from_str(&slow.body).unwrap();
    assert_eq!(slow["id"], 10);
    assert_eq!(slow["result"]["content"][0]["text"], "slow done");
    let failed = http.request(12, "tools/call", json!({"name": "docs__fail"}));
    assert_eq!(
        failed["result"]["content"][0]["text"],
        "Docs refused: boom second line"
    );
    let unknown = http.request(13, "resources/list", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);
    // An answer of the client is taken like a notification.
    let response = http.post(&json!({"jsonrpc": "2.0", "id": 5, "result": {}}));
    assert_eq!(response.status, 202);
    // No session is ever handed out.
    let answer =
        http.post(&json!({"jsonrpc": "2.0", "id": 14, "method": "initialize", "params": {}}));
    assert!(!answer.headers.contains_key("mcp-session-id"));
}

#[test]
fn http_refuses_a_wrong_key_a_web_page_and_a_foreign_host() {
    let fx = Fixture::new();
    let http = Http::start(&fx);
    let token = http.token();
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    let ok = exchange(http.port, "POST", &http.path(), &[], ping.as_bytes());
    assert_eq!(ok.status, 200);
    // A wrong or missing key looks like any other unknown path.
    let mut wrong = token.clone();
    wrong.replace_range(0..1, if token.starts_with('A') { "B" } else { "A" });
    for path in [
        format!("/mcp/{wrong}"),
        format!("/mcp/{}", &token[..20]),
        "/mcp/".to_string(),
        "/mcp".to_string(),
        "/".to_string(),
        format!("/other/{token}"),
    ] {
        let answer = exchange(http.port, "POST", &path, &[], ping.as_bytes());
        assert_eq!(answer.status, 404, "{path}");
        assert!(answer.body.is_empty(), "{path}: {}", answer.body);
    }
    // A web page sends an Origin; it never gets through, not even to a preflight.
    for method in ["POST", "GET", "OPTIONS"] {
        let answer = exchange(
            http.port,
            method,
            &http.path(),
            &[("Origin", "https://evil.example")],
            ping.as_bytes(),
        );
        assert_eq!(answer.status, 403, "{method}");
        assert!(
            answer
                .headers
                .keys()
                .all(|name| !name.starts_with("access-control-")),
            "{method}"
        );
    }
    assert_eq!(
        exchange(http.port, "OPTIONS", &http.path(), &[], b"").status,
        405
    );
    assert_eq!(
        exchange(http.port, "DELETE", &http.path(), &[], b"").status,
        405
    );
    // A name that points at 127.0.0.1 (DNS rebinding) is refused; localhost is fine.
    for host in [
        "evil.example".to_string(),
        format!("evil.example:{}", http.port),
        "127.0.0.1".to_string(),
        format!("127.0.0.1:{}", http.port + 1),
    ] {
        let answer = exchange(
            http.port,
            "POST",
            &http.path(),
            &[("Host", &host)],
            ping.as_bytes(),
        );
        assert_eq!(answer.status, 403, "{host}");
    }
    let local = format!("localhost:{}", http.port);
    let answer = exchange(
        http.port,
        "POST",
        &http.path(),
        &[("Host", &local)],
        ping.as_bytes(),
    );
    assert_eq!(answer.status, 200);
    // The health check says only which chatkeep answers, under the same rules.
    let health = exchange(http.port, "GET", "/health", &[], b"");
    assert_eq!(health.status, 200);
    let health: Value = serde_json::from_str(&health.body).unwrap();
    assert_eq!(
        health,
        json!({"name": "chatkeep", "version": env!("CARGO_PKG_VERSION")})
    );
    assert_eq!(
        exchange(
            http.port,
            "GET",
            "/health",
            &[("Origin", "https://evil.example")],
            b""
        )
        .status,
        403
    );
    assert_eq!(
        exchange(
            http.port,
            "GET",
            "/health",
            &[("Host", "evil.example")],
            b""
        )
        .status,
        403
    );
    assert_eq!(
        service::version_at(http.port).as_deref(),
        Some(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn http_refuses_an_unknown_protocol_version_a_batch_and_a_large_body() {
    let fx = Fixture::new();
    let http = Http::start(&fx);
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    let old = exchange(
        http.port,
        "POST",
        &http.path(),
        &[("MCP-Protocol-Version", "1999-01-01")],
        ping.as_bytes(),
    );
    assert_eq!(old.status, 400);
    let known = exchange(
        http.port,
        "POST",
        &http.path(),
        &[("MCP-Protocol-Version", "2025-06-18")],
        ping.as_bytes(),
    );
    assert_eq!(known.status, 200);
    let batch = exchange(http.port, "POST", &http.path(), &[], b"[1, 2]");
    assert_eq!(batch.status, 400);
    let batch: Value = serde_json::from_str(&batch.body).unwrap();
    assert_eq!(batch["error"]["code"], -32600);
    let garbage = exchange(http.port, "POST", &http.path(), &[], b"not json");
    assert_eq!(garbage.status, 400);
    let garbage: Value = serde_json::from_str(&garbage.body).unwrap();
    assert_eq!(garbage["error"]["code"], -32700);
    let large = vec![b' '; endpoint::MAX_BODY + 1];
    assert_eq!(
        exchange(http.port, "POST", &http.path(), &[], &large).status,
        413
    );
    // A stream is only for a client that takes one.
    assert_eq!(
        exchange(http.port, "GET", &http.path(), &[], b"").status,
        406
    );
}

#[test]
fn http_event_stream_tells_every_open_stream_when_the_tools_change() {
    let fx = Fixture::new();
    add_docs(&fx);
    let http = Http::start(&fx);
    http.init();
    let mut one = http.open_stream();
    let mut two = http.open_stream();
    wait_until("two streams open", || http.handle.streams() == 2);
    fx.ok(&[
        "claude", "gateway", "tools", "-y", "--json", "docs", "--off", "slow",
    ]);
    for stream in [&mut one, &mut two] {
        assert_eq!(
            next_event(stream),
            json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
        );
    }
    let tools = http.request(2, "tools/list", json!({}));
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 2);
}

#[test]
fn http_drops_a_stream_whose_client_is_gone() {
    let fx = Fixture::new();
    let http = Http::with(&fx, Duration::from_millis(50));
    let mut stream = http.open_stream();
    // Comments keep it alive meanwhile.
    let mut line = String::new();
    stream.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), ": keep-alive");
    assert_eq!(http.handle.streams(), 1);
    drop(stream);
    wait_until("the stream is dropped", || http.handle.streams() == 0);
}

#[test]
fn http_serve_says_plainly_that_its_port_is_taken() {
    let fx = Fixture::new();
    let held = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let Err(err) = Endpoint::bind(fx.ctx(), port, endpoint::Settings::default()) else {
        panic!("the port was free");
    };
    let reasoned = err.downcast_ref::<chatkeep::ui::Reasoned>().unwrap();
    assert_eq!(reasoned.reason, "port_taken");
    assert!(reasoned.message.contains(&port.to_string()));
    // The command on its own: it makes the address, then stops at the port.
    let cli = <chatkeep::cli::Cli as clap::Parser>::try_parse_from([
        "chatkeep",
        "claude",
        "gateway",
        "serve",
        "--http",
        "--port",
        &port.to_string(),
    ])
    .unwrap();
    let tools = Tools::new(None, Some(fx.home.rt.clone()));
    let err = chatkeep::cli::dispatch_with(cli, &tools).unwrap_err();
    let token = Address::load(&fx.home.rt.layout.chatkeep_home)
        .unwrap()
        .unwrap()
        .token;
    let shown = format!("{err:#}");
    assert!(shown.contains("in use"), "{shown}");
    assert!(!shown.contains(&token));
    // --port belongs to --http.
    assert!(
        <chatkeep::cli::Cli as clap::Parser>::try_parse_from([
            "chatkeep", "claude", "gateway", "serve", "--port", "48000"
        ])
        .is_err()
    );
}

#[test]
fn http_a_new_address_works_at_once_and_the_old_one_stops() {
    let fx = Fixture::new();
    let http = Http::start(&fx);
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    let old = http.path();
    assert_eq!(
        exchange(http.port, "POST", &old, &[], ping.as_bytes()).status,
        200
    );
    fx.ok(&["claude", "gateway", "address", "new", "-y", "--json"]);
    let new = http.path();
    assert_ne!(new, old);
    assert_eq!(
        exchange(http.port, "POST", &old, &[], ping.as_bytes()).status,
        404
    );
    assert_eq!(
        exchange(http.port, "POST", &new, &[], ping.as_bytes()).status,
        200
    );
}

#[test]
fn address_commands_keep_the_settings_and_the_service_in_a_temp_home() {
    let fx = Fixture::new();
    let home = fx.home.rt.layout.chatkeep_home.clone();
    let service = fx.home.service.clone();
    let shown = fx.ok(&["claude", "gateway", "address", "--json"]);
    assert_eq!(shown["address"], Value::Null);
    assert_eq!(shown["claude_code_command"], Value::Null);
    assert_eq!(shown["service"]["installed"], false);
    assert_eq!(shown["service"]["label"], "dev.chatkeep.gateway");
    // Writes need a yes or a dry run.
    let (body, code) = fx.json(&["claude", "gateway", "address", "on", "--json"]);
    assert_eq!(code, 1);
    assert_eq!(body["error"]["kind"], "needs_confirmation");
    // A dry run makes and starts nothing.
    let dry = fx.ok(&["claude", "gateway", "address", "on", "-n", "--json"]);
    assert_eq!(dry["title"], "Gateway address on");
    assert_eq!(dry["applied"][0], "make the gateway address, on port 47600");
    assert!(!address::path(&home).exists());
    assert_eq!(service.get().starts, 0);
    let on = fx.ok(&["claude", "gateway", "address", "on", "-y", "--json"]);
    assert_eq!(on["warnings"], json!([]), "{on}");
    let kept = Address::load(&home).unwrap().unwrap();
    assert_eq!(kept.port, 47600);
    assert_eq!(kept.token.len(), 43);
    let mode = fs::metadata(address::path(&home)).unwrap().permissions();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
        0o600
    );
    assert_eq!(service.get().starts, 1);
    assert_eq!(on["service"]["running"], true);
    assert_eq!(on["service"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(on["address"]["port"], 47600);
    // Only show gives the key.
    assert!(!on.to_string().contains(&kept.token));
    let shown = fx.ok(&["claude", "gateway", "address", "show", "--json"]);
    assert_eq!(shown["address"]["url"], kept.url());
    assert_eq!(
        shown["claude_code_command"],
        format!("claude mcp add --transport http chatkeep {}", kept.url())
    );
    assert_eq!(shown["service"]["installed"], true);
    // On again: started again, so a newer chatkeep takes over; the key stays.
    let again = fx.ok(&["claude", "gateway", "address", "on", "-y", "--json"]);
    assert!(
        again["applied"][0].as_str().unwrap().contains("again"),
        "{again}"
    );
    assert_eq!(service.get().starts, 2);
    assert_eq!(Address::load(&home).unwrap().unwrap(), kept);
    // A new key: a dry run keeps the old one.
    fx.ok(&["claude", "gateway", "address", "new", "-n", "--json"]);
    assert_eq!(Address::load(&home).unwrap().unwrap(), kept);
    let renewed = fx.ok(&["claude", "gateway", "address", "new", "-y", "--json"]);
    let fresh = Address::load(&home).unwrap().unwrap();
    assert_ne!(fresh.token, kept.token);
    assert_eq!(fresh.port, kept.port);
    assert_eq!(service.get().starts, 3, "on: started again");
    assert!(!renewed.to_string().contains(&fresh.token));
    assert!(!renewed.to_string().contains(&kept.token));
    // Another port; one that another program uses is refused.
    let port = fx.ok(&[
        "claude", "gateway", "address", "port", "48123", "-y", "--json",
    ]);
    assert_eq!(port["address"]["port"], 48123);
    assert_eq!(Address::load(&home).unwrap().unwrap().token, fresh.token);
    assert_eq!(service.get().starts, 4);
    let same = fx.ok(&[
        "claude", "gateway", "address", "port", "48123", "-y", "--json",
    ]);
    assert_eq!(
        same["skipped"][0],
        "the gateway address uses port 48123 already"
    );
    service.with(|state| state.taken.push(48124));
    assert_eq!(
        fx.reason(&[
            "claude", "gateway", "address", "port", "48124", "-y", "--json"
        ]),
        "port_taken"
    );
    let (body, code) = fx.json(&["claude", "gateway", "address", "port", "80", "-y", "--json"]);
    assert_eq!(code, 2, "{body}");
    // Off stops it; the address stays.
    let off = fx.ok(&["claude", "gateway", "address", "off", "-y", "--json"]);
    assert_eq!(off["service"]["installed"], false);
    assert_eq!(service.get().stops, 1);
    assert!(address::path(&home).exists());
    let off = fx.ok(&["claude", "gateway", "address", "off", "-y", "--json"]);
    assert_eq!(
        off["skipped"][0],
        "the gateway address was not on in the background"
    );
    // The history keeps what was done, never the key.
    let history = fs::read_to_string(fx.home.rt.layout.history_file()).unwrap();
    assert!(history.contains("address"), "{history}");
    assert!(!history.contains(&fresh.token));
}

#[test]
fn address_on_refuses_a_port_another_program_uses() {
    let fx = Fixture::new();
    fx.home.service.with(|state| state.taken.push(47600));
    assert_eq!(
        fx.reason(&["claude", "gateway", "address", "on", "-y", "--json"]),
        "port_taken"
    );
    assert!(!address::path(&fx.home.rt.layout.chatkeep_home).exists());
    assert_eq!(fx.home.service.get().starts, 0);
    // A damaged file is mended by a new address.
    let home = fx.home.rt.layout.chatkeep_home.clone();
    fs::create_dir_all(address::path(&home).parent().unwrap()).unwrap();
    fs::write(address::path(&home), "{").unwrap();
    assert_eq!(
        fx.reason(&["claude", "gateway", "address", "--json"]),
        "address_unreadable"
    );
    fx.ok(&["claude", "gateway", "address", "new", "-y", "--json"]);
    assert!(Address::load(&home).unwrap().is_some());
}

#[test]
fn address_show_in_a_terminal_gives_the_address_and_how_to_add_it() {
    let fx = Fixture::new();
    let show = || {
        let args = GatewayArgs {
            action: Some(GatewayAction::Address(AddressArgs { action: None })),
        };
        match gateway::cmd::gateway(&fx.home.rt, args).unwrap() {
            chatkeep::cli::Outcome::Text { text, .. } => text,
            _ => panic!("no text"),
        }
    };
    assert!(show().contains("No address yet"));
    fx.ok(&["claude", "gateway", "address", "on", "-y", "--json"]);
    let kept = Address::load(&fx.home.rt.layout.chatkeep_home)
        .unwrap()
        .unwrap();
    let text = show();
    assert!(text.contains(&kept.url()), "{text}");
    assert!(
        text.contains(&format!(
            "claude mcp add --transport http chatkeep {}",
            kept.url()
        )),
        "{text}"
    );
    assert!(text.contains("On: it answers in the background"), "{text}");
    assert!(text.contains("chatkeep claude gateway log"), "{text}");
}

// ---------------------------------------------------------------------------------------
// What the server at the address answers.

/// An address on this computer that nothing listens on.
fn closed_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!(
        "http://127.0.0.1:{}/mcp",
        listener.local_addr().unwrap().port()
    )
}

#[test]
fn tools_list_answers_from_the_store_without_the_network_or_the_keychain() {
    let fx = Fixture::new();
    stored(
        &fx,
        "linear",
        "Linear",
        &closed_address(),
        Auth::Oauth,
        vec![json!({"name": "list_issues", "inputSchema": {"type": "object"}})],
    );
    let http = Http::start(&fx);
    let started = Instant::now();
    http.init();
    assert_eq!(http.tool_names(2), ["linear__list_issues"]);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(fx.keychain.uses(), 0);
}

#[test]
fn tools_list_does_not_wait_for_a_background_refresh() {
    let fx = Fixture::new();
    fx.fake.with(|s| s.list_delay_ms = 3000);
    stored(
        &fx,
        "docs",
        "Docs",
        &fx.fake.mcp(),
        Auth::None,
        vec![json!({"name": "old"})],
    );
    // Stale at once, so the refresh starts right away.
    let http = Http::serving(
        &fx,
        endpoint::Settings {
            core: serve::Settings {
                watch: Duration::from_millis(50),
                refresh_every: Some(Duration::from_secs(60)),
                stale_after: Duration::ZERO,
                ..serve::Settings::default()
            },
            keep_alive: Duration::from_secs(15),
            ..endpoint::Settings::default()
        },
    );
    http.init();
    let mut stream = http.open_stream();
    wait_until("the refresh to start", || {
        fx.fake
            .with(|s| s.methods.contains(&"tools/list".to_string()))
    });
    let started = Instant::now();
    assert_eq!(http.tool_names(2), ["docs__old"]);
    assert!(started.elapsed() < Duration::from_millis(500));
    // Once the server answered, the client is told the list changed.
    assert_eq!(
        next_event(&mut stream),
        json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
    );
    assert_eq!(
        http.tool_names(3),
        ["docs__echo", "docs__slow", "docs__fail"]
    );
}

#[test]
fn the_server_speaks_json_rpc_and_nothing_else() {
    let fx = Fixture::new();
    let http = Http::start(&fx);
    http.init();
    assert_eq!(http.request(2, "ping", json!({}))["result"], json!({}));
    let unknown = http.request(3, "resources/list", json!({}));
    assert_eq!(unknown["error"]["code"], -32601);
    assert_eq!(unknown["id"], 3);
    // A notification gets no answer.
    let quiet = http.post(
        &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 9}}),
    );
    assert_eq!(quiet.status, 202);
    assert!(quiet.body.is_empty());
    let answer = http.request(5, "tools/call", json!({"name": "nobody__nothing"}));
    assert_eq!(answer["error"]["code"], -32602);
    let nameless = http.request(6, "tools/call", json!({}));
    assert_eq!(nameless["error"]["code"], -32602);
    // A version it does not know gets the one it speaks best.
    let init = http.request(7, "initialize", json!({"protocolVersion": "1999-01-01"}));
    assert_eq!(init["result"]["capabilities"]["tools"]["listChanged"], true);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "chatkeep");
}

#[test]
fn calls_go_to_the_right_server_and_come_back_unchanged() {
    let fx = Fixture::new();
    fx.fake.with(|s| s.sse = true);
    add_docs(&fx);
    let http = Http::start(&fx);
    http.init();
    let echo = http.request(
        10,
        "tools/call",
        json!({"name": "docs__echo", "arguments": {"text": "hi"}}),
    );
    assert_eq!(echo["id"], 10);
    assert_eq!(echo["result"]["structuredContent"], json!({"echo": "hi"}));
    assert_eq!(
        echo["result"]["content"][1],
        json!({"type": "image", "data": "aGk=", "mimeType": "image/png"})
    );
    // A server's refusal is a tool result with one plain sentence.
    let failed = http.request(
        11,
        "tools/call",
        json!({"name": "docs__fail", "arguments": {}}),
    );
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(
        failed["result"]["content"][0]["text"],
        "Docs refused: boom second line"
    );
    // A tool that refuses says nothing about its connector.
    assert!(fx.store().connectors.iter().all(|c| c.last_error.is_none()));
}

#[test]
fn a_dropped_session_is_opened_again_once() {
    let fx = Fixture::new();
    add_docs(&fx);
    let http = Http::start(&fx);
    http.init();
    let one = http.request(
        2,
        "tools/call",
        json!({"name": "docs__echo", "arguments": {"text": "a"}}),
    );
    assert_eq!(one["result"]["content"][0]["text"], "a");
    let before = fx.fake.with(|s| s.initializes);
    fx.fake.with(|s| s.drop_next = true);
    let two = http.request(
        3,
        "tools/call",
        json!({"name": "docs__echo", "arguments": {"text": "b"}}),
    );
    assert_eq!(two["result"]["content"][0]["text"], "b");
    assert_eq!(fx.fake.with(|s| s.initializes), before + 1);
}

#[test]
fn a_server_that_is_down_gives_a_plain_sentence() {
    let fx = Fixture::new();
    stored(
        &fx,
        "sentry",
        "Sentry",
        &closed_address(),
        Auth::None,
        vec![json!({"name": "issues"})],
    );
    let http = Http::start(&fx);
    http.init();
    let answer = http.request(
        2,
        "tools/call",
        json!({"name": "sentry__issues", "arguments": {}}),
    );
    assert_eq!(answer["result"]["isError"], true);
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "Sentry does not answer."
    );
    assert_eq!(
        fx.connector("sentry").last_error.unwrap().message,
        "Sentry does not answer."
    );
}

#[test]
fn switching_tools_off_hides_them_and_their_calls() {
    let fx = Fixture::new();
    add_docs(&fx);
    let http = Http::start(&fx);
    http.init();
    assert_eq!(http.tool_names(2).len(), 3);
    let mut stream = http.open_stream();
    fx.ok(&[
        "claude", "gateway", "tools", "-y", "--json", "docs", "--off", "slow",
    ]);
    assert_eq!(
        next_event(&mut stream)["method"],
        "notifications/tools/list_changed"
    );
    assert_eq!(http.tool_names(3), ["docs__echo", "docs__fail"]);
    let gone = http.request(4, "tools/call", json!({"name": "docs__slow"}));
    assert_eq!(gone["error"]["code"], -32602);
}

#[test]
fn a_signed_in_call_renews_after_a_401() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    let http = Http::start(&fx);
    http.init();
    fx.fake.with(|s| s.valid_tokens.clear());
    let answer = http.request(
        2,
        "tools/call",
        json!({"name": "linear__echo", "arguments": {"text": "x"}}),
    );
    assert_eq!(answer["result"]["content"][0]["text"], "x");
    assert_eq!(fx.fake.with(|s| s.refreshes), 1);
    let sent: Vec<String> = fx.fake.with(|s| s.auth_seen.clone());
    assert!(sent.iter().any(|auth| auth == "Bearer at-2"));
    assert_eq!(fx.connector(&key).state, State::Ready);
}

#[test]
fn a_tool_name_that_is_too_long_still_reaches_its_tool() {
    let fx = Fixture::new();
    let long = "a_tool_with_a_name_much_longer_than_any_client_accepts_at_all_really";
    fx.fake
        .with(|s| s.tools = vec![json!({"name": long, "inputSchema": {"type": "object"}})]);
    add_docs(&fx);
    let http = Http::start(&fx);
    http.init();
    let names = http.tool_names(2);
    assert_eq!(names.len(), 1);
    assert!(names[0].len() <= 64 && names[0].starts_with("docs__a_tool"));
    let answer = http.request(3, "tools/call", json!({"name": names[0], "arguments": {}}));
    // The fake server refuses unknown names with "boom"; reaching it under the long name is
    // what counts.
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "Docs refused: boom second line"
    );
}

#[test]
fn no_secret_reaches_an_answer_of_the_server() {
    let fx = Fixture::new();
    let key = fx.signed_in("Linear");
    let http = Http::start(&fx);
    http.init();
    let mut stream = http.open_stream();
    fx.fake.with(|s| s.valid_tokens.clear());
    fx.fake.with(|s| s.refresh_tokens.clear());
    let answer = http.request(
        2,
        "tools/call",
        json!({"name": "linear__echo", "arguments": {"text": "x"}}),
    );
    let text = answer.to_string();
    assert!(!text.contains("at-") && !text.contains("rt-"), "{text}");
    assert_eq!(
        answer["result"]["content"][0]["text"],
        "Sign in to Linear again in Chatkeep."
    );
    // The connector leaves the list, and the client is told.
    assert_eq!(
        next_event(&mut stream)["method"],
        "notifications/tools/list_changed"
    );
    assert!(http.tool_names(3).is_empty());
    assert_eq!(fx.connector(&key).state, State::SignInAgain);
}

// ---------------------------------------------------------------------------------------
// serve without --http: what an entry of an older version in the Claude app starts.

#[test]
fn serve_without_http_refuses_and_points_at_the_address() {
    let fx = Fixture::new();
    let cli = <chatkeep::cli::Cli as clap::Parser>::try_parse_from([
        "chatkeep", "claude", "gateway", "serve",
    ])
    .unwrap();
    let tools = Tools::new(None, Some(fx.home.rt.clone()));
    let err = chatkeep::cli::dispatch_with(cli, &tools).unwrap_err();
    let reasoned = err.downcast_ref::<chatkeep::ui::Reasoned>().unwrap();
    assert_eq!(reasoned.reason, "serve_needs_http");
    assert_eq!(reasoned.message, gateway::cmd::SERVE_NEEDS_HTTP);
    for part in [
        "no longer started by the Claude app",
        "chatkeep claude gateway address",
        "chatkeep claude gateway uninstall",
    ] {
        assert!(reasoned.message.contains(part), "{part}");
    }
    assert!(!reasoned.message.contains('\n'));
    // It made no address and listens nowhere.
    assert!(!address::path(&fx.home.rt.layout.chatkeep_home).exists());
}

#[test]
fn serve_without_http_from_the_claude_app_writes_one_line_and_fails() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    // As the Claude app starts it: stdin and stdout are pipes.
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_chatkeep"))
        .args(["claude", "gateway", "serve"])
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", "")
        .env("CHATKEEP_NO_UPDATE_CHECK", "1")
        .env("CHATKEEP_NO_INDEX", "1")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let _ = writeln!(child.stdin.as_mut().unwrap(), "{request}");
    let output = child.wait_with_output().unwrap();
    assert_ne!(output.status.code(), Some(0));
    assert!(output.status.code().is_some());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(stderr.trim_end().lines().count(), 1, "{stderr}");
    assert!(
        stderr.contains("no longer started by the Claude app"),
        "{stderr}"
    );
    assert!(
        stderr.contains("chatkeep claude gateway uninstall"),
        "{stderr}"
    );
    assert!(!home.join(".chatkeep").join("gateway").exists());
}

// ---------------------------------------------------------------------------------------
// The traffic log of the address.

fn traffic_file(fx: &Fixture) -> std::path::PathBuf {
    traffic::path(&fx.home.rt.layout.chatkeep_home)
}

/// Every line of the traffic log, as JSON.
fn traffic_lines(fx: &Fixture) -> Vec<Value> {
    match fs::read_to_string(traffic_file(fx)) {
        Ok(text) => text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// The fake server with the tools the traffic tests call, added as Docs.
fn add_docs_for_traffic(fx: &Fixture) {
    fx.fake.with(|s| {
        s.tools
            .push(json!({"name": "flop", "inputSchema": {"type": "object"}}));
        s.tools
            .push(json!({"name": "whisper", "inputSchema": {"type": "object"}}));
    });
    add_docs(fx);
}

fn call(http: &Http, id: u64, tool: &str, arguments: Value) -> Value {
    http.request(
        id,
        "tools/call",
        json!({"name": tool, "arguments": arguments}),
    )
}

/// A line of the log as a test compares it: kind, connector key, tool, ok and reason.
type Seen = (String, Option<String>, Option<String>, bool, Option<String>);

/// A request the address turns away: method, path, headers, body, status and reason.
type Refusal<'a> = (
    &'a str,
    String,
    Vec<(&'a str, &'a str)>,
    &'a [u8],
    u16,
    &'a str,
);

#[test]
fn traffic_log_has_one_line_per_request_with_its_fields() {
    let fx = Fixture::new();
    add_docs_for_traffic(&fx);
    stored(
        &fx,
        "sentry",
        "Sentry",
        &closed_address(),
        Auth::None,
        vec![json!({"name": "issues"})],
    );
    let http = Http::start(&fx);
    // initialize, and a notification that gets no line.
    http.init();
    assert_eq!(http.request(2, "ping", json!({}))["result"], json!({}));
    assert_eq!(http.tool_names(3).len(), 6);
    assert_eq!(
        call(&http, 4, "docs__echo", json!({"text": "hi"}))["result"]["content"][0]["text"],
        "hi"
    );
    call(&http, 5, "docs__fail", json!({}));
    call(&http, 6, "docs__flop", json!({}));
    call(&http, 7, "sentry__issues", json!({}));
    let unknown = call(&http, 8, "nobody__nothing", json!({}));
    assert_eq!(unknown["error"]["code"], -32602);
    let nameless = http.request(9, "tools/call", json!({}));
    assert_eq!(nameless["error"]["code"], -32602);
    assert_eq!(
        http.request(10, "resources/list", json!({}))["error"]["code"],
        -32601
    );
    // An answer of the client and an event stream get no line either.
    assert_eq!(
        http.post(&json!({"jsonrpc": "2.0", "id": 5, "result": {}}))
            .status,
        202
    );
    let stream = http.open_stream();
    drop(stream);
    // The User-Agent names a client that says nothing of itself, cut to 80 characters.
    let agent = format!("agent/{}", "x".repeat(200));
    let ping = json!({"jsonrpc": "2.0", "id": 11, "method": "ping"}).to_string();
    let answer = exchange(
        http.port,
        "POST",
        &http.path(),
        &[("User-Agent", &agent)],
        ping.as_bytes(),
    );
    assert_eq!(answer.status, 200);
    // An initialize without clientInfo is named by its User-Agent.
    let init =
        json!({"jsonrpc": "2.0", "id": 12, "method": "initialize", "params": {}}).to_string();
    exchange(
        http.port,
        "POST",
        &http.path(),
        &[("User-Agent", "cursor/1.2")],
        init.as_bytes(),
    );

    let lines = traffic_lines(&fx);
    let summary: Vec<Seen> = lines
        .iter()
        .map(|line| {
            (
                line["kind"].as_str().unwrap().to_string(),
                line["connector"]["key"].as_str().map(str::to_string),
                line["tool"].as_str().map(str::to_string),
                line["ok"].as_bool().unwrap(),
                line["reason"].as_str().map(str::to_string),
            )
        })
        .collect();
    let s = |text: &str| Some(text.to_string());
    assert_eq!(
        summary,
        vec![
            ("start".into(), None, None, true, None),
            ("other".into(), None, None, true, None),
            ("list".into(), None, None, true, None),
            ("call".into(), s("docs"), s("echo"), true, None),
            ("call".into(), s("docs"), s("fail"), false, s("bad_answer")),
            ("call".into(), s("docs"), s("flop"), false, s("tool_error")),
            (
                "call".into(),
                s("sentry"),
                s("issues"),
                false,
                s("unreachable")
            ),
            (
                "call".into(),
                None,
                s("nobody__nothing"),
                false,
                s("unknown_tool")
            ),
            ("call".into(), None, None, false, s("unknown_tool")),
            ("other".into(), None, None, false, s("unknown_method")),
            ("other".into(), None, None, true, None),
            ("start".into(), None, None, true, None),
        ]
    );
    for line in &lines {
        let keys: Vec<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys.len(), 9, "exactly the documented fields: {line}");
        assert_eq!(line["status"], 200, "{line}");
        assert!(line["duration_ms"].is_u64(), "{line}");
        let at = line["at"].as_str().unwrap();
        assert!(at.ends_with('Z') && at.len() == 20, "{at}");
        assert!(chrono::DateTime::parse_from_rfc3339(at).is_ok(), "{at}");
    }
    assert_eq!(lines[0]["client"], "test 1");
    assert_eq!(
        lines[3]["connector"],
        json!({"key": "docs", "name": "Docs"})
    );
    // The test's own requests send no User-Agent.
    assert_eq!(lines[1]["client"], Value::Null);
    assert_eq!(
        lines[10]["client"].as_str().unwrap(),
        agent.chars().take(80).collect::<String>()
    );
    assert_eq!(lines[11]["client"], "cursor/1.2");
}

#[test]
fn traffic_log_keeps_refused_requests_with_their_reason() {
    let fx = Fixture::new();
    let http = Http::start(&fx);
    let token = http.token();
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    let path = http.path();
    let local = format!("127.0.0.1:{}", http.port + 1);
    let large = vec![b' '; endpoint::MAX_BODY + 1];
    let cases: Vec<Refusal> = vec![
        (
            "POST",
            format!("/mcp/{}x", &token[..10]),
            vec![],
            ping.as_bytes(),
            404,
            "wrong_key",
        ),
        (
            "POST",
            "/mcp".to_string(),
            vec![],
            ping.as_bytes(),
            404,
            "wrong_key",
        ),
        (
            "POST",
            path.clone(),
            vec![("Origin", "https://evil.example")],
            ping.as_bytes(),
            403,
            "origin",
        ),
        (
            "POST",
            path.clone(),
            vec![("Host", local.as_str())],
            ping.as_bytes(),
            403,
            "host",
        ),
        ("DELETE", path.clone(), vec![], b"", 405, "method"),
        ("POST", path.clone(), vec![], &large, 413, "too_large"),
        (
            "POST",
            path.clone(),
            vec![("MCP-Protocol-Version", "1999-01-01")],
            ping.as_bytes(),
            400,
            "protocol_version",
        ),
        ("POST", path.clone(), vec![], b"[1, 2]", 400, "invalid_json"),
        (
            "POST",
            path.clone(),
            vec![],
            b"not json",
            400,
            "invalid_json",
        ),
        ("GET", path.clone(), vec![], b"", 406, "accept"),
    ];
    for (method, target, headers, body, status, _) in &cases {
        let answer = exchange(http.port, method, target, headers, body);
        assert_eq!(answer.status, *status, "{method} {target}");
    }
    // The health check and a notification get no line.
    assert_eq!(exchange(http.port, "GET", "/health", &[], b"").status, 200);
    let quiet = http.post(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!(quiet.status, 202);
    let lines = traffic_lines(&fx);
    assert_eq!(lines.len(), cases.len(), "{lines:?}");
    for (line, (method, _, _, _, status, reason)) in lines.iter().zip(&cases) {
        assert_eq!(line["kind"], "refused", "{method} {line}");
        assert_eq!(line["ok"], false, "{line}");
        assert_eq!(line["reason"], *reason, "{line}");
        assert_eq!(line["status"], *status, "{line}");
        assert_eq!(line["connector"], Value::Null);
        assert_eq!(line["tool"], Value::Null);
    }
}

#[test]
fn traffic_log_never_keeps_the_key_arguments_or_answers() {
    let fx = Fixture::new();
    add_docs_for_traffic(&fx);
    let http = Http::start(&fx);
    http.init();
    let whispered = call(
        &http,
        2,
        "docs__whisper",
        json!({"secret": "argument-secret-91c2", "text": "argument-text-44b0"}),
    );
    assert_eq!(
        whispered["result"]["content"][0]["text"],
        "connector-answer-7f3a"
    );
    let echoed = call(&http, 3, "docs__echo", json!({"text": "echo-secret-0c9d"}));
    assert_eq!(echoed["result"]["content"][0]["text"], "echo-secret-0c9d");
    // The server's own error message stays out too: only its reason word is kept.
    let failed = call(
        &http,
        4,
        "docs__fail",
        json!({"secret": "argument-secret-91c2"}),
    );
    assert!(failed.to_string().contains("boom"));
    let token = http.token();
    let mut wrong = token.clone();
    wrong.replace_range(0..1, if token.starts_with('A') { "B" } else { "A" });
    let ping = json!({"jsonrpc": "2.0", "id": 5, "method": "ping"}).to_string();
    assert_eq!(
        exchange(
            http.port,
            "POST",
            &format!("/mcp/{wrong}"),
            &[],
            ping.as_bytes()
        )
        .status,
        404
    );
    assert_eq!(
        exchange(
            http.port,
            "POST",
            &format!("/mcp/{token}?k={token}"),
            &[],
            ping.as_bytes()
        )
        .status,
        200
    );
    let text = fs::read_to_string(traffic_file(&fx)).unwrap();
    assert_eq!(text.lines().count(), 6, "{text}");
    for secret in [
        "argument-secret-91c2",
        "argument-text-44b0",
        "connector-answer-7f3a",
        "echo-secret-0c9d",
        "boom",
        "second line",
        token.as_str(),
        &token[..12],
        wrong.as_str(),
        "/mcp",
        "Bearer",
    ] {
        assert!(!text.contains(secret), "{secret} is in the log: {text}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(traffic_file(&fx))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn traffic_log_keeps_the_newest_lines_at_its_cap() {
    let fx = Fixture::new();
    let http = Http::serving(
        &fx,
        endpoint::Settings {
            core: quiet(),
            traffic: traffic::Limits { max: 5, keep: 3 },
            ..endpoint::Settings::default()
        },
    );
    let clients = || -> Vec<String> {
        traffic_lines(&fx)
            .iter()
            .map(|line| line["client"].as_str().unwrap().to_string())
            .collect()
    };
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}).to_string();
    for n in 0..7 {
        let agent = format!("n{n}");
        exchange(
            http.port,
            "POST",
            &http.path(),
            &[("User-Agent", &agent)],
            ping.as_bytes(),
        );
        match n {
            4 => assert_eq!(clients(), ["n0", "n1", "n2", "n3", "n4"]),
            5 => assert_eq!(clients(), ["n3", "n4", "n5"]),
            6 => assert_eq!(clients(), ["n3", "n4", "n5", "n6"]),
            _ => {}
        }
    }
}

/// A line for the traffic log as a test writes it.
fn line(
    at: &str,
    kind: &str,
    connector: Option<(&str, &str)>,
    tool: Option<&str>,
    reason: Option<&str>,
) -> String {
    json!({
        "at": at,
        "kind": kind,
        "client": "claude-code 2.1.0",
        "connector": connector.map(|(key, name)| json!({"key": key, "name": name})),
        "tool": tool,
        "ok": reason.is_none(),
        "reason": reason,
        "duration_ms": 412,
        "status": if kind == "refused" { 404 } else { 200 },
    })
    .to_string()
}

fn write_log(fx: &Fixture) {
    let lines = [
        line("2026-12-07T20:15:00Z", "start", None, None, None),
        line(
            "2026-12-07T20:15:01Z",
            "call",
            Some(("sentry", "Sentry")),
            Some("search_issues"),
            None,
        ),
        "{this is not a line".to_string(),
        line(
            "2026-12-07T20:15:02Z",
            "call",
            Some(("docs", "Docs")),
            Some("echo"),
            Some("bad_answer"),
        ),
        line(
            "2026-12-07T20:15:03Z",
            "refused",
            None,
            None,
            Some("wrong_key"),
        ),
        line(
            "2026-12-07T20:15:04Z",
            "call",
            Some(("sentry", "Sentry")),
            Some("list"),
            Some("unreachable"),
        ),
        line(
            "2026-12-07T20:15:05Z",
            "call",
            Some(("docs", "Docs")),
            Some("echo"),
            None,
        ),
    ];
    let file = traffic_file(fx);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, lines.join("\n") + "\n").unwrap();
}

fn log_ats(data: &Value) -> Vec<String> {
    data["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["at"].as_str().unwrap()[17..19].to_string())
        .collect()
}

#[test]
fn log_shows_the_newest_entries_first_with_its_filters() {
    let fx = Fixture::new();
    let empty = fx.ok(&["claude", "gateway", "log", "--json"]);
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["shown"], 0);
    assert_eq!(empty["entries"], json!([]));
    write_log(&fx);
    let (body, code) = fx.json(&["claude", "gateway", "log", "--json"]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["command"], "claude gateway log");
    let data = &body["results"][0]["data"];
    assert_eq!(data["path"], traffic_file(&fx).to_string_lossy().as_ref());
    // The line that cannot be read is skipped, but counted.
    assert_eq!(data["total"], 7);
    assert_eq!(data["shown"], 6);
    assert_eq!(log_ats(data), ["05", "04", "03", "02", "01", "00"]);
    assert_eq!(
        data["entries"][0],
        json!({
            "at": "2026-12-07T20:15:05Z", "kind": "call", "client": "claude-code 2.1.0",
            "connector": {"key": "docs", "name": "Docs"}, "tool": "echo",
            "ok": true, "reason": null, "duration_ms": 412, "status": 200,
        })
    );
    let last = fx.ok(&["claude", "gateway", "log", "--json", "--last", "2"]);
    assert_eq!(log_ats(&last), ["05", "04"]);
    assert_eq!(last["total"], 7);
    assert_eq!(last["shown"], 2);
    let sentry = fx.ok(&[
        "claude",
        "gateway",
        "log",
        "--json",
        "--connector",
        "sentry",
    ]);
    assert_eq!(log_ats(&sentry), ["04", "01"]);
    let by_name = fx.ok(&["claude", "gateway", "log", "--json", "--connector", "docs"]);
    assert_eq!(log_ats(&by_name), ["05", "02"]);
    let failed = fx.ok(&["claude", "gateway", "log", "--json", "--failed"]);
    assert_eq!(log_ats(&failed), ["04", "03", "02"]);
    let both = fx.ok(&[
        "claude",
        "gateway",
        "log",
        "--json",
        "--failed",
        "--connector",
        "Docs",
        "--last",
        "1",
    ]);
    assert_eq!(log_ats(&both), ["02"]);
    let none = fx.ok(&[
        "claude",
        "gateway",
        "log",
        "--json",
        "--connector",
        "linear",
    ]);
    assert_eq!(none["shown"], 0);
    for bad in ["0", "5001"] {
        let (body, code) = fx.json(&["claude", "gateway", "log", "--json", "--last", bad]);
        assert_ne!(code, 0, "{body}");
    }
    // In a terminal: a table, newest first.
    let args = GatewayArgs {
        action: Some(GatewayAction::Log(LogArgs {
            action: None,
            last: 50,
            connector: None,
            failed: true,
        })),
    };
    let text = match gateway::cmd::gateway(&fx.home.rt, args).unwrap() {
        chatkeep::cli::Outcome::Text { text, .. } => text,
        _ => panic!("no text"),
    };
    assert!(text.contains("Gateway traffic log"), "{text}");
    assert!(text.contains("Sentry: list"), "{text}");
    assert!(text.contains("unreachable"), "{text}");
    assert!(!text.contains("search_issues"), "{text}");
    assert!(
        text.find("Sentry: list").unwrap() < text.find("Docs: echo").unwrap(),
        "{text}"
    );
}

#[test]
fn log_clear_needs_a_yes_and_keeps_no_copy() {
    let fx = Fixture::new();
    write_log(&fx);
    let before = fs::read_to_string(traffic_file(&fx)).unwrap();
    let (body, code) = fx.json(&["claude", "gateway", "log", "clear", "--json"]);
    assert_eq!(code, 1);
    assert_eq!(body["error"]["kind"], "needs_confirmation");
    let (body, code) = fx.json(&["claude", "gateway", "log", "clear", "-n", "--json"]);
    assert_eq!(code, 0, "{body}");
    assert_eq!(body["command"], "claude gateway log clear");
    assert_eq!(body["dry_run"], true);
    let data = &body["results"][0]["data"];
    assert_eq!(data["title"], "Gateway log clear");
    assert_eq!(
        data["applied"],
        json!(["empty the traffic log (7 entries); no copy is kept"])
    );
    assert_eq!(fs::read_to_string(traffic_file(&fx)).unwrap(), before);
    let data = fx.ok(&["claude", "gateway", "log", "clear", "-y", "--json"]);
    assert_eq!(data["applied"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(traffic_file(&fx)).unwrap(), "");
    let entries: Vec<_> = fs::read_dir(traffic_file(&fx).parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("traffic"))
        .collect();
    assert_eq!(entries, ["traffic.jsonl"], "no copy is kept");
    assert_eq!(fx.ok(&["claude", "gateway", "log", "--json"])["total"], 0);
    // Nothing left: nothing to do.
    let again = fx.ok(&["claude", "gateway", "log", "clear", "-y", "--json"]);
    assert_eq!(again["applied"], json!([]));
    assert_eq!(again["skipped"], json!(["the traffic log is empty"]));
    let history = fs::read_to_string(fx.home.rt.layout.history_file()).unwrap();
    assert!(history.contains("log"), "{history}");
    assert!(history.contains("clear"), "{history}");
}
