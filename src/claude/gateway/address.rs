//! The gateway's local address: `gateway/address.json` in chatkeep's home, readable by the
//! user only. It holds the port and the key that is part of the address
//! (`http://127.0.0.1:PORT/mcp/KEY`). This file is the only place the key is kept; it never
//! goes into a log, an error or the history.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use super::oauth;
use super::store;
use crate::engine::fsops::write_atomic;
use crate::ui;

const VERSION: u32 = 1;
/// The port the address uses unless the user picks another.
pub const DEFAULT_PORT: u16 = 47600;
/// The lowest port the user may pick: lower ones need the administrator on some systems.
pub const MIN_PORT: u16 = 1024;
/// Random bytes in a key: 32, so 43 characters of base64url.
const KEY_BYTES: usize = 32;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub version: u32,
    pub port: u16,
    /// The key in the path of the address.
    pub token: String,
    /// When this key was made.
    pub made_at: String,
}

// The key must never end up in a log or a panic message.
impl std::fmt::Debug for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Address")
            .field("version", &self.version)
            .field("port", &self.port)
            .field("token", &"(hidden)")
            .field("made_at", &self.made_at)
            .finish()
    }
}

pub fn path(home: &Path) -> PathBuf {
    store::dir(home).join("address.json")
}

fn damaged(file: &Path) -> anyhow::Error {
    // The parser's own message is left out: it can quote the key.
    ui::reasoned(
        "address_unreadable",
        format!(
            "{} is not an address chatkeep can read. chatkeep claude gateway address new makes a new one.",
            file.display()
        ),
    )
}

fn usable_key(key: &str) -> bool {
    key.len() >= 32
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Address {
    /// A new address on `port`, with a new key.
    pub fn fresh(port: u16) -> Address {
        Address {
            version: VERSION,
            port,
            token: oauth::random(KEY_BYTES),
            made_at: store::now(),
        }
    }

    /// The settings, or `None` when there are none yet.
    pub fn load(home: &Path) -> Result<Option<Address>> {
        let file = path(home);
        let raw = match fs::read_to_string(&file) {
            Ok(raw) => raw,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", file.display()));
            }
        };
        let address: Address = serde_json::from_str(&raw).map_err(|_| damaged(&file))?;
        if !usable_key(&address.token) || address.port < MIN_PORT {
            return Err(damaged(&file));
        }
        Ok(Some(address))
    }

    /// Write the settings whole or not at all, readable by the user only.
    pub fn save(&self, home: &Path) -> Result<()> {
        let file = path(home);
        let text = serde_json::to_string_pretty(self)?;
        write_atomic(&file, text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&file, fs::Permissions::from_mode(0o600))
                .with_context(|| format!("failed to protect {}", file.display()))?;
        }
        Ok(())
    }

    /// The settings, made and written first when there are none.
    pub fn ensure(home: &Path) -> Result<Address> {
        if let Some(address) = Address::load(home)? {
            return Ok(address);
        }
        let address = Address::fresh(DEFAULT_PORT);
        address.save(home)?;
        Ok(address)
    }

    /// The whole address, key and all. Show it only to the user who asked for it.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp/{}", self.port, self.token)
    }
}

/// The address without its key, safe for a log line.
pub fn base(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_address_has_a_long_random_key_and_is_kept_private() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Address::load(dir.path()).unwrap().is_none());
        let made = Address::ensure(dir.path()).unwrap();
        assert_eq!(made.port, DEFAULT_PORT);
        assert_eq!(made.token.len(), 43);
        assert!(usable_key(&made.token));
        assert_ne!(Address::fresh(DEFAULT_PORT).token, made.token);
        assert_eq!(Address::ensure(dir.path()).unwrap(), made);
        assert_eq!(
            made.url(),
            format!("http://127.0.0.1:47600/mcp/{}", made.token)
        );
        assert!(!format!("{made:?}").contains(&made.token));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(path(dir.path())).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_damaged_file_is_refused_without_quoting_it() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(store::dir(dir.path())).unwrap();
        fs::write(
            path(dir.path()),
            r#"{"version": 1, "port": "secret-looking-value", "token": "x", "made_at": "now"}"#,
        )
        .unwrap();
        let err = Address::load(dir.path()).unwrap_err();
        assert!(!format!("{err:#}").contains("secret-looking-value"));
        fs::write(
            path(dir.path()),
            r#"{"version": 1, "port": 47600, "token": "short", "made_at": "now"}"#,
        )
        .unwrap();
        assert!(Address::load(dir.path()).is_err());
    }
}
