//! The session list of the Claude desktop app: one `local_<id>.json` per session in
//! `claude-code-sessions/<account>/<organization>/`, pointing at a Claude Code session id and
//! the folder it runs in.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use super::Layout;

#[derive(Debug, Clone)]
pub struct DesktopSession {
    pub file: PathBuf,
    pub account: String,
    pub organization: String,
    /// The Claude Code session id, the name of its transcript.
    pub cli_session: Option<String>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    /// When the app last wrote the entry: the chat's last activity, as far as the list knows.
    pub modified: Option<SystemTime>,
}

/// What one session file said, kept between two looks: the sync watcher lists the sessions
/// every round, the app keeps thousands of them, and it rewrites a file each time its chat is
/// focused. A file is read again only when its size or modification time changed.
#[derive(Debug, Clone)]
struct Seen {
    /// Size and modification time at the look; without them the file is read every time.
    stamp: Option<(u64, SystemTime)>,
    cli_session: Option<String>,
    cwd: Option<String>,
    title: Option<String>,
}

static SEEN: LazyLock<Mutex<HashMap<PathBuf, Seen>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn sessions(layout: &Layout) -> Result<Vec<DesktopSession>> {
    let Some(root) = layout.desktop_sessions_dir() else {
        return Ok(Vec::new());
    };
    // A poisoned lock only means an earlier look panicked: start over from an empty memory.
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| {
        let mut seen = poisoned.into_inner();
        seen.clear();
        seen
    });
    let mut kept = HashMap::with_capacity(seen.len());
    let mut found = Vec::new();
    for account in subdirs(&root)? {
        for organization in subdirs(&account)? {
            for entry in fs::read_dir(&organization)
                .with_context(|| format!("failed to read {}", organization.display()))?
            {
                let file = entry?.path();
                let is_session = file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("local_") && name.ends_with(".json"));
                if !is_session {
                    continue;
                }
                let Some(entry) = look(&file, &seen)? else {
                    continue;
                };
                found.push(DesktopSession {
                    account: name_of(&account),
                    organization: name_of(&organization),
                    cli_session: entry.cli_session.clone(),
                    cwd: entry.cwd.clone(),
                    title: entry.title.clone(),
                    modified: entry.stamp.map(|(_, modified)| modified),
                    file: file.clone(),
                });
                kept.insert(file, entry);
            }
        }
    }
    // Files that are gone are forgotten.
    *seen = kept;
    found.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(found)
}

/// One session file, from memory when its size and modification time are what they were at
/// the last look, else read anew.
fn look(file: &Path, seen: &HashMap<PathBuf, Seen>) -> Result<Option<Seen>> {
    let stamp = fs::metadata(file)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    if let Some(known) = seen
        .get(file)
        .filter(|known| stamp.is_some() && known.stamp == stamp)
    {
        return Ok(Some(known.clone()));
    }
    let Some(json) = read_json(file)? else {
        return Ok(None);
    };
    let text = |key: &str| json.get(key).and_then(Value::as_str).map(str::to_string);
    Ok(Some(Seen {
        stamp,
        cli_session: text("cliSessionId"),
        cwd: text("cwd"),
        title: text("title"),
    }))
}

/// A session file that is not valid JSON is skipped: the app may be writing it, and the list
/// only informs what chatkeep rewrites, never what it deletes.
fn read_json(file: &Path) -> Result<Option<Value>> {
    let raw =
        fs::read_to_string(file).with_context(|| format!("failed to read {}", file.display()))?;
    Ok(serde_json::from_str(&raw).ok())
}

pub(super) fn subdirs(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

pub(super) fn name_of(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn write(file: &Path, cwd: &str, modified: SystemTime) {
        fs::write(
            file,
            format!(r#"{{"cliSessionId":"abc","cwd":"{cwd}","title":"t"}}"#),
        )
        .unwrap();
        fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }

    #[test]
    fn an_unchanged_file_comes_from_memory_and_a_changed_one_is_read_anew() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("local_1.json");
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        write(&file, "/a", at);
        let mut seen = HashMap::new();
        let first = look(&file, &seen).unwrap().unwrap();
        assert_eq!(first.cwd.as_deref(), Some("/a"));
        seen.insert(file.clone(), first);

        // Same size and time: the memory answers, even though the content differs.
        write(&file, "/b", at);
        assert_eq!(
            look(&file, &seen).unwrap().unwrap().cwd.as_deref(),
            Some("/a")
        );

        // A new modification time: the file is read again.
        write(&file, "/b", at + Duration::from_secs(1));
        assert_eq!(
            look(&file, &seen).unwrap().unwrap().cwd.as_deref(),
            Some("/b")
        );
    }

    #[test]
    fn a_file_that_is_not_json_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("local_2.json");
        fs::write(&file, "{half").unwrap();
        assert!(look(&file, &HashMap::new()).unwrap().is_none());
    }
}
