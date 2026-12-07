//! OAuth for a remote MCP server: where its sign-in service is (RFC 9728 and RFC 8414),
//! registering chatkeep there as a public client (RFC 7591), PKCE, and the token requests.

use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use super::http::{self, HttpError};
use super::secrets::Tokens;
use crate::ui;

/// The name chatkeep registers under; the sign-in page shows it.
pub const CLIENT_NAME: &str = "Chatkeep";

/// Where and how to sign in to one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    /// The resource indicator to ask tokens for.
    pub resource: String,
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: String,
    /// What to ask for: what the server's challenge names, else what the resource says it
    /// supports. Empty: ask for nothing in particular.
    pub scopes: Vec<String>,
    /// Whether the answer must name the issuer (RFC 9207).
    pub iss_required: bool,
}

/// The parameters of a `WWW-Authenticate: Bearer ...` line.
pub fn challenge_params(line: &str) -> Vec<(String, String)> {
    let rest = match line.trim().split_once(char::is_whitespace) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("bearer") => rest,
        _ => return Vec::new(),
    };
    let mut params = Vec::new();
    let mut chars = rest.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let name: String = std::iter::from_fn(|| chars.next_if(|c| *c != '=' && *c != ','))
            .collect::<String>()
            .trim()
            .to_ascii_lowercase();
        if name.is_empty() || chars.next() != Some('=') {
            break;
        }
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => value.extend(chars.next()),
                    '"' => break,
                    c => value.push(c),
                }
            }
        } else {
            value = std::iter::from_fn(|| chars.next_if(|c| *c != ','))
                .collect::<String>()
                .trim()
                .to_string();
        }
        params.push((name, value));
    }
    params
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn origin(url: &Url) -> String {
    url.origin().ascii_serialization()
}

/// `base` with `suffix` put between its host and its path, as both RFCs build well-known
/// addresses. A path of only `/` counts as none.
fn well_known(base: &Url, suffix: &str) -> String {
    let path = base.path().trim_end_matches('/');
    format!("{}/.well-known/{suffix}{path}", origin(base))
}

fn no_sign_in(name: &str) -> anyhow::Error {
    ui::reasoned(
        "no_sign_in",
        format!(
            "{name} offers no way for Chatkeep to sign in by itself. Give Chatkeep a key for it instead."
        ),
    )
}

fn failed(message: String) -> anyhow::Error {
    ui::reasoned("sign_in_failed", message)
}

pub fn unreachable(name: &str) -> anyhow::Error {
    ui::reasoned("unreachable", format!("{name} does not answer."))
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn same_issuer(a: &str, b: &str) -> bool {
    a.trim_end_matches('/') == b.trim_end_matches('/')
}

/// Find the sign-in service of the server at `server`, named `name` in errors. `challenge`
/// is the `WWW-Authenticate` line it answered a request without sign-in with, if any.
pub fn discover(
    agent: &ureq::Agent,
    name: &str,
    server: &Url,
    challenge: Option<&str>,
) -> Result<Discovery> {
    let params = challenge.map(challenge_params).unwrap_or_default();
    let mut candidates: Vec<String> = param(&params, "resource_metadata")
        .map(str::to_string)
        .into_iter()
        .collect();
    candidates.push(well_known(server, "oauth-protected-resource"));
    let root = format!("{}/.well-known/oauth-protected-resource", origin(server));
    if !candidates.contains(&root) {
        candidates.push(root);
    }
    let mut answered = false;
    let mut resource_metadata = None;
    for candidate in &candidates {
        match http::get_json(agent, candidate) {
            Ok(found) if found.is_object() => {
                resource_metadata = Some(found);
                break;
            }
            Ok(_) | Err(HttpError::Status { .. } | HttpError::Unreadable) => answered = true,
            Err(HttpError::Unreachable) => {}
        }
    }
    let (resource, issuer, supported) = match &resource_metadata {
        Some(found) => {
            let resource = found
                .get("resource")
                .and_then(Value::as_str)
                .ok_or_else(|| no_sign_in(name))?;
            let same_server = Url::parse(resource).is_ok_and(|url| origin(&url) == origin(server));
            if !same_server {
                return Err(failed(format!(
                    "{name} points its sign-in at another server, so Chatkeep does not use it."
                )));
            }
            let issuer = strings(found.get("authorization_servers"))
                .into_iter()
                .next()
                .ok_or_else(|| no_sign_in(name))?;
            (
                resource.to_string(),
                issuer,
                strings(found.get("scopes_supported")),
            )
        }
        // Servers from before RFC 9728 was part of MCP have their sign-in service at their
        // own origin.
        None => {
            let mut resource = server.clone();
            resource.set_fragment(None);
            (resource.to_string(), origin(server), Vec::new())
        }
    };
    let issuer_url = Url::parse(&issuer).map_err(|_| no_sign_in(name))?;
    if !http::secure(&issuer_url) {
        return Err(failed(format!(
            "The sign-in service of {name} is not on a secure (https) address."
        )));
    }
    let mut metadata_urls = vec![
        well_known(&issuer_url, "oauth-authorization-server"),
        well_known(&issuer_url, "openid-configuration"),
    ];
    if !issuer_url.path().trim_end_matches('/').is_empty() {
        metadata_urls.push(format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        ));
    }
    let mut metadata = None;
    for candidate in &metadata_urls {
        match http::get_json(agent, candidate) {
            Ok(found) if found.is_object() => {
                answered = true;
                let names_issuer = found
                    .get("issuer")
                    .and_then(Value::as_str)
                    .is_some_and(|named| same_issuer(named, &issuer));
                if !names_issuer {
                    return Err(failed(format!(
                        "The sign-in service of {name} names another service than the one it was found at."
                    )));
                }
                metadata = Some(found);
                break;
            }
            Ok(_) | Err(HttpError::Status { .. } | HttpError::Unreadable) => answered = true,
            Err(HttpError::Unreachable) => {}
        }
    }
    let Some(metadata) = metadata else {
        return Err(if answered {
            no_sign_in(name)
        } else {
            unreachable(name)
        });
    };
    let endpoint = |key: &str| -> Option<String> {
        metadata
            .get(key)
            .and_then(Value::as_str)
            .filter(|url| Url::parse(url).is_ok_and(|url| http::secure(&url)))
            .map(str::to_string)
    };
    let (Some(authorization_endpoint), Some(token_endpoint)) = (
        endpoint("authorization_endpoint"),
        endpoint("token_endpoint"),
    ) else {
        return Err(no_sign_in(name));
    };
    let Some(registration_endpoint) = endpoint("registration_endpoint") else {
        return Err(no_sign_in(name));
    };
    if !strings(metadata.get("code_challenge_methods_supported"))
        .iter()
        .any(|method| method == "S256")
    {
        return Err(no_sign_in(name));
    }
    let scopes = match param(&params, "scope") {
        Some(scope) => scope.split_whitespace().map(str::to_string).collect(),
        None => supported,
    };
    Ok(Discovery {
        resource,
        issuer,
        authorization_endpoint,
        token_endpoint,
        registration_endpoint,
        scopes,
        iss_required: metadata
            .get("authorization_response_iss_parameter_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Register chatkeep as a public client that comes back at `redirect_uri`. Returns the
/// client id.
pub fn register(
    agent: &ureq::Agent,
    name: &str,
    found: &Discovery,
    redirect_uri: &str,
) -> Result<String> {
    let mut body = json!({
        "client_name": CLIENT_NAME,
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    if !found.scopes.is_empty() {
        body["scope"] = json!(found.scopes.join(" "));
    }
    let answer = match http::post_json(agent, &found.registration_endpoint, &body) {
        Ok(answer) => answer,
        Err(HttpError::Unreachable) => return Err(unreachable(name)),
        Err(_) => {
            return Err(failed(format!(
                "The sign-in service of {name} did not register Chatkeep."
            )));
        }
    };
    answer
        .get("client_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            failed(format!(
                "The sign-in service of {name} did not register Chatkeep."
            ))
        })
}

/// `bytes` random bytes in base64url. Each v4 uuid holds 122 random bits from the system's
/// source.
pub fn random(bytes: usize) -> String {
    let mut raw = Vec::with_capacity(bytes + 16);
    while raw.len() < bytes {
        raw.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    }
    raw.truncate(bytes);
    URL_SAFE_NO_PAD.encode(raw)
}

/// A PKCE verifier and its S256 challenge.
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

pub fn pkce() -> Pkce {
    let verifier = random(64);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    Pkce {
        verifier,
        challenge,
    }
}

/// The page the user signs in on.
pub fn authorization_url(
    found: &Discovery,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> Result<String> {
    let mut url = Url::parse(&found.authorization_endpoint)?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", state)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", &found.resource);
        if !found.scopes.is_empty() {
            query.append_pair("scope", &found.scopes.join(" "));
        }
    }
    Ok(url.into())
}

/// What a token endpoint answered.
pub struct Answer {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in: Option<i64>,
}

fn answer(value: Value) -> Result<Answer, HttpError> {
    let bearer = value
        .get("token_type")
        .and_then(Value::as_str)
        .is_none_or(|kind| kind.eq_ignore_ascii_case("bearer"));
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty() && bearer)
        .ok_or(HttpError::Unreadable)?;
    Ok(Answer {
        access_token: access_token.to_string(),
        refresh_token: value
            .get("refresh_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(str::to_string),
        expires_in: value.get("expires_in").and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        }),
    })
}

/// Trade the code of a sign-in for tokens.
pub fn exchange(
    agent: &ureq::Agent,
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
    resource: &str,
) -> Result<Answer, HttpError> {
    answer(http::post_form(
        agent,
        token_endpoint,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("code_verifier", verifier),
            ("resource", resource),
        ],
    )?)
}

/// Renew `tokens` with their refresh token.
pub fn refresh(agent: &ureq::Agent, tokens: &Tokens, refresh: &str) -> Result<Answer, HttpError> {
    let mut fields = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", tokens.client_id.as_str()),
    ];
    if let Some(resource) = &tokens.resource {
        fields.push(("resource", resource.as_str()));
    }
    answer(http::post_form(agent, &tokens.token_endpoint, &fields)?)
}

/// The tokens to keep after `answer`. A server may leave the refresh token out of a renewal:
/// the one it had stays valid then.
pub fn keep(answer: Answer, previous_refresh: Option<String>, client: Tokens) -> Tokens {
    Tokens {
        access_token: answer.access_token,
        refresh_token: answer.refresh_token.or(previous_refresh),
        expires_at: answer
            .expires_in
            .map(|seconds| chrono::Utc::now().timestamp().saturating_add(seconds)),
        ..client
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_challenge_gives_its_parameters() {
        let params = challenge_params(
            r#"Bearer error="invalid_token", resource_metadata="https://x.test/.well-known/oauth-protected-resource/mcp", scope="read write""#,
        );
        assert_eq!(
            param(&params, "resource_metadata"),
            Some("https://x.test/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(param(&params, "scope"), Some("read write"));
        assert_eq!(param(&params, "error"), Some("invalid_token"));
        assert!(challenge_params(r#"Basic realm="x""#).is_empty());
        let bare = challenge_params("Bearer realm=api, scope=a");
        assert_eq!(param(&bare, "realm"), Some("api"));
        assert_eq!(param(&bare, "scope"), Some("a"));
    }

    #[test]
    fn well_known_addresses_go_between_host_and_path() {
        let url = Url::parse("https://x.test/tenant/mcp/").unwrap();
        assert_eq!(
            well_known(&url, "oauth-protected-resource"),
            "https://x.test/.well-known/oauth-protected-resource/tenant/mcp"
        );
        let root = Url::parse("https://x.test/").unwrap();
        assert_eq!(
            well_known(&root, "oauth-authorization-server"),
            "https://x.test/.well-known/oauth-authorization-server"
        );
    }

    #[test]
    fn pkce_challenge_is_the_s256_of_the_verifier() {
        let pair = pkce();
        assert!(pair.verifier.len() >= 43 && pair.verifier.len() <= 128);
        assert_eq!(
            pair.challenge,
            URL_SAFE_NO_PAD.encode(Sha256::digest(pair.verifier.as_bytes()))
        );
        assert_ne!(random(32), random(32));
    }

    #[test]
    fn a_renewal_without_a_refresh_token_keeps_the_old_one() {
        let client = Tokens {
            access_token: String::new(),
            refresh_token: None,
            expires_at: None,
            client_id: "c".into(),
            token_endpoint: "https://as.test/token".into(),
            resource: None,
        };
        let kept = keep(
            Answer {
                access_token: "new".into(),
                refresh_token: None,
                expires_in: Some(60),
            },
            Some("old-refresh".into()),
            client,
        );
        assert_eq!(kept.refresh_token.as_deref(), Some("old-refresh"));
        assert!(kept.expires_at.is_some());
    }

    #[test]
    fn a_token_of_another_kind_is_refused() {
        assert!(answer(json!({"access_token": "a", "token_type": "mac"})).is_err());
        assert!(answer(json!({"token_type": "Bearer"})).is_err());
        let ok = answer(json!({"access_token": "a", "token_type": "Bearer", "expires_in": "30"}))
            .unwrap();
        assert_eq!(ok.expires_in, Some(30));
    }
}
