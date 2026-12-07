//! The client side of MCP over streamable HTTP: one session per connector, opened on first
//! use and opened again once when the server dropped it. Answers come as JSON or as an event
//! stream. A refused sign-in is renewed once; then the call fails with a sentence for people.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::http::{self, HttpError, status_of};
use super::secrets::Secret;
use super::store::{Auth, Connector, State, Store};
use super::{Ctx, tokens};
use crate::ui;

/// The MCP version chatkeep asks a server for.
pub const PROTOCOL: &str = "2025-06-18";

/// Why a request to a connector failed, without anything the server or the Keychain said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Unreachable,
    /// The sign-in is missing, ran out, or was refused.
    SignIn,
    NoKey,
    KeyRefused,
    Status(u16),
    Unreadable,
    /// The server ended the session, also after it was opened again.
    SessionGone,
    /// The server refused the request; its message, cleaned.
    Rpc(String),
    Keychain,
    /// Another chatkeep held the renewal of this sign-in too long.
    Busy,
}

impl Failure {
    /// Whether the connector itself is in trouble. A request the server understood and
    /// refused says nothing about the connector.
    pub fn of_connector(&self) -> bool {
        !matches!(self, Self::Rpc(_) | Self::Busy)
    }

    /// One sentence a person understands.
    pub fn sentence(&self, name: &str) -> String {
        match self {
            Self::Unreachable => format!("{name} does not answer."),
            Self::SignIn => format!("Sign in to {name} again in Chatkeep."),
            Self::NoKey => format!("Chatkeep has no key for {name}. Give it one in Chatkeep."),
            Self::KeyRefused => {
                format!("{name} refused the key Chatkeep has for it. Give Chatkeep a new key.")
            }
            Self::Status(code) => format!("{name} answered with error {code}."),
            Self::Unreadable => format!("{name} gave an answer Chatkeep cannot read."),
            Self::SessionGone => format!("{name} keeps ending the connection."),
            Self::Rpc(message) => format!("{name} refused: {message}"),
            Self::Keychain => {
                format!("Chatkeep could not read its sign-in for {name} from the Keychain.")
            }
            Self::Busy => format!("Chatkeep is still renewing its sign-in for {name}. Try again."),
        }
    }

    pub fn reason(&self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::SignIn | Self::NoKey => "sign_in_needed",
            Self::KeyRefused => "key_refused",
            Self::Keychain => "keychain_unavailable",
            Self::Busy => "unreachable",
            Self::Status(_) | Self::Unreadable | Self::SessionGone | Self::Rpc(_) => "bad_answer",
        }
    }

    pub fn error(&self, name: &str) -> anyhow::Error {
        ui::reasoned(self.reason(), self.sentence(name))
    }
}

/// A server's text, safe to show: no control characters, and not too long.
pub fn clean(text: &str) -> String {
    const LIMIT: usize = 300;
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.trim();
    if flat.chars().count() <= LIMIT {
        return flat.to_string();
    }
    let mut cut: String = flat.chars().take(LIMIT).collect();
    cut.push_str("...");
    cut
}

fn hello(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "chatkeep", "version": env!("CARGO_PKG_VERSION")},
        },
    })
}

/// A session id is visible ASCII; anything else is not sent back.
fn session_header(response: &ureq::Response) -> Option<String> {
    response
        .header("Mcp-Session-Id")
        .filter(|id| !id.is_empty() && id.bytes().all(|b| (0x21..=0x7e).contains(&b)))
        .map(str::to_string)
}

fn answer_for(message: Value, id: u64) -> Option<Value> {
    let wanted = json!(id);
    let matches = |item: &Value| {
        item.get("id") == Some(&wanted)
            && (item.get("result").is_some() || item.get("error").is_some())
    };
    match message {
        Value::Array(items) => items.into_iter().find(matches),
        item if matches(&item) => Some(item),
        _ => None,
    }
}

/// The answer to request `id` in an event stream. What else the server sends there (its
/// own notifications and requests) is passed over.
fn from_events(reader: impl Read, id: u64) -> Result<Value, HttpError> {
    let mut data = String::new();
    let mut lines = BufReader::new(reader).lines();
    loop {
        let line = match lines.next() {
            Some(Ok(line)) => Some(line),
            Some(Err(_)) => return Err(HttpError::Unreadable),
            None => None,
        };
        let text = line.as_deref().map(|line| line.trim_end_matches('\r'));
        match text {
            Some(text) if !text.is_empty() => {
                if let Some(rest) = text.strip_prefix("data:") {
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
                }
            }
            _ => {
                if !data.is_empty() {
                    let event = std::mem::take(&mut data);
                    if let Some(found) = serde_json::from_str(&event)
                        .ok()
                        .and_then(|message| answer_for(message, id))
                    {
                        return Ok(found);
                    }
                }
                if line.is_none() {
                    return Err(HttpError::Unreadable);
                }
            }
        }
    }
}

fn read_answer(response: ureq::Response, id: u64) -> Result<Value, HttpError> {
    if response
        .content_type()
        .eq_ignore_ascii_case("text/event-stream")
    {
        return from_events(response.into_reader(), id);
    }
    let text = response.into_string().map_err(|_| HttpError::Unreadable)?;
    serde_json::from_str(&text)
        .ok()
        .and_then(|message| answer_for(message, id))
        .ok_or(HttpError::Unreadable)
}

/// What a server answered a first `initialize` without a sign-in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// It works without a sign-in.
    Open,
    /// It wants a sign-in; its `WWW-Authenticate` line, if any.
    Challenged(Option<String>),
}

/// One `initialize`, with `bearer` when given. Its session is left to run out.
fn initialize_once(agent: &ureq::Agent, url: &str, bearer: Option<&str>) -> Result<(), HttpError> {
    let mut request = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream");
    if let Some(bearer) = bearer {
        request = request.set("Authorization", &format!("Bearer {bearer}"));
    }
    let response = request
        .send_string(&hello(1).to_string())
        .map_err(status_of)?;
    let answer = read_answer(response, 1)?;
    answer
        .get("result")
        .and_then(|result| result.get("protocolVersion"))
        .map(|_| ())
        .ok_or(HttpError::Unreadable)
}

/// Ask the server at `url` whether it needs a sign-in.
pub fn probe(url: &str, timeout: Duration) -> Result<Probe, HttpError> {
    match initialize_once(&http::agent(timeout), url, None) {
        Ok(()) => Ok(Probe::Open),
        Err(HttpError::Status {
            code: 401 | 403,
            challenge,
        }) => Ok(Probe::Challenged(challenge)),
        Err(err) => Err(err),
    }
}

/// Whether the server at `url` takes `key`.
pub fn check_key(url: &str, key: &str, timeout: Duration) -> Result<(), Failure> {
    match initialize_once(&http::agent(timeout), url, Some(key)) {
        Ok(()) => Ok(()),
        Err(HttpError::Status {
            code: 401 | 403, ..
        }) => Err(Failure::KeyRefused),
        Err(HttpError::Status { code, .. }) => Err(Failure::Status(code)),
        Err(HttpError::Unreachable) => Err(Failure::Unreachable),
        Err(HttpError::Unreadable) => Err(Failure::Unreadable),
    }
}

#[derive(Debug, Default, Clone)]
struct Session {
    open: bool,
    id: Option<String>,
    protocol: Option<String>,
}

/// One connector, as a client talks to it. Several requests may run at once.
pub struct Remote {
    ctx: Ctx,
    pub key: String,
    pub name: String,
    pub url: String,
    pub auth: Auth,
    agent: ureq::Agent,
    session: Mutex<Session>,
    next_id: AtomicU64,
}

impl Remote {
    pub fn new(ctx: &Ctx, connector: &Connector, timeout: Duration) -> Self {
        Self {
            ctx: ctx.clone(),
            key: connector.key.clone(),
            name: connector.name.clone(),
            url: connector.url.clone(),
            auth: connector.auth,
            agent: http::agent(timeout),
            session: Mutex::new(Session::default()),
            next_id: AtomicU64::new(1),
        }
    }

    /// Whether this client still talks to `connector` as the store has it now.
    pub fn same(&self, connector: &Connector) -> bool {
        self.url == connector.url && self.auth == connector.auth
    }

    fn next(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        self.session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The `result` of `method`, from an open session.
    pub fn request(&self, method: &str, params: Value) -> Result<Value, Failure> {
        match self.try_request(method, &params) {
            Err(Failure::SessionGone) => self.try_request(method, &params),
            other => other,
        }
    }

    fn try_request(&self, method: &str, params: &Value) -> Result<Value, Failure> {
        let session = self.open()?;
        let id = self.next();
        let message = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let answer = match self.post(&message, Some(id), &session) {
            Err(Failure::SessionGone) => {
                self.forget(session.id.as_deref());
                return Err(Failure::SessionGone);
            }
            other => other?,
        };
        let answer = answer.ok_or(Failure::Unreadable)?;
        if let Some(error) = answer.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .map(clean)
                .filter(|message| !message.is_empty())
                .unwrap_or_else(|| "the request was refused.".to_string());
            return Err(Failure::Rpc(message));
        }
        answer.get("result").cloned().ok_or(Failure::Unreadable)
    }

    /// The open session, opened first when needed. Requests that come in meanwhile wait for
    /// it instead of opening one each.
    fn open(&self) -> Result<Session, Failure> {
        let mut session = self.session();
        if session.open {
            return Ok(session.clone());
        }
        let id = self.next();
        let fresh = Session::default();
        let (answer, session_id) = self.exchange(&hello(id), Some(id), &fresh)?;
        let result = answer
            .as_ref()
            .and_then(|answer| answer.get("result"))
            .ok_or(Failure::Unreadable)?;
        let opened = Session {
            open: true,
            id: session_id,
            protocol: result
                .get("protocolVersion")
                .and_then(Value::as_str)
                .map(str::to_string),
        };
        self.post(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            None,
            &opened,
        )?;
        *session = opened.clone();
        Ok(opened)
    }

    /// Drop the session `stale`, unless another request opened a new one already.
    fn forget(&self, stale: Option<&str>) {
        let mut session = self.session();
        if session.id.as_deref() == stale {
            *session = Session::default();
        }
    }

    fn post(
        &self,
        message: &Value,
        expect: Option<u64>,
        session: &Session,
    ) -> Result<Option<Value>, Failure> {
        self.exchange(message, expect, session)
            .map(|(answer, _)| answer)
    }

    /// Send `message` with the sign-in; renew it once when it is refused.
    fn exchange(
        &self,
        message: &Value,
        expect: Option<u64>,
        session: &Session,
    ) -> Result<(Option<Value>, Option<String>), Failure> {
        let token = self.credential(None)?;
        let first = self.send(message, expect, session, token.as_deref());
        let result = match (first, self.auth) {
            (Err(HttpError::Status { code: 401, .. }), Auth::Oauth) => {
                let renewed = self.credential(token.as_deref())?;
                match self.send(message, expect, session, renewed.as_deref()) {
                    Err(HttpError::Status { code: 401, .. }) => {
                        mark(&self.ctx, &self.key, State::SignInAgain, None);
                        return Err(Failure::SignIn);
                    }
                    other => other,
                }
            }
            (
                Err(HttpError::Status {
                    code: 401 | 403, ..
                }),
                Auth::Key,
            ) => {
                return Err(Failure::KeyRefused);
            }
            (Err(HttpError::Status { code: 401, .. }), Auth::None) => {
                mark(&self.ctx, &self.key, State::SignedOut, Some(Auth::Oauth));
                return Err(Failure::SignIn);
            }
            (other, _) => other,
        };
        match result {
            Ok(done) => Ok(done),
            Err(HttpError::Status { code: 404, .. }) if session.id.is_some() => {
                Err(Failure::SessionGone)
            }
            Err(HttpError::Status { code, .. }) => Err(Failure::Status(code)),
            Err(HttpError::Unreachable) => Err(Failure::Unreachable),
            Err(HttpError::Unreadable) => Err(Failure::Unreadable),
        }
    }

    /// The bearer token to send, if any. `rejected` is one the server just refused: then a
    /// sign-in is renewed even when it should still be valid.
    fn credential(&self, rejected: Option<&str>) -> Result<Option<String>, Failure> {
        match self.auth {
            Auth::None => Ok(None),
            Auth::Oauth => tokens::access_token(&self.ctx, &self.key, rejected).map(Some),
            Auth::Key => match self.ctx.keychain.read(&self.key) {
                Ok(Some(Secret::Key { key })) => Ok(Some(key)),
                Ok(_) => Err(Failure::NoKey),
                Err(_) => Err(Failure::Keychain),
            },
        }
    }

    fn send(
        &self,
        message: &Value,
        expect: Option<u64>,
        session: &Session,
        bearer: Option<&str>,
    ) -> Result<(Option<Value>, Option<String>), HttpError> {
        let mut request = self
            .agent
            .post(&self.url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        if let Some(protocol) = &session.protocol {
            request = request.set("MCP-Protocol-Version", protocol);
        }
        if let Some(id) = &session.id {
            request = request.set("Mcp-Session-Id", id);
        }
        if let Some(bearer) = bearer {
            request = request.set("Authorization", &format!("Bearer {bearer}"));
        }
        let response = request
            .send_string(&message.to_string())
            .map_err(status_of)?;
        let session_id = session_header(&response);
        match expect {
            Some(id) => Ok((Some(read_answer(response, id)?), session_id)),
            None => Ok((None, session_id)),
        }
    }
}

/// Write down that `key` cannot be used until the user signs in, so the MCP server stops
/// listing its tools. A store that cannot be written now only delays that.
pub fn mark(ctx: &Ctx, key: &str, state: State, auth: Option<Auth>) {
    let _ = Store::update(&ctx.home, |store| {
        if let Ok(connector) = store.find_mut(key) {
            connector.state = state;
            if let Some(auth) = auth {
                connector.auth = auth;
            }
            let failure = Failure::SignIn.sentence(&connector.name);
            connector.fail(Failure::SignIn.reason(), failure);
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_found_among_other_events() {
        let stream = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n\
                      data: {\"jsonrpc\":\"2.0\",\n\
                      data: \"id\":7,\"result\":{\"ok\":true}}\r\n\r\n";
        let found = from_events(stream.as_bytes(), 7).unwrap();
        assert_eq!(found["result"]["ok"], true);
        assert!(from_events("data: {\"id\":1,\"result\":{}}\n\n".as_bytes(), 2).is_err());
        let last = from_events("data: {\"id\":3,\"result\":{}}".as_bytes(), 3).unwrap();
        assert_eq!(last["id"], 3);
    }

    #[test]
    fn a_server_message_is_made_safe_to_show() {
        assert_eq!(clean(" bad\ninput\u{7} "), "bad input");
        assert!(clean(&"x".repeat(1000)).ends_with("..."));
    }
}
