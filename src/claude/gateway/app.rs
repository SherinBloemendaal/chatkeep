//! The entry `Chatkeep` in `mcpServers` of the Claude app's `claude_desktop_config.json`: it
//! makes the app start `chatkeep claude gateway serve`. Every other key of the file is kept as
//! it was. Before a change the file is copied to chatkeep's backups.

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};

use crate::claude::{Layout, config};
use crate::engine::Report;
use crate::ui;

/// The name of the entry; the app shows it in its list of servers.
pub const ENTRY: &str = "Chatkeep";
pub const ARGS: [&str; 3] = ["claude", "gateway", "serve"];

/// The entry as the app has it now.
#[derive(Debug, Clone, Default)]
pub struct Entry {
    /// The app's settings file; `None` when the app was not found.
    pub config: Option<PathBuf>,
    pub installed: bool,
    /// Whether it starts this very chatkeep with `claude gateway serve`.
    pub points_here: bool,
    /// The program it starts.
    pub command: Option<String>,
    /// This chatkeep.
    pub binary: Option<String>,
}

pub fn config_path(layout: &Layout) -> Option<PathBuf> {
    layout
        .desktop_dir
        .as_ref()
        .map(|dir| dir.join("claude_desktop_config.json"))
}

/// This chatkeep, as the app is to start it.
pub fn binary() -> Result<String> {
    let path = std::env::current_exe().context("chatkeep cannot tell where it is installed")?;
    path.to_str()
        .map(str::to_string)
        .context("the path of chatkeep is not valid text")
}

fn wanted(binary: &str) -> Value {
    json!({"command": binary, "args": ARGS})
}

fn points_at(entry: &Value, binary: &str) -> bool {
    entry.get("command").and_then(Value::as_str) == Some(binary)
        && entry.get("args") == Some(&json!(ARGS))
}

/// The settings file, read; `None` when it does not exist yet.
fn read(path: &Path) -> Result<Option<Value>> {
    config::read(path).map_err(|_| {
        ui::reasoned(
            "config_unreadable",
            format!(
                "{} is not valid JSON, so Chatkeep does not change it. Fix or remove it first.",
                path.display()
            ),
        )
    })
}

pub fn entry(layout: &Layout) -> Entry {
    let binary = binary().ok();
    let Some(path) = config_path(layout) else {
        return Entry {
            binary,
            ..Entry::default()
        };
    };
    let found = read(&path)
        .ok()
        .flatten()
        .and_then(|json| json.get("mcpServers")?.get(ENTRY).cloned());
    Entry {
        config: Some(path),
        installed: found.is_some(),
        points_here: found
            .as_ref()
            .zip(binary.as_deref())
            .is_some_and(|(found, binary)| points_at(found, binary)),
        command: found
            .as_ref()
            .and_then(|found| found.get("command")?.as_str().map(str::to_string)),
        binary,
    }
}

fn no_app() -> anyhow::Error {
    ui::reasoned(
        "no_desktop_app",
        "The Claude desktop app was not found on this computer.",
    )
}

/// A copy of the settings as they were, in chatkeep's backups, readable by the user only.
fn backup(home: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let dir = home.join("backups").join("claude-desktop-config");
    fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
    let mut path = dir.join(format!("claude_desktop_config-{stamp}.json"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("claude_desktop_config-{stamp}-{n}.json"));
        n += 1;
    }
    crate::engine::fsops::write_atomic(&path, bytes)?;
    private(&path)?;
    Ok(path)
}

fn private(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to protect {}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// What changed, and where the old settings were put.
pub struct Changed {
    pub report: Report,
    pub backup: Option<PathBuf>,
}

/// Add the entry, or point it at this chatkeep. A dry run changes nothing.
pub fn install(layout: &Layout, home: &Path, dry_run: bool) -> Result<Changed> {
    let path = config_path(layout).ok_or_else(no_app)?;
    let binary = binary()?;
    change(&path, home, dry_run, |servers, report| {
        match servers.get(ENTRY) {
            Some(found) if points_at(found, &binary) => {
                report
                    .skipped
                    .push(format!("{ENTRY} is in the Claude app's settings already"));
                return false;
            }
            Some(_) => report.applied.push(format!(
                "point {ENTRY} in the Claude app's settings at {binary}"
            )),
            None => report.applied.push(format!(
                "add {ENTRY} to the Claude app's settings, starting {binary}"
            )),
        }
        servers.insert(ENTRY.to_string(), wanted(&binary));
        true
    })
}

/// Take the entry out. A dry run changes nothing.
pub fn uninstall(layout: &Layout, home: &Path, dry_run: bool) -> Result<Changed> {
    let path = config_path(layout).ok_or_else(no_app)?;
    change(&path, home, dry_run, |servers, report| {
        if servers.shift_remove(ENTRY).is_none() {
            report
                .skipped
                .push(format!("{ENTRY} is not in the Claude app's settings"));
            return false;
        }
        report
            .applied
            .push(format!("remove {ENTRY} from the Claude app's settings"));
        true
    })
}

/// Apply `edit` to `mcpServers` of the settings at `path` and write them when it changed
/// something. A link is followed, so the file it points at is the one written.
fn change(
    path: &Path,
    home: &Path,
    dry_run: bool,
    edit: impl FnOnce(&mut Map<String, Value>, &mut Report) -> bool,
) -> Result<Changed> {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let original = match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(err).with_context(|| format!("failed to read {}", path.display())),
    };
    let mut json = read(&path)?.unwrap_or_else(|| json!({}));
    let Some(root) = json.as_object_mut() else {
        return Err(ui::reasoned(
            "config_unreadable",
            format!(
                "{} does not hold the settings Chatkeep expects, so it does not change it.",
                path.display()
            ),
        ));
    };
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(servers) = servers.as_object_mut() else {
        return Err(ui::reasoned(
            "config_unreadable",
            format!(
                "mcpServers in {} is not a list of servers, so Chatkeep does not change it.",
                path.display()
            ),
        ));
    };
    let mut report = Report::default();
    if !edit(servers, &mut report) || dry_run {
        return Ok(Changed {
            report,
            backup: None,
        });
    }
    let backup = original
        .as_deref()
        .map(|bytes| backup(home, bytes))
        .transpose()?;
    config::write(&path, &json)?;
    private(&path)?;
    if let Some(backup) = &backup {
        report
            .applied
            .push(format!("keep the old settings in {}", backup.display()));
    }
    Ok(Changed { report, backup })
}
