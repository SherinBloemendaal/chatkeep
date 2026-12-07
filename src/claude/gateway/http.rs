//! The few HTTP requests the gateway makes besides MCP itself: sign-in metadata, registration
//! and tokens. An error says what kind of thing went wrong and never carries the answer: it
//! may hold a token.

use serde_json::Value;
use std::time::Duration;
use url::{Host, Url};

pub const USER_AGENT: &str = concat!("chatkeep/", env!("CARGO_PKG_VERSION"));
const CONNECT: Duration = Duration::from_secs(10);

/// An agent that follows no redirect: a token or a key must never go to another address than
/// the one it was meant for.
pub fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(CONNECT)
        .timeout(timeout)
        .redirects(0)
        .user_agent(USER_AGENT)
        .build()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// The server answered with this status. `challenge` is its `WWW-Authenticate` line.
    Status {
        code: u16,
        challenge: Option<String>,
    },
    /// No answer: no connection, or it took too long.
    Unreachable,
    /// An answer that is not the JSON that was asked for.
    Unreadable,
}

pub fn status_of(err: ureq::Error) -> HttpError {
    match err {
        ureq::Error::Status(code, response) => HttpError::Status {
            code,
            challenge: response.header("WWW-Authenticate").map(str::to_string),
        },
        ureq::Error::Transport(_) => HttpError::Unreachable,
    }
}

fn json_of(response: ureq::Response) -> Result<Value, HttpError> {
    let text = response.into_string().map_err(|_| HttpError::Unreadable)?;
    serde_json::from_str(&text).map_err(|_| HttpError::Unreadable)
}

pub fn get_json(agent: &ureq::Agent, url: &str) -> Result<Value, HttpError> {
    let response = agent
        .get(url)
        .set("Accept", "application/json")
        .call()
        .map_err(status_of)?;
    if response.status() != 200 {
        return Err(HttpError::Status {
            code: response.status(),
            challenge: None,
        });
    }
    json_of(response)
}

pub fn post_json(agent: &ureq::Agent, url: &str, body: &Value) -> Result<Value, HttpError> {
    let response = agent
        .post(url)
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&body.to_string())
        .map_err(status_of)?;
    json_of(response)
}

pub fn post_form(
    agent: &ureq::Agent,
    url: &str,
    fields: &[(&str, &str)],
) -> Result<Value, HttpError> {
    let response = agent
        .post(url)
        .set("Accept", "application/json")
        .send_form(fields)
        .map_err(status_of)?;
    json_of(response)
}

/// Whether `url` is on this computer only.
pub fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

/// Whether a sign-in or a key may go to `url`: https, or http on this computer only.
pub fn secure(url: &Url) -> bool {
    url.host().is_some() && (url.scheme() == "https" || (url.scheme() == "http" && loopback(url)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_this_computer_is_secure() {
        let ok = |text: &str| secure(&Url::parse(text).unwrap());
        assert!(ok("https://mcp.linear.app/mcp"));
        assert!(ok("http://127.0.0.1:8080/mcp"));
        assert!(ok("http://localhost/mcp"));
        assert!(ok("http://[::1]:9/mcp"));
        assert!(!ok("http://mcp.linear.app/mcp"));
        assert!(!ok("ftp://mcp.linear.app/mcp"));
    }
}
