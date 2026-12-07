//! The traffic log of the gateway's address: one line per request that reached it, so the
//! owner can see which app used which tool, when, and whether it worked.
//!
//! A line holds only what [`Entry`] has: the time, the kind of request, the client's name, the
//! connector and the tool, whether it worked with a reason word, how long it took and the HTTP
//! status. Never the key or any part of the path, never arguments, results or bodies, never a
//! header other than the cleaned `User-Agent`, and never a message a server wrote.
//!
//! The file is `gateway/traffic.jsonl` in chatkeep's home, readable by the user only. It holds
//! at most [`Limits::max`] lines: a write that would pass that rewrites it to the newest
//! [`Limits::keep`]. A write that fails is dropped: the log never fails a request.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::store;

/// The file name in the gateway's folder.
pub const FILE: &str = "traffic.jsonl";

/// The longest client name kept, in characters.
pub const CLIENT_MAX: usize = 80;

/// The longest unknown tool name kept, in characters.
pub const TOOL_MAX: usize = 120;

/// The traffic log of the gateway in `home`.
pub fn path(home: &Path) -> PathBuf {
    store::dir(home).join(FILE)
}

/// How long the log may grow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most lines the file holds.
    pub max: usize,
    /// How many of the newest lines stay when it would hold more.
    pub keep: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max: 5000,
            keep: 4000,
        }
    }
}

/// What kind of request a line is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `tools/call`.
    Call,
    /// `tools/list`.
    List,
    /// `initialize`.
    Start,
    /// A request the address turned away before it reached the server.
    Refused,
    /// Any other request that got an answer, such as `ping`.
    Other,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::List => "list",
            Self::Start => "start",
            Self::Refused => "refused",
            Self::Other => "other",
        }
    }
}

/// The connector a call went to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub key: String,
    pub name: String,
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// When the request arrived, RFC 3339 in UTC, whole seconds.
    pub at: String,
    pub kind: Kind,
    /// The client's name and version from `initialize`, else its `User-Agent`.
    pub client: Option<String>,
    pub connector: Option<Target>,
    /// The tool's own name for a known tool, the name as asked for an unknown one.
    pub tool: Option<String>,
    pub ok: bool,
    /// A short word that says why, when it did not work.
    pub reason: Option<String>,
    pub duration_ms: u64,
    pub status: u16,
}

/// The time now, as a line keeps it.
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// `text` without control characters and outer spaces, at most `max` characters; `None` when
/// nothing is left.
pub fn clean(text: &str, max: usize) -> Option<String> {
    let kept: String = text.chars().filter(|c| !c.is_control()).collect();
    let short: String = kept.trim().chars().take(max).collect();
    let short = short.trim_end().to_string();
    (!short.is_empty()).then_some(short)
}

/// What the writer knows of the file since its last write, so it need not count again.
#[derive(Debug, Clone, Copy)]
struct Known {
    bytes: u64,
    lines: usize,
}

/// Writes lines to the log, one at a time, from any thread.
pub struct Log {
    path: PathBuf,
    limits: Limits,
    known: Mutex<Option<Known>>,
}

impl Log {
    pub fn new(home: &Path, limits: Limits) -> Self {
        Self {
            path: path(home),
            limits: Limits {
                max: limits.max.max(1),
                keep: limits.keep.clamp(1, limits.max.max(1)),
            },
            known: Mutex::new(None),
        }
    }

    /// Add `entry`. A failure drops the line and nothing else.
    pub fn write(&self, entry: &Entry) {
        let mut known = self
            .known
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match self.append(entry, *known) {
            Ok(now) => *known = Some(now),
            Err(_) => *known = None,
        }
    }

    fn append(&self, entry: &Entry, known: Option<Known>) -> Result<Known> {
        let mut line = serde_json::to_string(entry)?;
        line.push('\n');
        let bytes = match fs::metadata(&self.path) {
            Ok(meta) => meta.len(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
            Err(err) => return Err(err.into()),
        };
        // A line cut short, by a write that failed half way, ends before this one starts.
        let ours = known.is_some_and(|known| known.bytes == bytes);
        if !ours && bytes > 0 && !ends_with_newline(&self.path)? {
            line.insert(0, '\n');
        }
        // Another chatkeep may have emptied the file since: then its size tells.
        let lines = match known {
            Some(known) if known.bytes == bytes => known.lines,
            _ if bytes == 0 => 0,
            _ => count(&read_lossy(&self.path)?),
        };
        if lines + 1 > self.limits.max {
            let text = read_lossy(&self.path)?;
            let mut kept: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
            let skip = kept.len().saturating_sub(self.limits.keep - 1);
            kept.drain(..skip);
            let mut fresh = String::new();
            for old in &kept {
                fresh.push_str(old);
                fresh.push('\n');
            }
            fresh.push_str(line.trim_start_matches('\n'));
            write_private(&self.path, fresh.as_bytes())?;
            return Ok(Known {
                bytes: fresh.len() as u64,
                lines: kept.len() + 1,
            });
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut options = fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path)?;
        // A file made by someone else is made private the first time it is written to.
        #[cfg(unix)]
        if !ours {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(line.as_bytes())?;
        Ok(Known {
            bytes: file.metadata()?.len(),
            lines: lines + 1,
        })
    }
}

/// The file as text; bytes that are no UTF-8 become a replacement character.
fn read_lossy(path: &Path) -> Result<String> {
    Ok(String::from_utf8_lossy(&fs::read(path)?).into_owned())
}

fn ends_with_newline(path: &Path) -> Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0u8; 1];
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

/// The lines of the file that hold something.
fn count(text: &str) -> usize {
    text.lines().filter(|line| !line.trim().is_empty()).count()
}

/// Write `bytes` whole or not at all, readable by the user only.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::engine::fsops::write_atomic(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to protect {}", path.display()))?;
    }
    Ok(())
}

/// The log as it is: how many lines it has, and the entries that can be read, oldest first.
/// A line that cannot be read is left out.
pub struct Read {
    pub total: usize,
    pub entries: Vec<Entry>,
}

pub fn read(home: &Path) -> Result<Read> {
    let file = path(home);
    let bytes = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Read {
                total: 0,
                entries: Vec::new(),
            });
        }
        Err(err) => {
            return Err(err).with_context(|| format!("failed to read {}", file.display()));
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    Ok(Read {
        total: lines.len(),
        entries: lines
            .iter()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect(),
    })
}

/// Which entries to show.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Only calls to this connector: its key, or its name (case ignored).
    pub connector: Option<String>,
    /// Only what did not work.
    pub failed: bool,
}

impl Filter {
    fn keeps(&self, entry: &Entry) -> bool {
        if self.failed && entry.ok {
            return false;
        }
        let Some(wanted) = &self.connector else {
            return true;
        };
        entry.connector.as_ref().is_some_and(|target| {
            target.key.eq_ignore_ascii_case(wanted) || target.name.eq_ignore_ascii_case(wanted)
        })
    }
}

/// The newest `last` entries that `filter` keeps, newest first.
pub fn newest(entries: &[Entry], filter: &Filter, last: usize) -> Vec<Entry> {
    entries
        .iter()
        .rev()
        .filter(|entry| filter.keeps(entry))
        .take(last)
        .cloned()
        .collect()
}

/// Empty the log. Gives how many lines it held; a dry run only counts them.
pub fn clear(home: &Path, dry_run: bool) -> Result<usize> {
    let lines = read(home)?.total;
    let file = path(home);
    if dry_run || !file.exists() {
        return Ok(lines);
    }
    write_private(&file, b"")?;
    Ok(lines)
}

/// `log clear` as a report: what it empties, or that there is nothing to empty.
pub fn clear_report(home: &Path, dry_run: bool) -> Result<crate::engine::Report> {
    let mut report = crate::engine::Report::default();
    let lines = clear(home, dry_run)?;
    if lines == 0 {
        report.skipped.push("the traffic log is empty".to_string());
    } else {
        report.applied.push(format!(
            "empty the traffic log ({}); no copy is kept",
            crate::ui::plural(lines, "entry", "entries")
        ));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: u64) -> Entry {
        Entry {
            at: "2026-12-07T20:15:03Z".into(),
            kind: Kind::Call,
            client: Some("test 1".into()),
            connector: Some(Target {
                key: "docs".into(),
                name: "Docs".into(),
            }),
            tool: Some("echo".into()),
            ok: n.is_multiple_of(2),
            reason: (!n.is_multiple_of(2)).then(|| "bad_answer".into()),
            duration_ms: n,
            status: 200,
        }
    }

    #[test]
    fn clean_drops_control_characters_and_cuts_long_names() {
        assert_eq!(clean("  a\u{7}b\nc  ", 80).as_deref(), Some("abc"));
        assert_eq!(clean("\u{1b}[31m", 80).as_deref(), Some("[31m"));
        assert_eq!(clean(" \t\r\n", 80), None);
        assert_eq!(clean(&"x".repeat(200), 80).unwrap().chars().count(), 80);
        assert_eq!(clean("é".repeat(100).as_str(), 3).as_deref(), Some("ééé"));
    }

    #[test]
    fn a_line_has_exactly_the_documented_fields() {
        let line = serde_json::to_value(entry(1)).unwrap();
        let mut keys: Vec<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "at",
                "client",
                "connector",
                "duration_ms",
                "kind",
                "ok",
                "reason",
                "status",
                "tool"
            ]
        );
        assert_eq!(line["kind"], "call");
        assert_eq!(
            line["connector"],
            serde_json::json!({"key": "docs", "name": "Docs"})
        );
    }

    #[test]
    fn writes_keep_the_newest_lines_at_the_cap() {
        let home = tempfile::tempdir().unwrap();
        let log = Log::new(home.path(), Limits { max: 5, keep: 3 });
        for n in 0..5 {
            log.write(&entry(n));
        }
        assert_eq!(read(home.path()).unwrap().total, 5);
        log.write(&entry(5));
        let now = read(home.path()).unwrap();
        assert_eq!(now.total, 3);
        let kept: Vec<u64> = now.entries.iter().map(|e| e.duration_ms).collect();
        assert_eq!(kept, [3, 4, 5]);
        log.write(&entry(6));
        assert_eq!(read(home.path()).unwrap().total, 4);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(path(home.path()))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_log_emptied_by_another_process_is_counted_again() {
        let home = tempfile::tempdir().unwrap();
        let log = Log::new(home.path(), Limits { max: 3, keep: 2 });
        for n in 0..3 {
            log.write(&entry(n));
        }
        assert_eq!(clear(home.path(), false).unwrap(), 3);
        log.write(&entry(9));
        log.write(&entry(10));
        let now = read(home.path()).unwrap();
        assert_eq!(now.total, 2, "no rotation after the clear");
    }

    #[test]
    fn a_failed_write_is_dropped() {
        let home = tempfile::tempdir().unwrap();
        // The gateway folder is a file: nothing can be written in it.
        fs::write(home.path().join("gateway"), b"").unwrap();
        let log = Log::new(home.path(), Limits::default());
        log.write(&entry(1));
        assert!(read(home.path()).is_err() || read(home.path()).unwrap().total == 0);
    }

    #[test]
    fn unreadable_lines_are_skipped_and_filters_pick_the_newest() {
        let home = tempfile::tempdir().unwrap();
        let log = Log::new(home.path(), Limits::default());
        for n in 0..4 {
            log.write(&entry(n));
        }
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(path(home.path()))
            .unwrap();
        file.write_all(b"{not json\n").unwrap();
        let now = read(home.path()).unwrap();
        assert_eq!(now.total, 5);
        assert_eq!(now.entries.len(), 4);
        let failed = Filter {
            connector: Some("DOCS".into()),
            failed: true,
        };
        let shown: Vec<u64> = newest(&now.entries, &failed, 10)
            .iter()
            .map(|e| e.duration_ms)
            .collect();
        assert_eq!(shown, [3, 1]);
        let other = Filter {
            connector: Some("sentry".into()),
            failed: false,
        };
        assert!(newest(&now.entries, &other, 10).is_empty());
        let last: Vec<u64> = newest(&now.entries, &Filter::default(), 2)
            .iter()
            .map(|e| e.duration_ms)
            .collect();
        assert_eq!(last, [3, 2]);
    }
}
