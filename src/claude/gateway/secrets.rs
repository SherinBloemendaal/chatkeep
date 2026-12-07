//! The sign-ins of the gateway, in the macOS login Keychain under chatkeep's own service name.
//! A secret never leaves this module except to go on an HTTP request or to the system's
//! Keychain tool: it is not printed, logged, put in an error, put on a command line, or
//! written to a file.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ui;

/// The Keychain service every item of the gateway is kept under; the account is the
/// connector's key.
pub const SERVICE: &str = "chatkeep-gateway";

/// What chatkeep keeps for one connector.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Secret {
    Oauth(Tokens),
    Key { key: String },
}

/// A sign-in, with the client it was issued to: renewal uses these, so the item is whole by
/// itself even when the list of connectors was written by an older sign-in.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Seconds since 1970. `None`: the server did not say, so it is renewed after a 401 only.
    #[serde(default)]
    pub expires_at: Option<i64>,
    pub client_id: String,
    pub token_endpoint: String,
    #[serde(default)]
    pub resource: Option<String>,
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Oauth(tokens) => tokens.fmt(f),
            Self::Key { .. } => f.write_str("Key { .. }"),
        }
    }
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tokens")
            .field("renewable", &self.refresh_token.is_some())
            .field("expires_at", &self.expires_at)
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// Where the secrets are kept. The real one is the macOS Keychain; tests use [`Memory`].
pub trait Keychain: Send + Sync {
    /// Fails with reason `keychain_unavailable` where secrets cannot be kept.
    fn available(&self) -> Result<()>;
    fn read(&self, account: &str) -> Result<Option<Secret>>;
    fn write(&self, account: &str, secret: &Secret) -> Result<()>;
    /// Whether there was an item to remove.
    fn delete(&self, account: &str) -> Result<bool>;
}

fn encode(secret: &Secret) -> Result<Vec<u8>> {
    serde_json::to_vec(secret).context("the sign-in could not be put into words")
}

fn decode(account: &str, bytes: &[u8]) -> Result<Secret> {
    // The parser's message could quote the item, so it is dropped.
    serde_json::from_slice(bytes)
        .map_err(|_| anyhow::anyhow!("the Keychain item of {account} cannot be read"))
}

pub fn unavailable() -> anyhow::Error {
    ui::reasoned(
        "keychain_unavailable",
        "The gateway keeps its sign-ins in the macOS Keychain, so it only signs in on a Mac.",
    )
}

/// The system's own: the Keychain on macOS, nothing elsewhere. The Keychain is one per
/// user, whatever chatkeep's home is, so the items of a home other than the user's own get
/// that home in their name: a test run or a second home never reads, replaces or removes
/// the sign-ins of the real one.
pub fn system(home: &std::path::Path) -> std::sync::Arc<dyn Keychain> {
    #[cfg(target_os = "macos")]
    {
        std::sync::Arc::new(mac::MacKeychain {
            scope: mac::scope_of(home, mac::own_home().as_deref()),
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        std::sync::Arc::new(Unsupported)
    }
}

#[cfg(target_os = "macos")]
mod mac {
    //! The Keychain ties an item to the program that made it, by its signature. chatkeep is
    //! not signed with a developer certificate, so each new version counts as another program:
    //! macOS would ask for the Keychain password again, for every item, after every update,
    //! also when the Claude app runs chatkeep in the background and nobody sees the question.
    //! So the items are made and read by the system's own `/usr/bin/security`, as other
    //! command line tools do. They are kept encrypted in the user's login Keychain and locked
    //! with it; what runs as the user can read them through the same tool.
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    const TOOL: &str = "/usr/bin/security";
    /// The exit status of the tool for `errSecItemNotFound`.
    const NOT_FOUND: i32 = 44;
    /// The tool reads a command of at most 4096 characters from its input and cuts a longer
    /// one short without saying so, so a secret is kept in pieces of this many characters.
    const PIECE: usize = 3000;
    const MAX_PIECES: usize = 64;

    pub struct MacKeychain {
        /// What follows the connector's key in the name of an item; empty for the user's
        /// own home.
        pub scope: String,
    }

    /// The home folder of the user as the system has it. `HOME` is not asked: a run that
    /// points it elsewhere still shares the user's Keychain.
    pub fn own_home() -> Option<std::path::PathBuf> {
        use std::os::unix::ffi::OsStringExt;

        let mut buffer = vec![0u8; 16 * 1024];
        let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: `entry` and `buffer` outlive the call, and `found` is only read after it
        // returned 0 and is not null, when it points at `entry`.
        let status = unsafe {
            libc::getpwuid_r(
                libc::getuid(),
                &mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            )
        };
        if status != 0 || found.is_null() || entry.pw_dir.is_null() {
            return None;
        }
        // SAFETY: `pw_dir` points at a C string inside `buffer`, which is still alive.
        let dir = unsafe { std::ffi::CStr::from_ptr(entry.pw_dir) };
        Some(std::ffi::OsString::from_vec(dir.to_bytes().to_vec()).into())
    }

    /// Empty when `home` is `.chatkeep` in the user's own home folder, else `@` and 12 hex
    /// characters made from the path of `home`.
    pub fn scope_of(home: &std::path::Path, own: Option<&std::path::Path>) -> String {
        use sha2::{Digest, Sha256};

        let resolved = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        let default = own.map(|own| {
            let default = own.join(".chatkeep");
            std::fs::canonicalize(&default).unwrap_or(default)
        });
        if default.as_deref() == Some(resolved.as_path()) {
            return String::new();
        }
        let digest = Sha256::digest(resolved.as_os_str().as_encoded_bytes());
        let hex: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
        format!("@{hex}")
    }

    /// Whether `text` can stand in a command of the tool as one word.
    pub(super) fn word(text: &str) -> bool {
        !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.@/".contains(&b))
    }

    fn tool() -> Command {
        let mut command = Command::new(TOOL);
        command.stdin(Stdio::null()).stderr(Stdio::null());
        command
    }

    /// Whether the user has a Keychain to keep things in. Asked first, because the tool
    /// puts a window on screen when it is told to keep something and finds none.
    fn has_keychain() -> bool {
        tool()
            .args(["default-keychain", "-d", "user"])
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// One piece, or `None` when there is no such item.
    fn find(item: &str) -> Result<Option<String>, i32> {
        let output = tool()
            .args(["find-generic-password", "-s", SERVICE, "-a", item, "-w"])
            .output()
            .map_err(|_| -1)?;
        match output.status.code() {
            Some(0) => {
                let text = String::from_utf8(output.stdout).map_err(|_| -1)?;
                Ok(Some(text.trim_end_matches('\n').to_string()))
            }
            Some(NOT_FOUND) => Ok(None),
            Some(code) => Err(code),
            None => Err(-1),
        }
    }

    /// Whether there was such an item.
    fn remove(item: &str) -> Result<bool, i32> {
        let status = tool()
            .args(["delete-generic-password", "-s", SERVICE, "-a", item])
            .stdout(Stdio::null())
            .status()
            .map_err(|_| -1)?;
        match status.code() {
            Some(0) => Ok(true),
            Some(NOT_FOUND) => Ok(false),
            Some(code) => Err(code),
            None => Err(-1),
        }
    }

    /// Keep one piece. It goes to the tool on its input, never on a command line, where
    /// other users of the Mac could read it.
    fn keep(item: &str, piece: &str) -> Result<(), i32> {
        let mut child = Command::new(TOOL)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| -1)?;
        let line = format!("add-generic-password -U -s {SERVICE} -a {item} -w {piece}\n");
        let written = child
            .stdin
            .take()
            .ok_or(-1)
            .and_then(|mut stdin| stdin.write_all(line.as_bytes()).map_err(|_| -1));
        let status = child.wait().map_err(|_| -1)?;
        written?;
        match status.code() {
            Some(0) => Ok(()),
            Some(code) => Err(code),
            None => Err(-1),
        }
    }

    impl MacKeychain {
        /// The name of piece `index` of the item of `account`.
        fn item(&self, account: &str, index: usize) -> Result<String> {
            let item = format!("{account}{}/{index}", self.scope);
            anyhow::ensure!(
                word(&item),
                "the Keychain cannot keep a sign-in under the name {account}"
            );
            Ok(item)
        }

        /// Every piece there is, in order, as `total:data`.
        fn pieces(&self, account: &str) -> Result<Vec<String>> {
            let refused = |code: i32| {
                anyhow::anyhow!("the Keychain did not give the sign-in of {account} (code {code})")
            };
            let mut pieces = Vec::new();
            while pieces.len() < MAX_PIECES {
                match find(&self.item(account, pieces.len())?).map_err(refused)? {
                    Some(piece) => pieces.push(piece),
                    None => break,
                }
            }
            Ok(pieces)
        }
    }

    /// The secret as text the tool takes as one word.
    pub(super) fn armor(secret: &Secret) -> Result<String> {
        use base64::Engine;
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(encode(secret)?))
    }

    pub(super) fn unarmor(account: &str, pieces: &[String]) -> Result<Secret> {
        use base64::Engine;
        let broken = || anyhow::anyhow!("the Keychain item of {account} cannot be read");
        let split = |piece: &String| -> Option<(usize, String)> {
            let (total, data) = piece.split_once(':')?;
            Some((total.parse().ok()?, data.to_string()))
        };
        let (total, _) = pieces.first().and_then(split).ok_or_else(broken)?;
        // Pieces of an older, longer sign-in may still follow the ones that count.
        let counted = pieces
            .get(..total)
            .filter(|_| total > 0)
            .ok_or_else(broken)?;
        let mut text = String::new();
        for piece in counted {
            let (of, data) = split(piece).ok_or_else(broken)?;
            anyhow::ensure!(of == total, broken());
            text.push_str(&data);
        }
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .map_err(|_| broken())?;
        decode(account, &bytes)
    }

    impl Keychain for MacKeychain {
        fn available(&self) -> Result<()> {
            Ok(())
        }

        fn read(&self, account: &str) -> Result<Option<Secret>> {
            let pieces = self.pieces(account)?;
            if pieces.is_empty() {
                return Ok(None);
            }
            unarmor(account, &pieces).map(Some)
        }

        fn write(&self, account: &str, secret: &Secret) -> Result<()> {
            let refused = |code: i32| {
                anyhow::anyhow!("the Keychain did not keep the sign-in of {account} (code {code})")
            };
            anyhow::ensure!(
                has_keychain(),
                "this user has no Keychain to keep the sign-in of {account} in"
            );
            let text = armor(secret)?;
            let chunks: Vec<&str> = text
                .as_bytes()
                .chunks(PIECE)
                .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
                .collect();
            anyhow::ensure!(
                chunks.len() <= MAX_PIECES,
                "the sign-in of {account} is too long to keep"
            );
            for (index, chunk) in chunks.iter().enumerate() {
                let piece = format!("{}:{chunk}", chunks.len());
                keep(&self.item(account, index)?, &piece).map_err(refused)?;
            }
            let mut stale = chunks.len();
            while stale < MAX_PIECES && remove(&self.item(account, stale)?).map_err(refused)? {
                stale += 1;
            }
            // The tool cuts a long command short without an error, so what was kept is read
            // back before it counts.
            anyhow::ensure!(
                self.read(account)?.as_ref() == Some(secret),
                "the Keychain did not keep the sign-in of {account} whole"
            );
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<bool> {
            let refused = |code: i32| {
                anyhow::anyhow!(
                    "the Keychain did not remove the sign-in of {account} (code {code})"
                )
            };
            let mut removed = 0;
            while removed < MAX_PIECES && remove(&self.item(account, removed)?).map_err(refused)? {
                removed += 1;
            }
            Ok(removed > 0)
        }
    }
}

/// Every system but macOS: there is nowhere chatkeep keeps a secret.
pub struct Unsupported;

impl Keychain for Unsupported {
    fn available(&self) -> Result<()> {
        Err(unavailable())
    }

    fn read(&self, _account: &str) -> Result<Option<Secret>> {
        Err(unavailable())
    }

    fn write(&self, _account: &str, _secret: &Secret) -> Result<()> {
        Err(unavailable())
    }

    fn delete(&self, _account: &str) -> Result<bool> {
        Err(unavailable())
    }
}

/// A Keychain in memory, for tests. It keeps the bytes the real one would, and counts every
/// time it is asked.
#[derive(Default)]
pub struct Memory {
    items: Mutex<BTreeMap<String, Vec<u8>>>,
    uses: AtomicUsize,
}

impl Memory {
    /// How often it was read, written or asked to remove something.
    pub fn uses(&self) -> usize {
        self.uses.load(Ordering::SeqCst)
    }

    pub fn accounts(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Vec<u8>>> {
        self.items
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Keychain for Memory {
    fn available(&self) -> Result<()> {
        Ok(())
    }

    fn read(&self, account: &str) -> Result<Option<Secret>> {
        self.uses.fetch_add(1, Ordering::SeqCst);
        self.lock()
            .get(account)
            .map(|bytes| decode(account, bytes))
            .transpose()
    }

    fn write(&self, account: &str, secret: &Secret) -> Result<()> {
        self.uses.fetch_add(1, Ordering::SeqCst);
        self.lock().insert(account.to_string(), encode(secret)?);
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<bool> {
        self.uses.fetch_add(1, Ordering::SeqCst);
        Ok(self.lock().remove(account).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_never_shows_in_a_debug_line() {
        let secret = Secret::Oauth(Tokens {
            access_token: "AT-SECRET".into(),
            refresh_token: Some("RT-SECRET".into()),
            expires_at: Some(1),
            client_id: "client".into(),
            token_endpoint: "https://as.test/token".into(),
            resource: None,
        });
        let line = format!("{secret:?}");
        assert!(!line.contains("SECRET"), "{line}");
        let key = Secret::Key {
            key: "KEY-SECRET".into(),
        };
        assert!(!format!("{key:?}").contains("SECRET"));
    }

    #[test]
    fn memory_keeps_what_it_was_given() {
        let memory = Memory::default();
        let key = Secret::Key { key: "k".into() };
        assert_eq!(memory.read("a").unwrap(), None);
        memory.write("a", &key).unwrap();
        assert_eq!(memory.read("a").unwrap(), Some(key));
        assert!(memory.delete("a").unwrap());
        assert!(!memory.delete("a").unwrap());
        assert_eq!(memory.uses(), 5);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_the_users_own_home_gets_plain_item_names() {
        use std::path::Path;

        let own = Path::new("/Users/me");
        assert_eq!(
            mac::scope_of(Path::new("/Users/me/.chatkeep"), Some(own)),
            ""
        );
        let other = mac::scope_of(Path::new("/tmp/elsewhere/.chatkeep"), Some(own));
        assert_eq!(other.len(), 13);
        assert!(other.starts_with('@'));
        assert_ne!(other, mac::scope_of(Path::new("/tmp/third"), Some(own)));
        // Without knowing the user's home nothing counts as their own.
        assert!(!mac::scope_of(Path::new("/Users/me/.chatkeep"), None).is_empty());
        assert!(mac::own_home().is_some());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_secret_in_pieces_is_put_together_again() {
        let secret = Secret::Key {
            key: "k".repeat(5000),
        };
        let text = mac::armor(&secret).unwrap();
        assert!(mac::word(&text));
        let chunks: Vec<&str> = text
            .as_bytes()
            .chunks(3000)
            .map(|chunk| std::str::from_utf8(chunk).unwrap())
            .collect();
        assert!(chunks.len() > 1);
        let mut pieces: Vec<String> = chunks
            .iter()
            .map(|chunk| format!("{}:{chunk}", chunks.len()))
            .collect();
        assert_eq!(mac::unarmor("a", &pieces).unwrap(), secret);
        // What is left of an older, longer secret is passed over.
        pieces.push("9:leftover".into());
        assert_eq!(mac::unarmor("a", &pieces).unwrap(), secret);
        // A piece that is missing, or of another secret, is no secret at all.
        assert!(mac::unarmor("a", &pieces[..1]).is_err());
        pieces[1] = "9:other".into();
        assert!(mac::unarmor("a", &pieces).is_err());
        assert!(!mac::word("a b") && !mac::word("a\"b") && !mac::word(""));
    }

    #[test]
    fn elsewhere_nothing_is_kept() {
        let err = Unsupported.read("a").unwrap_err();
        let reason = err
            .chain()
            .find_map(|cause| cause.downcast_ref::<ui::Reasoned>())
            .map(|reasoned| reasoned.reason);
        assert_eq!(reason, Some("keychain_unavailable"));
    }
}
