//! The gateway is no longer part of chatkeep: it is a program of its own now, hando. What is
//! left here is the way out for an install that still has the old one. Its launch agent,
//! `dev.chatkeep.gateway`, runs `chatkeep claude gateway serve --http`, and would start a
//! chatkeep that no longer knows that command again and again. So every `claude gateway`
//! command stops and removes that agent, and says where the gateway went.

use anyhow::Result;
use clap::{Args, ValueHint};

use crate::claude::launchd::Agent;
use crate::ui;

/// What every `claude gateway` command answers now.
pub const MOVED: &str =
    "The gateway is no longer part of chatkeep. It is a program of its own now: hando.";

/// Where hando lives.
pub const HANDO: &str = "https://github.com/SherinBloemendaal/hando";

/// The launch agent older versions installed for the gateway's address.
pub const OLD_AGENT: Agent = Agent {
    label: "dev.chatkeep.gateway",
    args: &["claude", "gateway", "serve", "--http"],
    process_type: "Standard",
    what: "the gateway address",
    unsupported: (
        "the gateway address in the background is not available on this system",
        "It needed macOS.",
    ),
};

/// Whatever followed `claude gateway`: every command of the old gateway lands here.
#[derive(Args, Debug, Clone, Default)]
pub struct GatewayArgs {
    #[arg(
        value_name = "ARGS",
        value_hint = ValueHint::Other,
        trailing_var_arg = true,
        allow_hyphen_values = true,
        hide = true
    )]
    pub rest: Vec<String>,
}

/// Why no `claude gateway` command runs any more.
pub fn moved() -> anyhow::Error {
    ui::hinted(
        MOVED,
        format!("Get it at {HANDO} and add your connectors there again."),
    )
}

/// Stop and remove the old launch agent, when this home has one. Whether there was one.
/// Only an agent file in this home's LaunchAgents counts: a run with another HOME, as in a
/// test, leaves launchd alone.
pub fn retire() -> Result<bool> {
    if !OLD_AGENT.installed()? {
        return Ok(false);
    }
    OLD_AGENT.disable()
}

/// What `chatkeep claude gateway ...` does now: clean up after the old one, then say that
/// it moved.
pub fn run() -> anyhow::Error {
    match retire() {
        Ok(true) => ui::ok("Stopped and removed the old gateway address in the background."),
        Ok(false) => {}
        Err(err) => ui::warn(&format!(
            "The old gateway address in the background could not be removed: {err:#}"
        )),
    }
    moved()
}
