//! The gateway's list of connectors: `gateway/connectors.json` in chatkeep's home. It holds
//! no secret. Every change takes `connectors.lock` first, so two processes that change it at
//! the same time do not undo each other, and is written whole or not at all.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::lock::FileLock;
use crate::engine::fsops::write_atomic;
use crate::ui;

const VERSION: u32 = 1;
const LOCK_WAIT: Duration = Duration::from_secs(10);

/// How a connector signs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    /// chatkeep signs in itself, in the browser.
    Oauth,
    /// A key the user gave chatkeep, sent as a bearer token.
    Key,
    /// The server needs no sign-in.
    None,
}

impl Auth {
    pub fn word(self) -> &'static str {
        match self {
            Self::Oauth => "oauth",
            Self::Key => "key",
            Self::None => "none",
        }
    }
}

/// Whether a connector can be used now. What the Keychain holds is not read for this, so the
/// MCP server can list tools without touching it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Signed in, holding a key, or needing neither.
    Ready,
    /// Never signed in, or signed out.
    SignedOut,
    /// The sign-in ran out and could not be renewed, or the server refused it.
    SignInAgain,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::SignedOut => "signed_out",
            Self::SignInAgain => "sign_in_again",
        }
    }
}

/// The public part of a sign-in: what a later sign-in reuses and what renewal needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OauthClient {
    pub client_id: String,
    pub redirect_uri: String,
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: String,
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    /// Whether the last sign-in can be renewed without the user. `None`: not signed in yet,
    /// or signed in by an older chatkeep.
    #[serde(default)]
    pub renewable: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastError {
    pub at: String,
    /// The reason word of the failure, as `--json` gives it. Older files have none.
    #[serde(default)]
    pub reason: Option<String>,
    /// One plain sentence, never a secret.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    /// Stable: made from the name when it was added, and the Keychain account.
    pub key: String,
    pub name: String,
    pub url: String,
    pub auth: Auth,
    pub state: State,
    pub enabled: bool,
    /// The tools the user switched off, by their name on the server.
    #[serde(default)]
    pub disabled_tools: Vec<String>,
    /// The tools the server listed last, as it gave them.
    #[serde(default)]
    pub tools: Vec<Value>,
    #[serde(default)]
    pub tools_read_at: Option<String>,
    #[serde(default)]
    pub oauth: Option<OauthClient>,
    #[serde(default)]
    pub last_error: Option<LastError>,
    pub added_at: String,
}

impl Connector {
    /// Whether the gateway hands its tools on: it is on and can be used.
    pub fn listed(&self) -> bool {
        self.enabled && self.state == State::Ready
    }

    pub fn tool_names(&self) -> Vec<String> {
        self.tools
            .iter()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect()
    }

    pub fn tool_enabled(&self, name: &str) -> bool {
        !self.disabled_tools.iter().any(|off| off == name)
    }

    pub fn fail(&mut self, reason: &str, message: impl Into<String>) {
        self.last_error = Some(LastError {
            at: now(),
            reason: Some(reason.to_string()),
            message: message.into(),
        });
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub version: u32,
    #[serde(default)]
    pub connectors: Vec<Connector>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: VERSION,
            connectors: Vec::new(),
        }
    }
}

pub fn dir(home: &Path) -> PathBuf {
    home.join("gateway")
}

pub fn path(home: &Path) -> PathBuf {
    dir(home).join("connectors.json")
}

fn lock_path(home: &Path) -> PathBuf {
    dir(home).join("connectors.lock")
}

/// The lock a renewal of `key`'s sign-in takes, so two processes never renew one at once.
pub fn renew_lock(home: &Path, key: &str) -> PathBuf {
    dir(home).join(format!("renew-{key}.lock"))
}

/// Now, as the store writes times.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

impl Store {
    pub fn load(home: &Path) -> Result<Store> {
        let file = path(home);
        let raw = match fs::read_to_string(&file) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Store::default()),
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", file.display()));
            }
        };
        serde_json::from_str(&raw).with_context(|| {
            format!(
                "{} is not a list of gateway connectors chatkeep can read",
                file.display()
            )
        })
    }

    fn save(&self, home: &Path) -> Result<()> {
        let text = serde_json::to_string_pretty(self)?;
        write_atomic(&path(home), text.as_bytes())
    }

    /// Change the store under its lock: read it fresh, apply `change`, and write it when
    /// `change` succeeds.
    pub fn update<T>(home: &Path, change: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let _lock = FileLock::acquire(&lock_path(home), LOCK_WAIT)?;
        let mut store = Store::load(home)?;
        let result = change(&mut store)?;
        store.save(home)?;
        Ok(result)
    }

    /// The connector `spec` names: its key, or its name, case ignored. What was typed is not
    /// repeated: it may be an address.
    pub fn find(&self, spec: &str) -> Result<&Connector> {
        let index = self.position(spec)?;
        Ok(&self.connectors[index])
    }

    pub fn find_mut(&mut self, spec: &str) -> Result<&mut Connector> {
        let index = self.position(spec)?;
        Ok(&mut self.connectors[index])
    }

    fn position(&self, spec: &str) -> Result<usize> {
        let spec = spec.trim();
        let exact = self.connectors.iter().position(|c| c.key == spec);
        let loose = || {
            let found: Vec<usize> = self
                .connectors
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    c.key.eq_ignore_ascii_case(spec) || c.name.eq_ignore_ascii_case(spec)
                })
                .map(|(index, _)| index)
                .collect();
            (found.len() == 1).then(|| found[0])
        };
        exact.or_else(loose).ok_or_else(unknown)
    }
}

pub fn unknown() -> anyhow::Error {
    ui::reasoned(
        "unknown_connector",
        "No gateway connector has that key or name. chatkeep claude gateway ls shows them.",
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn connector(key: &str, name: &str) -> Connector {
        Connector {
            key: key.into(),
            name: name.into(),
            url: format!("https://{key}.example.test/mcp"),
            auth: Auth::None,
            state: State::Ready,
            enabled: true,
            disabled_tools: Vec::new(),
            tools: Vec::new(),
            tools_read_at: None,
            oauth: None,
            last_error: None,
            added_at: now(),
        }
    }

    #[test]
    fn a_missing_store_is_empty_and_an_update_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Store::load(dir.path()).unwrap().connectors.is_empty());
        Store::update(dir.path(), |store| {
            store.connectors.push(connector("linear", "Linear"));
            Ok(())
        })
        .unwrap();
        let store = Store::load(dir.path()).unwrap();
        assert_eq!(store.find("LINEAR").unwrap().key, "linear");
        assert!(store.find("nope").is_err());
    }

    #[test]
    fn a_failed_change_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let result: Result<()> = Store::update(dir.path(), |store| {
            store.connectors.push(connector("linear", "Linear"));
            anyhow::bail!("no")
        });
        assert!(result.is_err());
        assert!(!path(dir.path()).exists());
    }
}
