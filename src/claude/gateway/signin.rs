//! `gateway sign-in`: sign chatkeep in to one connector in the browser. The answer comes back
//! to a port on 127.0.0.1 that only this run listens on. The sign-in is kept in the Keychain
//! and the list of connectors only once it is complete: a run that is stopped halfway leaves
//! the connector as it was, apart from the registration it may reuse next time.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};
use url::Url;

use super::http::{self, HttpError};
use super::mcp::{self, Probe};
use super::oauth::{self, Discovery};
use super::secrets::{Secret, Tokens};
use super::store::{Auth, OauthClient, State, Store};
use super::{Browser, Ctx};
use crate::ui;

/// How long a sign-in waits for the user by default: 7 minutes.
pub const WAIT: Duration = Duration::from_secs(7 * 60);
const TIMEOUT: Duration = Duration::from_secs(30);
const CALLBACK: &str = "/callback";

/// What a sign-in found, and did.
#[derive(Debug, Clone)]
pub struct SignIn {
    pub key: String,
    pub name: String,
    pub issuer: String,
    pub scopes: Vec<String>,
    /// Whether the registration of an earlier sign-in was used again.
    pub reused: bool,
    /// Whether the server gave a refresh token. `None` in a dry run.
    pub renewable: Option<bool>,
}

fn refused(message: String) -> anyhow::Error {
    ui::reasoned("sign_in_refused", message)
}

fn failed(message: String) -> anyhow::Error {
    ui::reasoned("sign_in_failed", message)
}

/// The registration of an earlier sign-in, when it belongs to the same sign-in service.
fn earlier<'a>(client: Option<&'a OauthClient>, found: &Discovery) -> Option<&'a OauthClient> {
    client.filter(|client| {
        client.issuer == found.issuer && client.registration_endpoint == found.registration_endpoint
    })
}

/// A listener on 127.0.0.1 and the address the answer comes back to. The earlier
/// registration is kept when its port is free: its redirect then still fits.
fn listen(earlier: Option<&OauthClient>) -> Result<(TcpListener, String, bool)> {
    let port = earlier
        .and_then(|client| Url::parse(&client.redirect_uri).ok())
        .filter(|url| url.host_str() == Some("127.0.0.1") && url.path() == CALLBACK)
        .and_then(|url| url.port());
    if let Some(port) = port
        && let Ok(listener) = TcpListener::bind(("127.0.0.1", port))
    {
        return Ok((listener, format!("http://127.0.0.1:{port}{CALLBACK}"), true));
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .context("chatkeep could not listen on this computer for the answer of the sign-in")?;
    let port = listener.local_addr()?.port();
    Ok((
        listener,
        format!("http://127.0.0.1:{port}{CALLBACK}"),
        false,
    ))
}

/// Sign in to the connector `spec` names. `announce` gets the page the browser is sent to,
/// for a terminal to show in case the browser did not open. A dry run only looks where the
/// sign-in would go.
pub fn sign_in(
    ctx: &Ctx,
    browser: &dyn Browser,
    spec: &str,
    wait: Duration,
    dry_run: bool,
    announce: &dyn Fn(&str),
) -> Result<SignIn> {
    ctx.keychain.available()?;
    let connector = Store::load(&ctx.home)?.find(spec)?.clone();
    let name = connector.name.clone();
    let server = Url::parse(&connector.url).context("the address of the connector is broken")?;
    let challenge = match mcp::probe(&connector.url, TIMEOUT) {
        Ok(Probe::Challenged(challenge)) => challenge,
        Ok(Probe::Open) | Err(HttpError::Status { .. } | HttpError::Unreadable) => None,
        Err(HttpError::Unreachable) => return Err(oauth::unreachable(&name)),
    };
    let agent = http::agent(TIMEOUT);
    let found = oauth::discover(&agent, &name, &server, challenge.as_deref())?;
    let earlier = earlier(connector.oauth.as_ref(), &found);
    let mut done = SignIn {
        key: connector.key.clone(),
        name: name.clone(),
        issuer: found.issuer.clone(),
        scopes: found.scopes.clone(),
        reused: earlier.is_some(),
        renewable: None,
    };
    if dry_run {
        return Ok(done);
    }
    let (listener, redirect_uri, reused) = listen(earlier)?;
    done.reused = reused;
    let client_id = match earlier.filter(|_| reused) {
        Some(client) => client.client_id.clone(),
        None => {
            let client_id = oauth::register(&agent, &name, &found, &redirect_uri)?;
            // Kept at once, so a run stopped before the end still reuses it next time.
            let client = client_of(&found, &client_id, &redirect_uri, None);
            Store::update(&ctx.home, |store| {
                store.find_mut(&connector.key)?.oauth = Some(client);
                Ok(())
            })?;
            client_id
        }
    };
    let pkce = oauth::pkce();
    let state = oauth::random(32);
    let page =
        oauth::authorization_url(&found, &client_id, &redirect_uri, &state, &pkce.challenge)?;
    announce(&page);
    browser.open(&page)?;
    let code = wait_for_code(&listener, &state, &found, &name, wait)?;
    drop(listener);
    let answer = match oauth::exchange(
        &agent,
        &found.token_endpoint,
        &client_id,
        &code,
        &redirect_uri,
        &pkce.verifier,
        &found.resource,
    ) {
        Ok(answer) => answer,
        Err(HttpError::Unreachable) => return Err(oauth::unreachable(&name)),
        Err(HttpError::Status {
            code: 400 | 401, ..
        }) => {
            return Err(refused(format!(
                "The sign-in service of {name} refused to finish the sign-in. Try again."
            )));
        }
        Err(_) => {
            return Err(failed(format!(
                "The sign-in service of {name} gave an answer Chatkeep cannot read."
            )));
        }
    };
    done.renewable = Some(answer.refresh_token.is_some());
    let tokens = oauth::keep(
        answer,
        None,
        Tokens {
            access_token: String::new(),
            refresh_token: None,
            expires_at: None,
            client_id: client_id.clone(),
            token_endpoint: found.token_endpoint.clone(),
            resource: Some(found.resource.clone()),
        },
    );
    ctx.keychain.write(&connector.key, &Secret::Oauth(tokens))?;
    let client = client_of(&found, &client_id, &redirect_uri, done.renewable);
    Store::update(&ctx.home, |store| {
        let kept = store.find_mut(&connector.key)?;
        kept.auth = Auth::Oauth;
        kept.state = State::Ready;
        kept.last_error = None;
        kept.oauth = Some(client);
        Ok(())
    })?;
    Ok(done)
}

fn client_of(
    found: &Discovery,
    client_id: &str,
    redirect_uri: &str,
    renewable: Option<bool>,
) -> OauthClient {
    OauthClient {
        client_id: client_id.to_string(),
        redirect_uri: redirect_uri.to_string(),
        issuer: found.issuer.clone(),
        authorization_endpoint: found.authorization_endpoint.clone(),
        token_endpoint: found.token_endpoint.clone(),
        registration_endpoint: found.registration_endpoint.clone(),
        resource: Some(found.resource.clone()),
        scopes: found.scopes.clone(),
        renewable,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn reply(mut stream: &TcpStream, status: &str, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Chatkeep</title>\
         <p style=\"font:16px -apple-system,sans-serif;margin:48px\">{}</p>",
        escape(text)
    );
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

/// The query of the request on `stream`, when it is a GET of the callback.
fn callback_query(mut stream: &TcpStream) -> Option<BTreeMap<String, String>> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") && head.len() < 16 * 1024 {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => head.extend_from_slice(&chunk[..read]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let target = head
        .lines()
        .next()?
        .strip_prefix("GET ")?
        .split(' ')
        .next()?
        .to_string();
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if url.path() != CALLBACK {
        return None;
    }
    Some(url.query_pairs().into_owned().collect())
}

/// Wait for the browser to come back with the code. An answer that does not carry this
/// sign-in's `state` is turned away and the wait goes on: any page could send one.
fn wait_for_code(
    listener: &TcpListener,
    state: &str,
    found: &Discovery,
    name: &str,
    wait: Duration,
) -> Result<String> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + wait;
    loop {
        let stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(ui::reasoned(
                        "sign_in_timeout",
                        format!("The sign-in to {name} was not finished in time. Try again."),
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(err) => return Err(err).context("the answer of the sign-in could not be read"),
        };
        let _ = stream.set_nonblocking(false);
        let Some(query) = callback_query(&stream) else {
            reply(
                &stream,
                "404 Not Found",
                "Chatkeep does not know this page.",
            );
            continue;
        };
        if query.get("state").map(String::as_str) != Some(state) {
            reply(
                &stream,
                "400 Bad Request",
                "This answer does not belong to the sign-in Chatkeep is waiting for.",
            );
            continue;
        }
        let issuer_fits = match query.get("iss") {
            Some(iss) => iss.trim_end_matches('/') == found.issuer.trim_end_matches('/'),
            None => !found.iss_required,
        };
        if !issuer_fits {
            reply(
                &stream,
                "400 Bad Request",
                "This answer came from another sign-in service. Chatkeep did not sign in.",
            );
            return Err(failed(format!(
                "The answer to the sign-in to {name} came from another sign-in service, so Chatkeep did not use it."
            )));
        }
        if let Some(error) = query.get("error") {
            reply(
                &stream,
                "200 OK",
                &format!("The sign-in to {name} was not finished. You can close this tab."),
            );
            let code = if error.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                format!(" ({error})")
            } else {
                String::new()
            };
            return Err(refused(format!("The sign-in to {name} was refused{code}.")));
        }
        let Some(code) = query.get("code").filter(|code| !code.is_empty()) else {
            reply(&stream, "400 Bad Request", "This answer holds no sign-in.");
            return Err(failed(format!(
                "The sign-in service of {name} came back without a sign-in."
            )));
        };
        reply(
            &stream,
            "200 OK",
            &format!("Chatkeep is signed in to {name}. You can close this tab."),
        );
        return Ok(code.clone());
    }
}
