//! The background runner of `chatkeep claude sync watch`: a per-user launch agent on macOS.

use anyhow::Result;
use std::path::{Path, PathBuf};

use super::launchd::Agent;
use crate::ui;

pub const LABEL: &str = "dev.chatkeep.sync";

const AGENT: Agent = Agent {
    label: LABEL,
    args: &["claude", "sync", "watch"],
    process_type: "Background",
    what: "the background sync",
    unsupported: (
        "the background sync is only built for macOS so far",
        "Start chatkeep claude sync watch yourself when you log in.",
    ),
};

pub fn agent_path(user_home: &Path) -> PathBuf {
    AGENT.path(user_home)
}

/// The launch agent: start the watcher at login and keep it running. `env` carries the
/// settings chatkeep was run with, so the agent uses the same folders.
pub fn agent_text(exe: &Path, env: &[(String, String)]) -> String {
    AGENT.text(exe, env)
}

pub fn running() -> Result<bool> {
    AGENT.running()
}

pub fn installed() -> Result<bool> {
    AGENT.installed()
}

pub fn enable() -> Result<PathBuf> {
    AGENT.enable()
}

/// Stop and remove the runner. Returns whether there was one.
pub fn disable() -> Result<bool> {
    AGENT.disable()
}

/// One line on what the runner is doing.
pub fn status_line(home: &Path) -> Result<String> {
    let state = match (installed()?, running()?) {
        (true, true) => "on: syncing in the background",
        (true, false) => {
            "installed, but not running; turn it on again with chatkeep claude sync auto on"
        }
        (false, _) => "off",
    };
    Ok(format!(
        "background sync is {state} (see what it did with chatkeep claude sync log; file: {})",
        ui::home_relative(&super::sync::log_path(home).display().to_string())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_starts_the_watcher_and_keeps_its_settings() {
        let text = agent_text(
            Path::new("/opt/a&b/chatkeep"),
            &[("CHATKEEP_HOME".to_string(), "/state/<x>".to_string())],
        );
        assert!(text.contains("<string>/opt/a&amp;b/chatkeep</string>"));
        assert!(text.contains(
            "<string>claude</string>\n    <string>sync</string>\n    <string>watch</string>"
        ));
        assert!(text.contains("<key>CHATKEEP_HOME</key>\n    <string>/state/&lt;x&gt;</string>"));
        assert!(text.contains("<key>KeepAlive</key>\n  <true/>"));
        assert!(!agent_text(Path::new("/x"), &[]).contains("EnvironmentVariables"));
        assert!(
            agent_path(Path::new("/Users/me"))
                .ends_with("Library/LaunchAgents/dev.chatkeep.sync.plist")
        );
    }
}
