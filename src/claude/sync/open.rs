//! Which organization the desktop app has open, read from the app's own log.
//!
//! The app holds the chat list and the task list of one organization at a time, and writes its
//! own copy back over any change to them. Its settings only name the account. Its log says
//! more: every time it loads an organization it writes
//!
//! ```text
//! 2026-12-02 17:22:29 [info] [LocalSessionManager] Initialization succeeded ... accountId=A, orgId=O, existingSessions=188
//! 2026-12-02 17:22:29 [info] Loaded 98 persisted sessions from .../claude-code-sessions/A/O (...)
//! 2026-12-02 17:22:29 [info] [CCDScheduledTasks] Initialized { accountId: 'A', orgId: 'O' }
//! ```
//!
//! and before a switch `[LocalSessionManager] Org changed from X to Y, reinitializing sessions`
//! and `[CCDScheduledTasks] Reset`. A log is only a trace, so it is believed only when all of
//! it fits; on any doubt the answer is "not known", and every list of the account waits as it
//! did before chatkeep read the log.
//!
//! The same lines say which lists the app opened earlier and has left since. With several
//! accounts signed in, the app keeps a chat that was at work at a switch in memory, and goes
//! on saving its entry in the list it left, until it opens that list again or quits. So a
//! list that was left is not simply free: see `AppState` in the sync.

use chrono::offset::LocalResult;
use regex::bytes::Regex;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use super::super::Layout;

/// The organization the app has open, of the account it is signed in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Organization {
    pub id: String,
    /// The log also says the app loaded the task list of this organization, and of no other
    /// since.
    pub tasks: bool,
}

/// What the app's log says since the app started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Look {
    /// When the app started, in seconds since 1970.
    pub started: i64,
    /// The organization it has open, when that is beyond doubt.
    pub organization: Option<Organization>,
    /// Every list (`account/organization`) the app opened since it started and has left, with
    /// when it left it last. The app may still hold chats of such a list.
    pub left: BTreeMap<String, At>,
    /// The log shows everything the app did since it started. When it does not (its start has
    /// been set aside and removed, or a line cannot be placed in time), any list may have been
    /// opened and left.
    pub complete: bool,
}

impl Look {
    /// Nothing is sure: no organization is known to be open, and any list may have been left.
    fn doubt(started: i64) -> Self {
        Self {
            started,
            organization: None,
            left: BTreeMap::new(),
            complete: false,
        }
    }
}

/// An account and one of its organizations, by their ids.
type Pair = (String, String);

/// When a line was written, in seconds since 1970. The log writes the time of the clock on the
/// wall without a zone, and in the hour a clock is set back that time occurs twice: then the
/// line was written at one of two moments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct At {
    /// The earlier of the two moments. What was written from here on may be from after it.
    pub early: i64,
    /// The later of the two. What started up to here may be from before it.
    pub late: i64,
}

impl At {
    /// A time that cannot be placed at all.
    const UNKNOWN: Self = Self {
        early: i64::MIN,
        late: i64::MAX,
    };
}

/// One line of the log that says what the app holds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    /// The app starts to load this account and organization. It first saves what it held.
    Loading(String, String),
    /// The app has read the chat list of this account and organization.
    Loaded(String, String),
    /// The app is about to let go of what it holds, or failed to load: nothing is sure.
    Unsettled,
    TasksReset,
    TasksLoaded(String, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Event {
    at: At,
    what: What,
}

/// What one log file says, kept between two looks: the watcher looks every second, and a
/// log file is up to ten megabytes of which only the end is new.
#[derive(Debug, Clone, Default)]
struct Scan {
    /// How far the file is read: the end of its last whole line.
    read: u64,
    /// The start of the file, to notice that another file took its name.
    head: Vec<u8>,
    /// The last bytes that were read, to notice that the file was written anew rather than
    /// added to.
    tail: Vec<u8>,
    /// The time of the first line.
    first: Option<At>,
    events: Vec<Event>,
}

static SCANS: LazyLock<Mutex<HashMap<PathBuf, Scan>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

const HEAD: usize = 64;
/// The app keeps a handful of older logs; more than this is not looked for.
const OLDER_LOGS: usize = 20;

static LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}) \[[a-z]+\] (\[LocalSessionManager\] (?:Initialization succeeded|Org changed|loadSessions failed|Account logged out)|Loaded \d+ persisted sessions from |\[CCDScheduledTasks\] (?:Reset|Initialized))([^\n]*)",
    )
    .expect("the log line pattern is valid")
});
static STAMP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}) \[").expect("the time pattern is valid")
});
static SESSIONS_OF: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"accountId=([^,\s]+), orgId=([^,\s]+)").expect("the pattern is valid")
});
static FOLDER_OF: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"claude-code-sessions[/\\]([^/\\]+)[/\\]([^/\\\s]+)")
        .expect("the pattern is valid")
});
static TASKS_OF: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"accountId: '([^']+)', orgId: '([^']+)'").expect("the pattern is valid")
});

/// The moments a clock time stands for. One that occurs twice keeps both; one the clock
/// skipped cannot be placed.
fn moment<Zone: chrono::TimeZone>(found: LocalResult<chrono::DateTime<Zone>>) -> At {
    match found {
        LocalResult::Single(at) => At {
            early: at.timestamp(),
            late: at.timestamp(),
        },
        LocalResult::Ambiguous(first, second) => At {
            early: first.timestamp().min(second.timestamp()),
            late: first.timestamp().max(second.timestamp()),
        },
        LocalResult::None => At::UNKNOWN,
    }
}

/// The log writes local time without a zone.
fn seconds(stamp: &[u8]) -> At {
    use chrono::TimeZone;
    std::str::from_utf8(stamp)
        .ok()
        .and_then(|text| chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").ok())
        .map_or(At::UNKNOWN, |naive| {
            moment(chrono::Local.from_local_datetime(&naive))
        })
}

fn pair(pattern: &regex::Regex, text: &str) -> Option<Pair> {
    let found = pattern.captures(text)?;
    Some((found[1].to_string(), found[2].to_string()))
}

/// The lines of `text` that say what the app holds, oldest first.
fn events(text: &[u8]) -> Vec<Event> {
    let mut found = Vec::new();
    for line in LINE.captures_iter(text) {
        let at = seconds(&line[1]);
        let kind = String::from_utf8_lossy(&line[2]);
        let rest = String::from_utf8_lossy(&line[3]);
        let what = if kind.ends_with("Initialization succeeded") {
            match pair(&SESSIONS_OF, &rest) {
                Some((account, organization)) => What::Loading(account, organization),
                None => What::Unsettled,
            }
        } else if kind.starts_with("Loaded ") {
            // The app has other lists too; only the chat list of the Code tab counts.
            match pair(&FOLDER_OF, &rest) {
                Some((account, organization)) => What::Loaded(account, organization),
                None => continue,
            }
        } else if kind.ends_with("Initialized") {
            match pair(&TASKS_OF, &rest) {
                Some((account, organization)) => What::TasksLoaded(account, organization),
                None => What::TasksReset,
            }
        } else if kind.ends_with("Reset") {
            What::TasksReset
        } else {
            What::Unsettled
        };
        found.push(Event { at, what });
    }
    found
}

/// What `path` says, reading only what was added since the last look.
fn scan(path: &Path) -> Option<Scan> {
    let mut file = fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut head = vec![0u8; HEAD.min(usize::try_from(len).ok()?)];
    file.read_exact(&mut head).ok()?;
    let mut scans = SCANS.lock().ok()?;
    let known = scans
        .get(path)
        .filter(|known| known.read <= len && head.starts_with(&known.head))
        .cloned();
    let mut scan = known.unwrap_or_default();
    // Where the last look ended, the file must still hold what it held then.
    file.seek(SeekFrom::Start(scan.read - scan.tail.len() as u64))
        .ok()?;
    let mut tail = vec![0u8; scan.tail.len()];
    file.read_exact(&mut tail).ok()?;
    if tail != scan.tail {
        scan = Scan::default();
        file.seek(SeekFrom::Start(0)).ok()?;
    }
    if scan.head.len() < head.len() {
        scan.head = head;
    }
    let mut added = Vec::new();
    file.read_to_end(&mut added).ok()?;
    // A line the app is still writing is read at the next look.
    let whole = added
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |at| at + 1);
    let added = &added[..whole];
    if scan.first.is_none() {
        scan.first = STAMP.captures(added).map(|found| seconds(&found[1]));
    }
    scan.events.extend(events(added));
    scan.read += whole as u64;
    scan.tail.extend_from_slice(added);
    let keep = scan.tail.len().min(HEAD);
    scan.tail.drain(..scan.tail.len() - keep);
    scans.insert(path.to_path_buf(), scan.clone());
    Some(scan)
}

/// The log files, newest first: `main.log`, then `main1.log` and up.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let newest = dir.join("main.log");
    if newest.is_file() {
        found.push(newest);
    }
    for number in 1..=OLDER_LOGS {
        let older = dir.join(format!("main{number}.log"));
        if !older.is_file() {
            break;
        }
        found.push(older);
    }
    found
}

/// What the app holds after a run of log lines.
#[derive(Debug, Default, PartialEq, Eq)]
struct Held {
    /// The account and organization whose chat list it has loaded.
    chats: Option<Pair>,
    /// The same for its task list.
    tasks: Option<Pair>,
    /// The lists it opened and left, with when it left each of them last.
    left: BTreeMap<Pair, At>,
}

/// What the app holds after `events`, oldest first.
fn held(events: &[Event]) -> Held {
    let mut found = Held::default();
    // The list the app is in: loaded, or being loaded.
    let mut current: Option<(Pair, At)> = None;
    let mut loading: Option<Pair> = None;
    // A time that occurs twice keeps both moments: each rule about a left list takes the one
    // that is safe for it.
    let leave = |current: &mut Option<(Pair, At)>, left: &mut BTreeMap<Pair, At>, at: At| {
        if let Some((list, _)) = current.take() {
            left.insert(list, at);
        }
    };
    for event in events {
        match &event.what {
            What::Loading(account, organization) => {
                let list = (account.clone(), organization.clone());
                if current.as_ref().is_none_or(|(now, _)| *now != list) {
                    leave(&mut current, &mut found.left, event.at);
                    current = Some((list.clone(), event.at));
                }
                // Back in a list it left: the chats it kept from it are ordinary chats again.
                found.left.remove(&list);
                loading = Some(list);
                found.chats = None;
            }
            What::Loaded(account, organization) => {
                let same = loading
                    .as_ref()
                    .is_some_and(|(a, o)| a == account && o == organization);
                if same {
                    found.chats = loading.clone();
                } else {
                    leave(&mut current, &mut found.left, event.at);
                    loading = None;
                    found.chats = None;
                }
            }
            What::Unsettled => {
                leave(&mut current, &mut found.left, event.at);
                loading = None;
                found.chats = None;
            }
            What::TasksReset => found.tasks = None,
            What::TasksLoaded(account, organization) => {
                found.tasks = Some((account.clone(), organization.clone()));
            }
        }
    }
    // A list whose load has not finished is not known to be open, so it counts as left.
    if found.chats.is_none()
        && let Some((list, at)) = current
    {
        found.left.insert(list, at);
    }
    found
}

/// What the app's settings say about the app that runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Settings {
    /// The account the app was last signed in with.
    pub signed_in: Option<String>,
    /// The process that noted its start, and when it started, in seconds since 1970.
    instance: Option<(u32, i64)>,
}

impl Settings {
    /// The process the settings name as the running app.
    pub fn pid(&self) -> Option<u32> {
        self.instance.map(|(pid, _)| pid)
    }

    /// When the running app started. None when the note about the start is not of a process
    /// in `app_pids`: then the app that runs is not the one the note is about, and the lines
    /// after it may be of an earlier run.
    fn started(&self, app_pids: &[u32]) -> Option<i64> {
        self.instance
            .filter(|(pid, _)| app_pids.contains(pid))
            .map(|(_, started)| started)
    }
}

/// The settings file as it was read last, with its size and time: the app saves it for many
/// reasons, and a file that did not change says the same.
type ReadSettings = (PathBuf, u64, Option<SystemTime>, Settings);
static SETTINGS: LazyLock<Mutex<Option<ReadSettings>>> = LazyLock::new(|| Mutex::new(None));

/// The file in which the app notes its start. Newer apps keep the note here, as one line of
/// JSON, and look for it in `config.json` only while this file is not there. An empty file,
/// or one the app cannot read, means no note at all, also for the app itself.
const RUNNING_MARK: &str = "mark-updaterRunningInstance";

/// What the app's settings say: the account from `config.json`, and the note about the start
/// of the app that runs from [`RUNNING_MARK`], or from `config.json` when that file is not
/// there. Nothing when `config.json` cannot be read: the app may be writing it.
pub(super) fn settings(layout: &Layout) -> Settings {
    let Some(dir) = layout.desktop_dir.as_ref() else {
        return Settings::default();
    };
    let Some(mut settings) = config(&dir.join("config.json")) else {
        return Settings::default();
    };
    if let Some(instance) = mark(&dir.join(RUNNING_MARK)) {
        settings.instance = instance;
    }
    settings
}

/// The note in the mark file `file`. None when the file is not there: then `config.json`
/// holds the note, if any. Some(None) when the file says nothing usable.
fn mark(file: &Path) -> Option<Option<(u32, i64)>> {
    let raw = match fs::read(file) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(None),
    };
    let line = raw.split(|byte| *byte == b'\n').next().unwrap_or_default();
    Some(
        serde_json::from_slice::<Value>(line)
            .ok()
            .and_then(|json| instance(&json)),
    )
}

/// A note about the start of the app: its process and when it started, in seconds.
fn instance(note: &Value) -> Option<(u32, i64)> {
    let pid = u32::try_from(note.get("pid")?.as_u64()?).ok()?;
    Some((pid, note.get("launchedEpochMs")?.as_i64()? / 1000))
}

/// What `config.json` says. None when it cannot be read.
fn config(file: &Path) -> Option<Settings> {
    let file = file.to_path_buf();
    let meta = fs::metadata(&file).ok()?;
    let stamp = (meta.len(), meta.modified().ok());
    if let Ok(known) = SETTINGS.lock()
        && let Some((path, len, modified, settings)) = known.as_ref()
        && *path == file
        && (*len, *modified) == stamp
    {
        return Some(settings.clone());
    }
    let json = fs::read_to_string(&file)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())?;
    let instance = json.get("updaterRunningInstance").and_then(instance);
    let settings = Settings {
        signed_in: json
            .get("lastKnownAccountUuid")
            .and_then(Value::as_str)
            .map(str::to_string),
        instance,
    };
    if let Ok(mut known) = SETTINGS.lock() {
        *known = Some((file, stamp.0, stamp.1, settings.clone()));
    }
    Some(settings)
}

/// The lines of `events` written since the app started at `since`. None when one of them was
/// written either before or after the start and there is no telling which: leaving it out
/// could hide a switch, and keeping it could bring back a line of an earlier run.
fn written_since(events: Vec<Event>, since: i64) -> Option<Vec<Event>> {
    let mut fresh = Vec::new();
    for event in events {
        if event.at.late < since {
            continue;
        }
        if event.at.early < since {
            return None;
        }
        fresh.push(event);
    }
    Some(fresh)
}

/// What the log says since the app started, of the app that runs as one of `app_pids`. None
/// when there is nothing to go by: no note of the start of that app, or no log. Where the log
/// leaves a doubt (a file that cannot be read, a line that cannot be placed in time, a load
/// that has not finished, a switch that is under way, another account than the settings
/// name), no organization counts as open.
pub(super) fn look(layout: &Layout, settings: &Settings, app_pids: &[u32]) -> Option<Look> {
    let since = settings.started(app_pids)?;
    let files = files(layout.desktop_logs_dir.as_ref()?);
    if files.is_empty() {
        return None;
    }
    // Each file is only read when the ones after it did not reach back to the start.
    let scans = files.iter().map(|file| scan(file));
    Some(judge(scans, since, settings.signed_in.as_deref()))
}

/// What the log files say since the app started at `since`. `scans` holds what each file
/// says, the newest file first; None for a file that cannot be read.
fn judge(scans: impl Iterator<Item = Option<Scan>>, since: i64, signed_in: Option<&str>) -> Look {
    // Newest file first, back to the one that begins before the app started.
    let mut parts: Vec<Vec<Event>> = Vec::new();
    let mut complete = false;
    for scan in scans {
        // A log that is there and cannot be read may hold the line that matters.
        let Some(scan) = scan else {
            return Look::doubt(since);
        };
        let Some(fresh) = written_since(scan.events, since) else {
            return Look::doubt(since);
        };
        parts.push(fresh);
        // Older files are older still.
        if scan.first.is_some_and(|first| first.late < since) {
            complete = true;
            break;
        }
    }
    let events: Vec<Event> = parts.into_iter().rev().flatten().collect();
    let mut held = held(&events);
    let organization = match held.chats.take() {
        Some((account, id)) if signed_in == Some(account.as_str()) => Some(Organization {
            tasks: held
                .tasks
                .as_ref()
                .is_some_and(|(a, o)| *a == account && *o == id),
            id,
        }),
        // The log has the app in a list of another account than its settings name. Which of
        // the two is behind is not known, so that list is not open and not free either.
        Some(list) => {
            held.left.insert(
                list,
                At {
                    early: since,
                    late: since,
                },
            );
            None
        }
        None => None,
    };
    Look {
        started: since,
        organization,
        left: held
            .left
            .into_iter()
            .map(|((account, organization), at)| (format!("{account}/{organization}"), at))
            .collect(),
        complete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(lines: &[&str]) -> Vec<u8> {
        lines
            .iter()
            .map(|line| format!("2026-12-02 10:00:00 [info] {line}\n"))
            .collect::<String>()
            .into_bytes()
    }

    fn pair(account: &str, organization: &str) -> Option<Pair> {
        Some((account.to_string(), organization.to_string()))
    }

    /// The lists the app holds now: its chat list and its task list.
    fn now(events: &[Event]) -> (Option<Pair>, Option<Pair>) {
        let held = held(events);
        (held.chats, held.tasks)
    }

    fn at(seconds: i64) -> At {
        At {
            early: seconds,
            late: seconds,
        }
    }

    fn loading(organization: &str, seconds: i64) -> Event {
        Event {
            at: at(seconds),
            what: What::Loading("acct".to_string(), organization.to_string()),
        }
    }

    fn loaded(organization: &str, seconds: i64) -> Event {
        Event {
            at: at(seconds),
            what: What::Loaded("acct".to_string(), organization.to_string()),
        }
    }

    #[test]
    fn a_clock_time_that_occurs_twice_keeps_both_moments() {
        use chrono::TimeZone;
        // 02:20 on the night the clock goes back from 03:00 to 02:00: once in summer time
        // (two hours ahead), once in winter time (one hour ahead), an hour apart.
        let wall = chrono::NaiveDate::from_ymd_opt(2026, 10, 25)
            .unwrap()
            .and_hms_opt(2, 20, 0)
            .unwrap();
        let summer = chrono::FixedOffset::east_opt(2 * 3600).unwrap();
        let winter = chrono::FixedOffset::east_opt(3600).unwrap();
        let first = summer.from_local_datetime(&wall).unwrap().fixed_offset();
        let second = winter.from_local_datetime(&wall).unwrap().fixed_offset();
        let twice = moment(LocalResult::Ambiguous(first, second));
        assert_eq!(twice.late - twice.early, 3600);
        assert_eq!(twice.early, first.timestamp());
        // Whatever order the two come in.
        assert_eq!(moment(LocalResult::Ambiguous(second, first)), twice);
        assert_eq!(moment(LocalResult::Single(first)), at(first.timestamp()));
        // A time the clock skipped cannot be placed.
        assert_eq!(
            moment(LocalResult::<chrono::DateTime<chrono::FixedOffset>>::None),
            At::UNKNOWN
        );

        // The app started at 02:50 summer time and switched at 02:20 winter time, half an hour
        // later. That line may as well be from 02:20 summer time, before the start. Dropping
        // it would leave the organization of before the switch as the open one, so nothing
        // is believed.
        let started = twice.early + 30 * 60;
        let switch = Event {
            at: twice,
            what: What::Unsettled,
        };
        assert_eq!(
            written_since(vec![loading("org-a", started + 1), switch.clone()], started),
            None
        );
        // Once both moments are on one side of the start, the line is kept or dropped.
        assert_eq!(
            written_since(vec![switch.clone()], twice.early - 10),
            Some(vec![switch.clone()])
        );
        assert_eq!(written_since(vec![switch], twice.late + 10), Some(vec![]));
    }

    /// One log file that begins at `first` and holds `events`.
    fn file(first: i64, events: Vec<Event>) -> Option<Scan> {
        Some(Scan {
            first: Some(at(first)),
            events,
            ..Scan::default()
        })
    }

    #[test]
    fn a_log_that_leaves_a_doubt_names_no_organization_and_any_list_may_have_been_left() {
        let started = 1000;
        let load = || vec![loading("org-a", 1010), loaded("org-a", 1011)];
        // The whole story: a file from before the start, then the load.
        let whole = judge(
            [file(1005, load()), file(900, vec![])].into_iter(),
            started,
            Some("acct"),
        );
        assert_eq!(whole.organization.map(|open| open.id), Some("org-a".into()));
        assert!(whole.complete && whole.left.is_empty());

        // The part of the log with the app's start has been set aside and removed: the load
        // is believed, but what the app opened before it is not known.
        let cut = judge([file(1005, load())].into_iter(), started, Some("acct"));
        assert_eq!(cut.organization.map(|open| open.id), Some("org-a".into()));
        assert!(!cut.complete);

        // The app started in the hour the clock was set back, and a line may be from before
        // or after that start.
        let twice = Event {
            at: At {
                early: started - 1800,
                late: started + 1800,
            },
            what: What::Unsettled,
        };
        let mut events = load();
        events.push(twice);
        let repeated = judge(
            [file(1005, events), file(900, vec![])].into_iter(),
            started,
            Some("acct"),
        );
        assert_eq!(repeated, Look::doubt(started));

        // An older file that cannot be read may hold a switch.
        let unreadable = judge(
            [file(1005, load()), None].into_iter(),
            started,
            Some("acct"),
        );
        assert_eq!(unreadable, Look::doubt(started));
        assert!(!Look::doubt(started).complete);
        assert_eq!(Look::doubt(started).organization, None);
    }

    #[test]
    fn a_list_the_app_left_is_known_with_the_moment_it_left() {
        let list = |organization: &str| ("acct".to_string(), organization.to_string());
        let mut events = vec![loading("org-a", 10), loaded("org-a", 11)];
        assert!(held(&events).left.is_empty());
        // A reload of the same list leaves nothing.
        events.extend([loading("org-a", 20), loaded("org-a", 21)]);
        assert!(held(&events).left.is_empty());

        events.extend([
            Event {
                at: at(30),
                what: What::Unsettled,
            },
            loading("org-b", 31),
        ]);
        // Left when it said it would switch; the list it loads is not open yet either.
        assert_eq!(
            held(&events).left,
            BTreeMap::from([(list("org-a"), at(30)), (list("org-b"), at(31))])
        );
        events.push(loaded("org-b", 32));
        assert_eq!(
            held(&events).left,
            BTreeMap::from([(list("org-a"), at(30))])
        );

        // Back in the first list: that one is open again, the other is left.
        events.extend([loading("org-a", 40), loaded("org-a", 41)]);
        assert_eq!(
            held(&events).left,
            BTreeMap::from([(list("org-b"), at(40))])
        );
        assert_eq!(held(&events).chats, Some(list("org-a")));

        // It leaves in the hour that occurs twice: both moments are kept.
        let twice = At {
            early: 50,
            late: 3650,
        };
        events.push(Event {
            at: twice,
            what: What::Unsettled,
        });
        assert_eq!(held(&events).left[&list("org-a")], twice);
    }

    #[test]
    fn a_finished_load_names_the_organization() {
        // The lines as the app writes them, dash and all.
        let text = log(&[
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-a, existingSessions=0",
            "Loaded 0 persisted sessions from /Users/x/Library/Application Support/Claude/local-agent-mode-sessions/acct/org-a",
            "[ScheduledTasks] Initialized { accountId: 'acct', orgId: 'org-a' }",
            "[CCDScheduledTasks] Initialized { accountId: 'acct', orgId: 'org-a' }",
            "Loaded 94 persisted sessions from /Users/x/Library/Application Support/Claude/claude-code-sessions/acct/org-a (91 archived deferred, 91 of them unopened; hint used)",
        ]);
        assert_eq!(
            now(&events(&text)),
            (pair("acct", "org-a"), pair("acct", "org-a"))
        );
    }

    #[test]
    fn a_windows_path_names_the_organization_too() {
        let text = log(&[
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-a, existingSessions=0",
            r"Loaded 3 persisted sessions from C:\Users\x\AppData\Roaming\Claude\claude-code-sessions\acct\org-a",
        ]);
        assert_eq!(now(&events(&text)).0, pair("acct", "org-a"));
    }

    #[test]
    fn a_load_that_has_not_finished_names_nothing() {
        let loading = "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-b, existingSessions=4";
        let loaded = "Loaded 4 persisted sessions from /x/claude-code-sessions/acct/org-a";
        // The app said it loads org-b; the list of org-a it read before that says nothing now.
        assert_eq!(now(&events(&log(&[loaded, loading]))).0, None);
        // A list of another organization than the one it said it loads fits nothing.
        assert_eq!(now(&events(&log(&[loading, loaded]))).0, None);
    }

    #[test]
    fn a_switch_under_way_names_nothing_until_the_new_list_is_read() {
        let mut lines = vec![
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-a, existingSessions=0",
            "Loaded 4 persisted sessions from /x/claude-code-sessions/acct/org-a",
            "[CCDScheduledTasks] Initialized { accountId: 'acct', orgId: 'org-a' }",
            "[LocalSessionManager] Org changed from org-a to org-b, reinitializing sessions",
            "[CCDScheduledTasks] Reset",
        ];
        assert_eq!(now(&events(&log(&lines))), (None, None));
        lines.extend([
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-b, existingSessions=4",
            "[CCDScheduledTasks] Initialized { accountId: 'acct', orgId: 'org-b' }",
            "Loaded 2 persisted sessions from /x/claude-code-sessions/acct/org-b",
        ]);
        assert_eq!(
            now(&events(&log(&lines))),
            (pair("acct", "org-b"), pair("acct", "org-b"))
        );
    }

    #[test]
    fn signing_out_and_a_failed_load_name_nothing() {
        let loaded = [
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-a, existingSessions=0",
            "Loaded 4 persisted sessions from /x/claude-code-sessions/acct/org-a",
        ];
        for line in [
            "[LocalSessionManager] Account logged out, marking for re-init on next login",
            "[LocalSessionManager] loadSessions failed during session reload",
        ] {
            let text = log(&[loaded[0], loaded[1], line]);
            assert_eq!(now(&events(&text)).0, None, "{line}");
        }
    }

    #[test]
    fn a_growing_file_is_read_on_from_where_the_last_look_ended() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.log");
        let first = log(&[
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-a, existingSessions=0",
        ]);
        fs::write(&path, &first).unwrap();
        assert_eq!(scan(&path).unwrap().events.len(), 1);
        // Half a line more: it counts once it is whole.
        let mut grown = first.clone();
        grown
            .extend(b"2026-12-02 10:00:01 [info] Loaded 4 persisted sessions from /x/claude-code-");
        fs::write(&path, &grown).unwrap();
        assert_eq!(scan(&path).unwrap().events.len(), 1);
        grown.extend(b"sessions/acct/org-a\n");
        fs::write(&path, &grown).unwrap();
        let whole = scan(&path).unwrap();
        assert_eq!(now(&whole.events).0, pair("acct", "org-a"));
        // The same start and a longer file, but not the old one with lines added: read anew.
        let mut rewritten = log(&[
            "[LocalSessionManager] Initialization succeeded \u{2014} accountId=acct, orgId=org-a, existingSessions=0",
            "[LocalSessionManager] Org changed from org-a to org-b, reinitializing sessions",
        ]);
        rewritten.extend(
            b"2026-12-02 10:00:02 [info] something else that makes the file longer than it was\n",
        );
        fs::write(&path, &rewritten).unwrap();
        let anew = scan(&path).unwrap();
        assert_eq!(anew.events.len(), 2);
        assert_eq!(now(&anew.events).0, None);
        // Another file under the same name is read from its start.
        fs::write(&path, log(&["[CCDScheduledTasks] Reset"])).unwrap();
        let replaced = scan(&path).unwrap();
        assert_eq!(replaced.events.len(), 1);
        assert_eq!(replaced.events[0].what, What::TasksReset);
    }
}
