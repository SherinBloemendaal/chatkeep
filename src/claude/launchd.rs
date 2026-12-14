//! Per-user launch agents on macOS: what keeps a chatkeep command running in the background,
//! started at login and again whenever it stops. The background sync has one, and older
//! versions had one for the gateway's address.

use anyhow::Result;
use std::path::{Path, PathBuf};

/// One launch agent: its label and what it runs.
#[derive(Debug, Clone, Copy)]
pub struct Agent {
    pub label: &'static str,
    /// The arguments after the chatkeep binary.
    pub args: &'static [&'static str],
    /// `Background` for work that may wait, `Standard` for work a person waits for.
    pub process_type: &'static str,
    /// What it is, in an error: "the background sync".
    pub what: &'static str,
    /// Where `enable` fails on a system without launchd: the error and its hint.
    pub unsupported: (&'static str, &'static str),
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Agent {
    pub fn path(&self, user_home: &Path) -> PathBuf {
        user_home
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{}.plist", self.label))
    }

    /// The agent's file: start `exe` with the agent's arguments at login and keep it running.
    /// `env` carries the settings chatkeep was run with, so the agent uses the same folders.
    pub fn text(&self, exe: &Path, env: &[(String, String)]) -> String {
        let mut vars = String::new();
        if !env.is_empty() {
            vars.push_str("  <key>EnvironmentVariables</key>\n  <dict>\n");
            for (key, value) in env {
                vars.push_str(&format!(
                    "    <key>{}</key>\n    <string>{}</string>\n",
                    xml(key),
                    xml(value)
                ));
            }
            vars.push_str("  </dict>\n");
        }
        let mut args = format!("    <string>{}</string>\n", xml(&exe.to_string_lossy()));
        for arg in self.args {
            args.push_str(&format!("    <string>{}</string>\n", xml(arg)));
        }
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{}</string>
  <key>ProgramArguments</key>
  <array>
{args}  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>{}</string>
{vars}</dict>
</plist>
"#,
            xml(self.label),
            xml(self.process_type),
        )
    }
}

/// The settings a background chatkeep has to inherit.
pub fn inherited_env() -> Vec<(String, String)> {
    ["CHATKEEP_HOME", "CLAUDE_CONFIG_DIR", "CHATKEEP_NO_INDEX"]
        .into_iter()
        .filter_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| (key.to_string(), value))
        })
        .collect()
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use anyhow::{Context, bail};
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;

    fn user_home() -> Result<PathBuf> {
        dirs::home_dir().context("could not determine home directory")
    }

    fn domain() -> Result<String> {
        let uid = std::fs::metadata(user_home()?)?.uid();
        Ok(format!("gui/{uid}"))
    }

    fn launchctl(args: &[&str]) -> Result<std::process::Output> {
        Command::new("launchctl")
            .args(args)
            .output()
            .context("failed to run launchctl")
    }

    impl Agent {
        pub fn agent_path(&self) -> Result<PathBuf> {
            Ok(self.path(&user_home()?))
        }

        /// Whether launchd runs the agent of this home. One with the same label that was
        /// loaded from another home's file is not ours: a run with another `HOME` must not
        /// report it, and must never stop it.
        pub fn running(&self) -> Result<bool> {
            let printed = launchctl(&["print", &format!("{}/{}", domain()?, self.label)])?;
            if !printed.status.success() {
                return Ok(false);
            }
            let ours = format!("path = {}", self.agent_path()?.display());
            Ok(String::from_utf8_lossy(&printed.stdout)
                .lines()
                .any(|line| line.trim() == ours))
        }

        pub fn installed(&self) -> Result<bool> {
            Ok(self.agent_path()?.is_file())
        }

        /// Write the agent for this chatkeep and start it. One that runs already is stopped
        /// first, whatever binary it pointed at, so this binary takes over.
        pub fn enable(&self) -> Result<PathBuf> {
            let exe = std::env::current_exe().context("cannot find the chatkeep binary")?;
            let path = self.agent_path()?;
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let domain = domain()?;
            if self.running()? {
                launchctl(&["bootout", &format!("{domain}/{}", self.label)])?;
            }
            std::fs::write(&path, self.text(&exe, &inherited_env()))
                .with_context(|| format!("failed to write {}", path.display()))?;
            let started = launchctl(&["bootstrap", &domain, &path.to_string_lossy()])?;
            if !started.status.success() {
                bail!(
                    "launchctl could not start {}: {}",
                    self.what,
                    String::from_utf8_lossy(&started.stderr).trim()
                );
            }
            Ok(path)
        }

        /// Stop and remove the agent. Returns whether there was one.
        pub fn disable(&self) -> Result<bool> {
            let path = self.agent_path()?;
            let was_running = self.running()?;
            if was_running {
                launchctl(&["bootout", &format!("{}/{}", domain()?, self.label)])?;
            }
            let existed = path.is_file();
            if existed {
                std::fs::remove_file(&path)
                    .with_context(|| format!("failed to remove {}", path.display()))?;
            }
            Ok(existed || was_running)
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::*;

    impl Agent {
        fn unsupported(&self) -> anyhow::Error {
            crate::ui::hinted(self.unsupported.0, self.unsupported.1)
        }

        pub fn agent_path(&self) -> Result<PathBuf> {
            Err(self.unsupported())
        }

        pub fn running(&self) -> Result<bool> {
            Ok(false)
        }

        pub fn installed(&self) -> Result<bool> {
            Ok(false)
        }

        pub fn enable(&self) -> Result<PathBuf> {
            Err(self.unsupported())
        }

        pub fn disable(&self) -> Result<bool> {
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENT: Agent = Agent {
        label: "dev.chatkeep.test",
        args: &["claude", "gateway", "serve", "--http"],
        process_type: "Standard",
        what: "the test",
        unsupported: ("no", "none"),
    };

    #[test]
    fn the_agent_runs_its_arguments_and_escapes_them() {
        let text = AGENT.text(Path::new("/opt/a&b/chatkeep"), &[]);
        assert!(text.contains("<string>dev.chatkeep.test</string>"));
        assert!(text.contains(
            "    <string>/opt/a&amp;b/chatkeep</string>\n    <string>claude</string>\n    <string>gateway</string>\n    <string>serve</string>\n    <string>--http</string>\n  </array>"
        ));
        assert!(text.contains("<key>ProcessType</key>\n  <string>Standard</string>"));
        assert!(text.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(
            AGENT
                .path(Path::new("/Users/me"))
                .ends_with("Library/LaunchAgents/dev.chatkeep.test.plist")
        );
    }
}
