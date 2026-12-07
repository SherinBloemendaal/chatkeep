//! The gateway: chatkeep as one local MCP server that the Claude desktop app starts. Behind
//! it chatkeep connects to the user's remote MCP servers (connectors, over streamable HTTP),
//! signs in to each of them itself, and hands their tools on to Claude. A server in the app's
//! `claude_desktop_config.json` belongs to this computer, not to an account, so a connector
//! added once here reaches every account of the app.
//!
//! The gateway keeps only sign-ins chatkeep obtained itself: the tokens of its own sign-ins
//! and the keys the user gave it, in the macOS login Keychain under chatkeep's own
//! service name. It never reads the Claude app's tokens, cookies or Keychain entries; what
//! `connectors` says about those stays true. The list of connectors holds no secret.
//!
//! The same gateway also answers as one address on this computer (`serve --http`), for MCP
//! clients other than the app: Claude Code in a terminal, Cursor and the like. That address
//! holds a key of its own, kept in `gateway/address.json` (see [`address`]).

pub mod address;
pub mod app;
pub mod args;
pub mod cmd;
pub mod endpoint;
pub mod http;
pub mod local;
pub mod lock;
pub mod mcp;
pub mod names;
pub mod oauth;
pub mod ops;
pub mod refresh;
pub mod secrets;
pub mod serve;
pub mod service;
pub mod signin;
pub mod store;
pub mod tokens;

use anyhow::Result;
use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::sync::Arc;

use secrets::Keychain;
use service::Service;

/// What the gateway's work needs from a run: chatkeep's home and where secrets are kept.
#[derive(Clone)]
pub struct Ctx {
    pub home: PathBuf,
    pub keychain: Arc<dyn Keychain>,
}

/// Opens the sign-in page.
pub trait Browser: Send + Sync {
    fn open(&self, url: &str) -> Result<()>;
}

/// Gives the key `set-key` keeps. It never comes from the command line.
pub trait KeyInput: Send + Sync {
    fn read(&self, interactive: bool) -> Result<String>;
}

/// The parts of the outside world the gateway uses, so a test can stand in for each.
#[derive(Clone)]
pub struct Hooks {
    pub keychain: Arc<dyn Keychain>,
    pub browser: Arc<dyn Browser>,
    pub input: Arc<dyn KeyInput>,
    /// What keeps the address answering in the background.
    pub service: Arc<dyn Service>,
}

impl Hooks {
    pub fn system(home: &std::path::Path) -> Self {
        Self {
            keychain: secrets::system(home),
            browser: Arc::new(SystemBrowser),
            input: Arc::new(Stdin),
            service: Arc::new(service::System),
        }
    }
}

/// The user's default browser.
pub struct SystemBrowser;

impl Browser for SystemBrowser {
    fn open(&self, url: &str) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            let status = std::process::Command::new("/usr/bin/open")
                .arg(url)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if status.is_ok_and(|status| status.success()) {
                return Ok(());
            }
            Err(crate::ui::reasoned(
                "sign_in_failed",
                "Chatkeep could not open the sign-in page in the browser.",
            ))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = url;
            Err(secrets::unavailable())
        }
    }
}

/// The key from stdin: typed without echo in a terminal, read to the end otherwise.
pub struct Stdin;

impl KeyInput for Stdin {
    fn read(&self, interactive: bool) -> Result<String> {
        if interactive && std::io::stdin().is_terminal() {
            return Ok(dialoguer::Password::new().with_prompt("Key").interact()?);
        }
        let mut text = String::new();
        std::io::stdin()
            .take(MAX_KEY as u64 + 2)
            .read_to_string(&mut text)?;
        Ok(text)
    }
}

/// The longest key chatkeep takes.
pub const MAX_KEY: usize = 8 * 1024;

impl Ctx {
    pub fn of(rt: &crate::claude::Runtime) -> Self {
        Self {
            home: rt.layout.chatkeep_home.clone(),
            keychain: rt.gateway.keychain.clone(),
        }
    }
}
