//! What keeps the gateway's address answering when no terminal is open: a launch agent,
//! `dev.chatkeep.gateway`, that runs `chatkeep claude gateway serve --http` from login on.
//! A test stands in for it through [`Service`], so no test ever starts a real one.

use anyhow::Result;
use serde_json::Value;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::time::Duration;

use crate::claude::launchd::Agent;

pub const LABEL: &str = "dev.chatkeep.gateway";

const AGENT: Agent = Agent {
    label: LABEL,
    args: &["claude", "gateway", "serve", "--http"],
    process_type: "Standard",
    what: "the gateway address",
    unsupported: (
        "the gateway address in the background is not available on this system",
        "It needs macOS. Run chatkeep claude gateway serve --http yourself instead.",
    ),
};

/// The background service, and the two things about the address that reach outside.
pub trait Service: Send + Sync {
    /// Whether this system can run the service: an error that says why not.
    fn available(&self) -> Result<()>;
    /// Where its file is, or would be.
    fn path(&self) -> Result<PathBuf>;
    fn installed(&self) -> Result<bool>;
    fn running(&self) -> Result<bool>;
    /// Install it and start it. One that runs already is started again, so the chatkeep that
    /// runs this takes over.
    fn start(&self) -> Result<PathBuf>;
    /// Stop and remove it. Whether there was one.
    fn stop(&self) -> Result<bool>;
    /// The chatkeep version that answers `GET /health` on this port, if one does.
    fn version_at(&self, port: u16) -> Option<String>;
    /// Whether nothing listens on this port of 127.0.0.1 yet.
    fn port_free(&self, port: u16) -> bool;
}

/// The real one: launchd on macOS.
pub struct System;

impl Service for System {
    fn available(&self) -> Result<()> {
        // Off macOS the agent has no path, and that error says why.
        AGENT.agent_path().map(|_| ())
    }

    fn path(&self) -> Result<PathBuf> {
        AGENT.agent_path()
    }

    fn installed(&self) -> Result<bool> {
        AGENT.installed()
    }

    fn running(&self) -> Result<bool> {
        AGENT.running()
    }

    fn start(&self) -> Result<PathBuf> {
        AGENT.enable()
    }

    fn stop(&self) -> Result<bool> {
        AGENT.disable()
    }

    fn version_at(&self, port: u16) -> Option<String> {
        version_at(port)
    }

    fn port_free(&self, port: u16) -> bool {
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
    }
}

/// Ask `GET /health` on this port of 127.0.0.1 which chatkeep answers there.
pub fn version_at(port: u16) -> Option<String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(2))
        .redirects(0)
        .build();
    let text = agent
        .get(&format!("http://127.0.0.1:{port}/health"))
        .call()
        .ok()?
        .into_string()
        .ok()?;
    let answer: Value = serde_json::from_str(&text).ok()?;
    if answer.get("name").and_then(Value::as_str) != Some("chatkeep") {
        return None;
    }
    answer
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string)
}
