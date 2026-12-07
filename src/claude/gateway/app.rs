//! The entry `Chatkeep` in `mcpServers` of the Claude app's `claude_desktop_config.json`, that
//! an older version of chatkeep put there to make the app start the gateway. The gateway is no
//! longer started by the app: it answers at its address. `gateway uninstall` takes the old entry
//! out. Every other key of the file is kept as it was. Before a change the file is copied to
//! chatkeep's backups.

use anyhow::{Context, Result};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};

use crate::claude::{Layout, config};
use crate::engine::Report;
use crate::ui;

/// The name of the entry older versions added; the app shows it in its list of servers.
pub const ENTRY: &str = "Chatkeep";

pub fn config_path(layout: &Layout) -> Option<PathBuf> {
    layout
        .desktop_dir
        .as_ref()
        .map(|dir| dir.join("claude_desktop_config.json"))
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
    /// The app's settings file; `None` when the app was not found.
    pub config: Option<PathBuf>,
    pub backup: Option<PathBuf>,
}

/// Take the old entry out, when it is there. Without the app, or without the entry, there is
/// nothing to remove and nothing changes. A dry run changes nothing.
pub fn uninstall(layout: &Layout, home: &Path, dry_run: bool) -> Result<Changed> {
    let Some(path) = config_path(layout) else {
        let mut report = Report::default();
        report.skipped.push(
            "the Claude desktop app was not found on this computer: there is nothing to remove"
                .to_string(),
        );
        return Ok(Changed {
            report,
            config: None,
            backup: None,
        });
    };
    let (report, backup) = change(&path, home, dry_run, |servers, report| {
        if servers.shift_remove(ENTRY).is_none() {
            report.skipped.push(format!(
                "{ENTRY} is not in the Claude app's settings: there is nothing to remove"
            ));
            return false;
        }
        report.applied.push(format!(
            "remove {ENTRY}, which an older version of chatkeep added, from the Claude app's settings"
        ));
        true
    })?;
    Ok(Changed {
        report,
        config: Some(path),
        backup,
    })
}

/// Apply `edit` to `mcpServers` of the settings at `path` and write them when it changed
/// something. A link is followed, so the file it points at is the one written.
fn change(
    path: &Path,
    home: &Path,
    dry_run: bool,
    edit: impl FnOnce(&mut Map<String, Value>, &mut Report) -> bool,
) -> Result<(Report, Option<PathBuf>)> {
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
        return Ok((report, None));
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
    Ok((report, backup))
}
