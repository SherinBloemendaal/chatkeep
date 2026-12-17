//! Two-way sync of the Claude desktop app's chat lists between accounts.
//!
//! A sync profile names the accounts that share their chats. Inside a profile, every chat one
//! account lists is listed by all of them, and the entry that was changed last (by its file's
//! modification time) decides the title and the rest of what the list shows. Only list
//! entries are copied; the chats themselves live in `~/.claude/projects` and belong to no
//! account.
//!
//! A chat that an account listed at the last sync and no longer lists was deleted there. It
//! is never added back, and it is only removed from the other accounts after the user says so.
//!
//! Scheduled tasks and saved environments of the desktop app sync the same way, each in its
//! own module.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

use super::accounts::{self, ACCOUNT_BOUND, Listing};
use super::identity;
use super::ops::in_journal;
use super::{Runtime, live, store};
use crate::engine::Report;
use crate::engine::fsops::{exists, write_atomic};
use crate::ui;

mod environments;
mod held;
mod open;
mod tasks;

pub use environments::{Conflict, Environments, FolderSetting, Summary, Version};

/// Words `chatkeep claude sync` takes as actions, so no profile may carry them.
const RESERVED: [&str; 13] = [
    "profiles",
    "ls",
    "list",
    "set",
    "add",
    "rm",
    "watch",
    "auto",
    "log",
    "pending",
    "items",
    "decide",
    "restore-environments",
];

pub fn config_path(home: &Path) -> PathBuf {
    home.join("sync.json")
}

/// One line per change a sync made, newest last.
pub fn log_path(home: &Path) -> PathBuf {
    home.join("sync-log.jsonl")
}

/// The log grows to this size, then keeps its newest part.
const LOG_LIMIT: u64 = 512 * 1024;
const LOG_KEEP: usize = 256 * 1024;

/// What a sync did to one account's list, or a note from the watcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// When, as an RFC 3339 time.
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub profile: String,
    /// `add`, `update`, `remove`, `keep`, `note`, or for a connector or plugin `make_local`
    /// or `remove_local`.
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat: String,
    /// The chat's title, or the text of a note.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub account: String,
    /// `task` for a scheduled task, `environment` for an environment or a note about
    /// environments, `connector` or `plugin` for one made local or removed; empty for a chat.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// `manual` for a sync someone ran, `watch` for the watcher.
    pub source: String,
    /// For an update: what differed, e.g. `title`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// How often this happened in a row; `at` is the last time.
    #[serde(default = "once", skip_serializing_if = "is_once")]
    pub times: usize,
}

fn once() -> usize {
    1
}

fn is_once(times: &usize) -> bool {
    *times == 1
}

impl LogEntry {
    /// Whether `next` is this same change again: an open chat is saved by the app every few
    /// seconds, and each save is one more update of the same entry.
    fn repeats(&self, next: &LogEntry) -> bool {
        self.action == next.action
            && self.chat == next.chat
            && self.account == next.account
            && self.profile == next.profile
            && self.source == next.source
            && (self.action == "update" || (self.action == "note" && self.title == next.title))
    }

    /// Fold `next` into this entry: the newest time and title, every field that changed.
    fn absorb(&mut self, next: LogEntry) {
        let mut changed = std::mem::take(&mut self.changed);
        for key in &next.changed {
            if !changed.contains(key) {
                changed.push(key.clone());
            }
        }
        let times = self.times + next.times;
        *self = next;
        self.changed = changed;
        self.times = times;
    }
}

/// Add `entries` to the log. A change that repeats the newest line is folded into that line,
/// so hours of the same update do not push everything else out of the log.
fn append_log(home: &Path, entries: &[LogEntry]) -> Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(home)?;
    let path = log_path(home);
    let existing = if path.is_file() {
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?
    } else {
        String::new()
    };
    let body = existing.trim_end_matches('\n');
    let (mut out, last_line) = match body.rsplit_once('\n') {
        Some((head, tail)) => (format!("{head}\n"), tail),
        None => (String::new(), body),
    };
    let mut tail: Vec<LogEntry> = Vec::new();
    match serde_json::from_str::<LogEntry>(last_line) {
        Ok(entry) => tail.push(entry),
        Err(_) if !last_line.is_empty() => {
            out.push_str(last_line);
            out.push('\n');
        }
        Err(_) => {}
    }
    for entry in entries {
        match tail.last_mut() {
            Some(last) if last.repeats(entry) => last.absorb(entry.clone()),
            _ => tail.push(entry.clone()),
        }
    }
    for entry in &tail {
        out.push_str(&serde_json::to_string(entry)?);
        out.push('\n');
    }
    write_atomic(&path, out.as_bytes())?;
    crate::engine::index::trim_log(&path, LOG_LIMIT, LOG_KEEP)?;
    // The plain-text log of the first release is superseded by this one.
    let _ = fs::remove_file(home.join("sync.log"));
    Ok(())
}

/// A note from the watcher: that it started, or what it is waiting for.
pub fn log_note(home: &Path, text: &str) -> Result<()> {
    append_log(
        home,
        &[LogEntry {
            at: chrono::Utc::now().to_rfc3339(),
            profile: String::new(),
            action: "note".to_string(),
            chat: String::new(),
            title: text.to_string(),
            account: String::new(),
            kind: String::new(),
            source: "watch".to_string(),
            changed: Vec::new(),
            times: 1,
        }],
    )
}

/// What `claude connectors` or `claude plugins` changed in Claude Code for every account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalChange {
    /// `make-local` added it.
    MadeLocal,
    /// `remove-local` took it out.
    RemovedLocal,
}

impl LocalChange {
    pub fn word(self) -> &'static str {
        match self {
            Self::MadeLocal => "make_local",
            Self::RemovedLocal => "remove_local",
        }
    }
}

/// Log that a connector or plugin was made local or removed, so the sync log shows it next
/// to the syncs. `kind` is `connector` or `plugin`; `name` is its name in Claude Code and
/// nothing else, never an address or anything that may hold a secret. A log that cannot be
/// written is a warning: the change is made.
pub fn log_local(home: &Path, change: LocalChange, kind: &str, name: &str) {
    let entry = LogEntry {
        at: chrono::Utc::now().to_rfc3339(),
        profile: String::new(),
        action: change.word().to_string(),
        chat: String::new(),
        title: name.to_string(),
        account: String::new(),
        kind: kind.to_string(),
        source: "manual".to_string(),
        changed: Vec::new(),
        times: 1,
    };
    if let Err(err) = append_log(home, &[entry]) {
        ui::warn(&format!("the sync log was not written: {err:#}"));
    }
}

/// Every entry of the log, oldest first. A line cut in half by trimming is skipped.
pub fn read_log(home: &Path) -> Result<Vec<LogEntry>> {
    let path = log_path(home);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    Ok(raw
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect())
}

/// One group of accounts that share their chats.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// `account/organization`, the folders whose lists are kept the same.
    pub accounts: Vec<String>,
    /// Per account, the chats it listed after the last sync. A chat that is in here and no
    /// longer listed was deleted in that account. A scheduled task is in here as `task:ID`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub known: BTreeMap<String, BTreeSet<String>>,
    /// Chats the user chose to keep though an account deleted them, each with the accounts
    /// that had deleted it then. Such a chat is not asked about again and never added back to
    /// those accounts. When another account deletes it later, it waits for a decision again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kept: BTreeMap<String, BTreeSet<String>>,
    /// Per scheduled task (`task:ID`), what every account agreed on at the last sync. The copy
    /// that differs from it is the one that changed since.
    #[serde(skip)]
    pub task_base: BTreeMap<String, Value>,
    /// Per scheduled task, the accounts that listed it as `task_base` has it when that was
    /// recorded. Another account's copy is older than that agreement, not a change.
    #[serde(skip)]
    pub task_agreed: BTreeMap<String, BTreeSet<String>>,
    /// The accounts whose task list the desktop app could not read at the last sync.
    #[serde(skip)]
    pub task_unreadable: BTreeSet<String>,
    /// Why what chatkeep records about scheduled tasks cannot be read. Tasks are then left
    /// alone, and that file stays as it is.
    #[serde(skip)]
    pub task_records_error: Option<String>,
    /// What the profile records about environments, per account id rather than per member,
    /// as members of one account share its environments.
    #[serde(skip)]
    pub environments: Environments,
    /// Why what chatkeep records about environments cannot be read. Environments are then
    /// left alone, and that file stays as it is.
    #[serde(skip)]
    pub environment_records_error: Option<String>,
}

/// What a profile records about scheduled tasks. It lives in its own file, so a chatkeep from
/// before tasks were synced (a watcher that still runs, say) rewrites `sync.json` without
/// losing it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct TaskRecord {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    known: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    kept: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    base: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    agreed: BTreeMap<String, BTreeSet<String>>,
    /// Accounts whose task list the desktop app could not read at the last sync.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    unreadable: BTreeSet<String>,
}

pub fn tasks_path(home: &Path) -> PathBuf {
    home.join("sync-tasks.json")
}

/// Where the environment records live, apart from the profiles for the same reason as the
/// task records.
pub fn environments_path(home: &Path) -> PathBuf {
    home.join("sync-environments.json")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    /// Why what chatkeep records about scheduled tasks cannot be read. Chats sync all the same;
    /// tasks are left alone, and that file is not written over.
    #[serde(skip)]
    pub task_records_error: Option<String>,
    /// The same for what chatkeep records about environments.
    #[serde(skip)]
    pub environment_records_error: Option<String>,
}

/// What chatkeep records about scheduled tasks or about environments, or why that cannot be
/// read.
fn records<T: serde::de::DeserializeOwned>(
    path: &Path,
) -> std::result::Result<BTreeMap<String, T>, String> {
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let shown = ui::home_relative(&path.display().to_string());
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("{shown} cannot be read ({err}); chatkeep leaves it as it is"))?;
    serde_json::from_str(&raw)
        .map_err(|err| format!("{shown} is not valid JSON ({err}); chatkeep leaves it as it is"))
}

pub fn load(home: &Path) -> Result<Config> {
    let path = config_path(home);
    if !path.is_file() {
        return Ok(Config::default());
    }
    let raw =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let mut config: Config = serde_json::from_str(&raw)
        .with_context(|| format!("{} is not valid JSON", path.display()))?;
    match records::<TaskRecord>(&tasks_path(home)) {
        Err(why) => {
            for profile in config.profiles.values_mut() {
                profile.task_records_error = Some(why.clone());
            }
            config.task_records_error = Some(why);
        }
        Ok(records) => merge_task_records(&mut config, records),
    }
    match records::<Environments>(&environments_path(home)) {
        Err(why) => {
            for profile in config.profiles.values_mut() {
                profile.environment_records_error = Some(why.clone());
            }
            config.environment_records_error = Some(why);
        }
        Ok(records) => {
            for (name, record) in records {
                // A profile that is gone, or an account that left it, takes its records along.
                if let Some(profile) = config.profiles.get_mut(&name) {
                    profile.environments = record.within(&profile.accounts);
                }
            }
        }
    }
    Ok(config)
}

fn merge_task_records(config: &mut Config, records: BTreeMap<String, TaskRecord>) {
    for (name, record) in records {
        // A profile that is gone, or an account that left it, takes its records along.
        let Some(profile) = config.profiles.get_mut(&name) else {
            continue;
        };
        for (account, keys) in record.known {
            if profile.accounts.contains(&account) {
                profile.known.entry(account).or_default().extend(keys);
            }
        }
        profile.kept.extend(record.kept);
        profile.task_base = record.base;
        profile.task_agreed = record.agreed;
        profile.task_unreadable = record
            .unreadable
            .into_iter()
            .filter(|account| profile.accounts.contains(account))
            .collect();
    }
}

pub fn save(home: &Path, config: &Config) -> Result<()> {
    if let Some(warning) = save_all(home, config)? {
        ui::warn(&warning);
    }
    Ok(())
}

/// [`save`], handing back why the environment records could not be written instead of
/// printing it. That is a warning and no failure: by then the chats and the environments
/// themselves are written, and a run must not end in an error over chatkeep's own notes.
fn save_all(home: &Path, config: &Config) -> Result<Option<String>> {
    fs::create_dir_all(home).with_context(|| format!("failed to create {}", home.display()))?;
    // Task records go to their own file; `sync.json` holds what it always held.
    let mut chats = config.clone();
    let mut records: BTreeMap<String, TaskRecord> = BTreeMap::new();
    let mut saved: BTreeMap<String, Environments> = BTreeMap::new();
    for (name, profile) in &mut chats.profiles {
        let environments = std::mem::take(&mut profile.environments);
        if !environments.is_empty() {
            saved.insert(name.clone(), environments);
        }
        let mut record = TaskRecord {
            base: std::mem::take(&mut profile.task_base),
            agreed: std::mem::take(&mut profile.task_agreed),
            unreadable: std::mem::take(&mut profile.task_unreadable),
            ..TaskRecord::default()
        };
        for (account, keys) in &mut profile.known {
            let (scheduled, rest): (BTreeSet<String>, BTreeSet<String>) = std::mem::take(keys)
                .into_iter()
                .partition(|key| tasks::is_task(key));
            *keys = rest;
            if !scheduled.is_empty() {
                record.known.insert(account.clone(), scheduled);
            }
        }
        let (scheduled, rest): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut profile.kept)
            .into_iter()
            .partition(|(key, _)| tasks::is_task(key));
        profile.kept = rest;
        record.kept = scheduled;
        if !(record.known.is_empty()
            && record.kept.is_empty()
            && record.base.is_empty()
            && record.agreed.is_empty()
            && record.unreadable.is_empty())
        {
            records.insert(name.clone(), record);
        }
    }
    // The chat records first: task records that cannot be written must not hold them back.
    write_atomic(
        &config_path(home),
        serde_json::to_string_pretty(&chats)?.as_bytes(),
    )?;
    // A records file that could not be read is not written over: what it holds is not known.
    let path = tasks_path(home);
    let tasks = if config.task_records_error.is_none() && (!records.is_empty() || path.is_file()) {
        write_atomic(&path, serde_json::to_string_pretty(&records)?.as_bytes())
    } else {
        Ok(())
    };
    // The environment records are a third file, for the same reasons: they are written even
    // when the task records could not be, and never over a file that could not be read.
    let path = environments_path(home);
    let mut warning = None;
    if config.environment_records_error.is_none()
        && (!saved.is_empty() || path.is_file())
        && let Err(err) = write_atomic(&path, serde_json::to_string_pretty(&saved)?.as_bytes())
    {
        warning = Some(format!(
            "what chatkeep records about environments could not be saved in {} ({err:#}); until it can, a sync may ask again about environments that were decided",
            ui::home_relative(&path.display().to_string())
        ));
    }
    tasks?;
    Ok(warning)
}

fn valid_name(name: &str) -> Result<()> {
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    if !plain {
        bail!("a profile name uses letters, digits, - and _ only: {name:?}");
    }
    if RESERVED.contains(&name) {
        bail!("{name} is an action of chatkeep claude sync and cannot name a profile");
    }
    Ok(())
}

/// The `account/organization` labels `specs` name, in order and without repeats. Each spec is
/// `ACCOUNT` or `ACCOUNT/ORGANIZATION`: an id or the start of one, or a name or e-mail address
/// chatkeep knows for the account.
pub fn labels_for(rt: &Runtime, specs: &[String]) -> Result<Vec<String>> {
    let listings = accounts::listings(&rt.layout)?;
    let book = identity::book(rt)?;
    let mut labels: Vec<String> = Vec::new();
    for spec in specs {
        let label = accounts::single(&listings, &book, spec)?.label();
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    Ok(labels)
}

/// Create or replace the profile `name` with the accounts `specs` name.
pub fn set_profile(rt: &Runtime, name: &str, specs: &[String]) -> Result<Profile> {
    valid_name(name)?;
    let labels = labels_for(rt, specs)?;
    store_profile(rt, name, labels)
}

/// Add the accounts `specs` name to the existing profile `name`.
pub fn add_to_profile(rt: &Runtime, name: &str, specs: &[String]) -> Result<Profile> {
    let current = existing(rt, name)?;
    let mut labels = current.accounts.clone();
    let mut added = 0usize;
    for label in labels_for(rt, specs)? {
        if !labels.contains(&label) {
            labels.push(label);
            added += 1;
        }
    }
    if added == 0 {
        bail!("profile {name} already has every account named");
    }
    store_profile(rt, name, labels)
}

/// Take the accounts `specs` name out of the profile `name`. An account may be named that no
/// longer exists on this machine, by its label as `sync profiles` shows it.
pub fn remove_from_profile(rt: &Runtime, name: &str, specs: &[String]) -> Result<Profile> {
    let current = existing(rt, name)?;
    let listings = accounts::listings(&rt.layout)?;
    let book = identity::book(rt)?;
    let mut gone: Vec<String> = Vec::new();
    for spec in specs {
        let in_profile: Vec<&String> = current
            .accounts
            .iter()
            .filter(|label| label.starts_with(&book.expand(spec)))
            .collect();
        let label = match in_profile.as_slice() {
            [only] => (*only).clone(),
            [] => {
                let label = accounts::single(&listings, &book, spec)?.label();
                if !current.accounts.contains(&label) {
                    bail!("profile {name} has no account {spec}");
                }
                label
            }
            _ => bail!(
                "{spec} matches several accounts of profile {name}: {}",
                in_profile
                    .iter()
                    .map(|label| label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        };
        if !gone.contains(&label) {
            gone.push(label);
        }
    }
    let labels: Vec<String> = current
        .accounts
        .iter()
        .filter(|label| !gone.contains(label))
        .cloned()
        .collect();
    if labels.len() < 2 {
        return Err(ui::hinted(
            format!("profile {name} would keep fewer than two accounts"),
            format!("Remove the whole profile instead: chatkeep claude sync rm {name}"),
        ));
    }
    store_profile(rt, name, labels)
}

fn existing(rt: &Runtime, name: &str) -> Result<Profile> {
    load(&rt.layout.chatkeep_home)?
        .profiles
        .get(name)
        .cloned()
        .ok_or_else(|| {
            ui::hinted(
                format!("no sync profile named {name}"),
                format!("Create it with: chatkeep claude sync set {name}"),
            )
        })
}

/// Save `labels` as the accounts of profile `name`. What the profile remembers about an
/// account that stays is kept; an account that joins starts without a history.
fn store_profile(rt: &Runtime, name: &str, labels: Vec<String>) -> Result<Profile> {
    if labels.len() < 2 {
        bail!("a sync profile needs at least two different accounts");
    }
    let home = &rt.layout.chatkeep_home;
    let mut config = load(home)?;
    for (other, profile) in &config.profiles {
        if other == name {
            continue;
        }
        if let Some(shared) = labels.iter().find(|label| profile.accounts.contains(label)) {
            bail!("account {shared} already syncs in profile {other}");
        }
    }
    let known = config
        .profiles
        .get(name)
        .map(|old| {
            old.known
                .iter()
                .filter(|(label, _)| labels.contains(label))
                .map(|(label, keys)| (label.clone(), keys.clone()))
                .collect()
        })
        .unwrap_or_default();
    let kept = config
        .profiles
        .get(name)
        .map(|old| old.kept.clone())
        .unwrap_or_default();
    let old = config.profiles.get(name);
    let task_unreadable = old
        .map(|old| {
            old.task_unreadable
                .iter()
                .filter(|label| labels.contains(label))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let environments = old
        .map(|old| old.environments.clone().within(&labels))
        .unwrap_or_default();
    let profile = Profile {
        accounts: labels,
        known,
        kept,
        task_base: old.map(|old| old.task_base.clone()).unwrap_or_default(),
        task_agreed: old.map(|old| old.task_agreed.clone()).unwrap_or_default(),
        task_unreadable,
        task_records_error: config.task_records_error.clone(),
        environments,
        environment_records_error: config.environment_records_error.clone(),
    };
    if !rt.dry_run {
        config.profiles.insert(name.to_string(), profile.clone());
        save(home, &config)?;
    }
    Ok(profile)
}

/// Remove the profile `name`. Returns whether it existed.
pub fn remove_profile(rt: &Runtime, name: &str) -> Result<bool> {
    let home = &rt.layout.chatkeep_home;
    let mut config = load(home)?;
    let existed = config.profiles.contains_key(name);
    if existed && !rt.dry_run {
        config.profiles.remove(name);
        save(home, &config)?;
    }
    Ok(existed)
}

/// The profiles a run covers: the named one, or all of them.
pub fn selected(config: &Config, name: Option<&str>) -> Result<Vec<(String, Profile)>> {
    match name {
        Some(name) => {
            let profile = config.profiles.get(name).ok_or_else(|| {
                ui::hinted(
                    format!("no sync profile named {name}"),
                    "Run chatkeep claude sync profiles to see the ones that exist.",
                )
            })?;
            Ok(vec![(name.to_string(), profile.clone())])
        }
        None if config.profiles.is_empty() => Err(ui::hinted(
            "no sync profile exists yet",
            "Create one with: chatkeep claude sync set NAME ACCOUNT ACCOUNT (chatkeep claude accounts ls shows the accounts).",
        )),
        None => Ok(config
            .profiles
            .iter()
            .map(|(name, profile)| (name.clone(), profile.clone()))
            .collect()),
    }
}

/// One list entry as it is on disk.
#[derive(Debug, Clone)]
struct Entry {
    file: PathBuf,
    /// Shared with the memory of [`read_list`], so an unchanged entry costs no copy.
    json: Arc<Value>,
    modified: SystemTime,
}

impl Entry {
    /// What two entries of the same chat have to agree on: everything except the entry's own
    /// name and what belongs to its account.
    fn shared(&self) -> Value {
        let mut json = (*self.json).clone();
        if let Some(object) = json.as_object_mut() {
            object.shift_remove("sessionId");
            for key in ACCOUNT_BOUND {
                object.shift_remove(key);
            }
        }
        json
    }

    /// Whether this entry and `other` agree on what they have to share, as [`Entry::shared`]
    /// compares them, without copying either.
    fn agrees(&self, other: &Entry) -> bool {
        let skip = |key: &str| key == "sessionId" || ACCOUNT_BOUND.contains(&key);
        match (self.json.as_object(), other.json.as_object()) {
            (Some(mine), Some(theirs)) => {
                let kept = |object: &serde_json::Map<String, Value>| {
                    object.keys().filter(|key| !skip(key)).count()
                };
                kept(mine) == kept(theirs)
                    && mine
                        .iter()
                        .filter(|(key, _)| !skip(key))
                        .all(|(key, value)| theirs.get(key) == Some(value))
            }
            _ => self.json == other.json,
        }
    }

    fn title(&self) -> String {
        self.json
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }
}

/// The chat an entry belongs to: its Claude Code session, or the entry's own name for an
/// entry that has none yet.
fn chat_key(file: &Path, json: &Value) -> String {
    json.get("cliSessionId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            file.file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_default()
        })
}

/// The lists of several accounts, read together so that a chat is known by the Claude Code
/// session it runs in now.
///
/// When the app starts a chat on a new Claude Code session (it does when a chat is resumed
/// and the old session cannot go on), the entry gets a new `cliSessionId` and keeps the old
/// one in `priorCliSessionIds`. Another account may still list that chat under its old id,
/// and taken by id alone the chat would look deleted in the account that moved on and new in
/// every other. Every entry here is filed under the newest session of its chat instead.
struct Lists {
    /// Per list, its entries by chat. When a list holds a chat twice, the entry on the
    /// newest session stands for it, else the one changed last.
    entries: Vec<BTreeMap<String, Entry>>,
    /// Per list, the entries left over from an older session of a chat that the same list
    /// also holds on a newer one, with that chat. They only duplicate it.
    superseded: Vec<Vec<(String, Entry)>>,
}

fn read_lists<'a>(dirs: impl IntoIterator<Item = &'a Path>) -> Result<Lists> {
    let lists: Vec<Vec<(String, Entry)>> =
        dirs.into_iter().map(read_list).collect::<Result<_>>()?;
    let next = successors(lists.iter().flatten().map(|(key, entry)| (key, entry)));
    let mut entries = Vec::with_capacity(lists.len());
    let mut superseded = Vec::with_capacity(lists.len());
    for list in lists {
        let mut found: BTreeMap<String, (bool, Entry)> = BTreeMap::new();
        let mut left: Vec<(String, Entry)> = Vec::new();
        for (key, entry) in list {
            let chat = newest_session(&next, &key);
            let own = chat == key;
            let better = |existing: &(bool, Entry)| {
                (own, entry.modified) > (existing.0, existing.1.modified)
            };
            let loser = match found.get(&chat) {
                Some(existing) if !better(existing) => Some((own, entry)),
                _ => found.insert(chat.clone(), (own, entry)),
            };
            // An entry on the chat's own newest session is a plain second copy: left alone,
            // as before. One on an older session only duplicates the chat.
            if let Some((false, entry)) = loser {
                left.push((chat, entry));
            }
        }
        entries.push(
            found
                .into_iter()
                .map(|(chat, (_, entry))| (chat, entry))
                .collect(),
        );
        superseded.push(left);
    }
    Ok(Lists {
        entries,
        superseded,
    })
}

/// Per Claude Code session that a chat moved on from, the session it moved to, as the entries
/// say in `priorCliSessionIds`. When more entries name the same old session (a chat that moved
/// on twice names its first session in both its later entries), the smallest id is taken:
/// [`newest_session`] follows it on to the end.
fn successors<'a>(
    entries: impl Iterator<Item = (&'a String, &'a Entry)>,
) -> HashMap<String, String> {
    let mut next: HashMap<String, String> = HashMap::new();
    for (key, entry) in entries {
        let Some(prior) = entry
            .json
            .get("priorCliSessionIds")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for old in prior.iter().filter_map(Value::as_str) {
            if old == key {
                continue;
            }
            next.entry(old.to_string())
                .and_modify(|to| {
                    if key < to {
                        to.clone_from(key);
                    }
                })
                .or_insert_with(|| key.clone());
        }
    }
    next
}

/// The newest session of the chat that ran on session `id`, following `next`. A loop, which
/// the app should never write, ends at the id seen last before it.
fn newest_session(next: &HashMap<String, String>, id: &str) -> String {
    let mut at = id.to_string();
    let mut seen = HashSet::new();
    while let Some(to) = next.get(&at) {
        if !seen.insert(at.clone()) || seen.contains(to) {
            break;
        }
        at.clone_from(to);
    }
    at
}

/// Every entry of one account's list, with the chat it belongs to by its own session.
fn read_list(dir: &Path) -> Result<Vec<(String, Entry)>> {
    let mut found: Vec<(String, Entry)> = Vec::new();
    // A poisoned lock only means an earlier look panicked: start over from an empty memory.
    let mut seen = SEEN_ENTRIES.lock().unwrap_or_else(|poisoned| {
        let mut seen = poisoned.into_inner();
        seen.clear();
        seen
    });
    let mut kept: HashSet<PathBuf> = HashSet::new();
    for item in fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))? {
        let file = item?.path();
        let is_entry = file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("local_") && name.ends_with(".json"));
        if !is_entry {
            continue;
        }
        // The app may be writing this entry right now; the next sync picks it up.
        let Some(known) = look_entry(&file, &mut seen) else {
            continue;
        };
        kept.insert(file.clone());
        let modified = known
            .stamp
            .map_or(SystemTime::UNIX_EPOCH, |(_, modified)| modified);
        let json = Arc::clone(&known.json);
        let key = chat_key(&file, &json);
        found.push((
            key,
            Entry {
                file,
                json,
                modified,
            },
        ));
    }
    // Entries that are gone from this list are forgotten; other lists keep theirs.
    seen.retain(|file, _| file.parent() != Some(dir) || kept.contains(file));
    Ok(found)
}

/// One list entry as the last look found it. The watcher reads every list each round, the
/// app keeps thousands of entries, and it rewrites one each time its chat is focused: an
/// entry is parsed again only when its size or modification time changed.
#[derive(Clone)]
struct SeenEntry {
    stamp: Option<(u64, SystemTime)>,
    json: Arc<Value>,
    /// What the entry says apart from [`RESTLESS`], as the watcher compares it.
    digest: u64,
}

/// Fields of a list entry that the app rewrites while a chat is only being looked at. They
/// still go to the other accounts, but with the next real change: on their own they do not
/// make the watcher run a round.
const RESTLESS: [&str; 1] = ["lastFocusedAt"];

/// One list entry, from memory when its size and modification time are what they were at
/// the last look, else read and parsed anew. `None` for an entry that cannot be read or is
/// not a JSON object, such as one the app is writing right now.
fn look_entry(file: &Path, seen: &mut HashMap<PathBuf, SeenEntry>) -> Option<SeenEntry> {
    let stamp = fs::metadata(file)
        .ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    if let Some(known) = seen
        .get(file)
        .filter(|known| stamp.is_some() && known.stamp == stamp)
    {
        return Some(known.clone());
    }
    let raw = fs::read_to_string(file).ok()?;
    let json = serde_json::from_str::<Value>(&raw).ok()?;
    let object = json.as_object()?;
    let mut hasher = std::hash::DefaultHasher::new();
    for (key, value) in object {
        if RESTLESS.contains(&key.as_str()) {
            continue;
        }
        std::hash::Hash::hash(key, &mut hasher);
        std::hash::Hash::hash(&value.to_string(), &mut hasher);
    }
    let fresh = SeenEntry {
        stamp,
        digest: std::hash::Hasher::finish(&hasher),
        json: Arc::new(json),
    };
    seen.insert(file.to_path_buf(), fresh.clone());
    Some(fresh)
}

/// How the watcher sees the files of one chat list: an entry by what it says apart from
/// [`RESTLESS`], any other file, or an entry that cannot be read yet, by size and
/// modification time.
fn list_stamps(dir: &Path) -> Vec<String> {
    let Ok(items) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut seen = SEEN_ENTRIES.lock().unwrap_or_else(|poisoned| {
        let mut seen = poisoned.into_inner();
        seen.clear();
        seen
    });
    let mut files: Vec<String> = items
        .flatten()
        .filter_map(|item| {
            let name = item.file_name().to_string_lossy().to_string();
            let file = item.path();
            if name.starts_with("local_")
                && name.ends_with(".json")
                && let Some(known) = look_entry(&file, &mut seen)
            {
                return Some(format!("{name}:{:x}", known.digest));
            }
            let meta = item.metadata().ok()?;
            let stamp = meta
                .modified()
                .ok()?
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?
                .as_millis();
            Some(format!("{name}:{}:{stamp}", meta.len()))
        })
        .collect();
    files.sort();
    files
}

static SEEN_ENTRIES: LazyLock<Mutex<HashMap<PathBuf, SeenEntry>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Add,
    Update,
    Remove,
}

impl Action {
    pub fn verb(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Update => "update",
            Self::Remove => "remove",
        }
    }
}

/// What a step or a waiting decision is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Chat,
    /// A scheduled task of the desktop app.
    Task,
    /// A saved environment of the desktop app.
    Environment,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Task => "task",
            Self::Environment => "environment",
        }
    }

    fn counted(self, count: usize) -> String {
        match self {
            Self::Chat => ui::plural(count, "chat", "chats"),
            Self::Task => ui::plural(count, "scheduled task", "scheduled tasks"),
            Self::Environment => ui::plural(count, "environment", "environments"),
        }
    }
}

/// One change to one account's list.
#[derive(Debug, Clone)]
pub struct Step {
    pub kind: Kind,
    pub action: Action,
    pub chat: String,
    pub title: String,
    /// `account/organization` whose list changes.
    pub account: String,
    dest: PathBuf,
    /// What the entry holds afterwards, and the time it keeps.
    content: Option<(String, SystemTime)>,
    /// For a scheduled task: the task as the account lists it afterwards, and the time its
    /// list keeps. `dest` is then the account's task list.
    task: Option<(Value, SystemTime)>,
    /// For a scheduled task: the copies the plan was made from, so a list that changed before
    /// the plan is carried out is not written over.
    seen: Option<Seen>,
    /// For an environment: the preset as the account lists it afterwards, or for a removal the
    /// preset that goes. `account` is then the first profile member of the account, and
    /// `dest` is not used: the app keeps every account's environments in one store.
    environment: Option<Value>,
    /// The app holds this list and would write its own copy back; this step waits. An
    /// environment waits while the app is open at all.
    pub waits: bool,
    /// Why it waits for the app, for a chat or a scheduled task. An environment has none: it
    /// waits while the app is open at all.
    pub cause: Option<WaitReason>,
    /// For an update: the fields that differ from the entry that wins.
    pub changed: Vec<String>,
}

/// The copies of a scheduled task a step was planned from.
#[derive(Debug, Clone)]
struct Seen {
    /// The account's own copy; none when the task is added.
    own: Option<Value>,
    /// The list the winning copy came from, and that copy.
    source: Option<(PathBuf, Value)>,
}

/// How `claude sync decide` finds what an ID, KEY or ACCOUNT names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Matching {
    /// The whole key, or else the start of one; an account as `account/organization`, or the
    /// start of an account id.
    #[default]
    Start,
    /// Only the whole key, and an account only as `account/organization` or its whole id: a
    /// key that went stale is an error, never the start of another one.
    Exact,
}

/// What the user wants for a chat that one account deleted and another still lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Remove it from the accounts that still list it.
    Remove,
    /// Leave it where it is still listed, and stop asking.
    Keep,
    /// List it again in the account that deleted it.
    Restore,
}

/// What the user wants for an environment whose accounts hold different versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Give every account the version this account holds: an `account/organization`, an
    /// account id, or the start of one. An account that deleted the environment stays
    /// without it.
    Use(String),
    /// Leave every version where it is, and stop asking while none of them changes.
    KeepApart,
}

/// A chat that waits for a decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub kind: Kind,
    /// The chat id, `task:ID` for a scheduled task, or `env:NAME` for an environment.
    pub chat: String,
    pub title: String,
    /// `account/organization` of every account that deleted it. For an environment, every
    /// member of such an account.
    pub deleted_in: Vec<String>,
    /// `account/organization` of every account that still lists it. For an environment, every
    /// member of such an account.
    pub listed_in: Vec<String>,
    /// The desktop app holds a list that still has it, so removing it has to wait. Keeping it
    /// does not. An environment waits while the app is open at all.
    pub remove_waits: bool,
    /// For an environment: the version still listed. When the accounts that list it hold
    /// different versions, the one used last.
    pub environment: Option<Summary>,
}

/// Why changes wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WaitReason {
    /// The desktop app holds the list: it is open with that organization, or with that
    /// account when the open organization is not known.
    AppOpen,
    /// The app may still hold the chat from a list it has left.
    ChatHeld,
    /// The app's log does not go back to when the app started, so which lists it left, and
    /// which chats it may still hold from them, cannot be told.
    LogIncomplete,
    /// Environments are only written while the app is quit.
    Environments,
}

impl WaitReason {
    pub fn word(self) -> &'static str {
        match self {
            Self::AppOpen => "app_open",
            Self::ChatHeld => "chat_held",
            Self::LogIncomplete => "log_incomplete",
            Self::Environments => "environments",
        }
    }

    /// What `count` waiting changes wait for, as a sentence without its end.
    pub fn sentence(self, count: usize) -> String {
        match self {
            Self::AppOpen => format!(
                "{} until the Claude app is quit or switched to another organization",
                ui::plural(count, "change waits", "changes wait")
            ),
            Self::ChatHeld => format!(
                "{} until the Claude app is quit, or has gone back to the organization it left and away again: it still holds {} from there",
                ui::plural(count, "change waits", "changes wait"),
                if count == 1 {
                    "that chat"
                } else {
                    "those chats"
                }
            ),
            Self::LogIncomplete => format!(
                "{}: the log of the Claude app does not go back to when the app started, so chatkeep cannot tell which chats the app still holds; quit the Claude app once",
                ui::plural(count, "change waits", "changes wait")
            ),
            Self::Environments => format!(
                "{} until the Claude app is quit",
                ui::plural(
                    count,
                    "environment change waits",
                    "environment changes wait"
                )
            ),
        }
    }
}

/// Changes to one account's lists that are ready and wait for the desktop app. No one has to
/// decide anything about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// `account/organization` whose lists the changes are for.
    pub account: String,
    pub changes: usize,
    pub reason: WaitReason,
}

/// How one member of a profile holds a chat, scheduled task or environment, as the plan read
/// its lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holding {
    /// It lists it (for an environment: the version the others are to hold).
    Listed,
    /// It does not list it.
    Missing,
    /// An environment: it holds another version.
    Differs,
    /// A scheduled task: it runs the desktop app's own import of it, under another id.
    Imported,
    /// Its list cannot be read right now.
    Unknown,
}

impl Holding {
    pub fn word(self) -> &'static str {
        match self {
            Self::Listed => "listed",
            Self::Missing => "missing",
            Self::Differs => "differs",
            Self::Imported => "imported",
            Self::Unknown => "unknown",
        }
    }
}

/// Where a chat, scheduled task or environment stands in its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemStatus {
    /// A sync has nothing to do for it.
    InSync,
    /// A sync makes a change for it right now.
    Ready,
    /// A change for it waits for the desktop app.
    Waits,
    /// It waits for a decision: deleted in one account and still listed in another, or an
    /// environment whose accounts hold different versions.
    ToDecide,
    /// An environment whose versions the user keeps apart.
    KeptApart,
    /// The sync leaves it as it is though the accounts do not hold it alike: a scheduled task
    /// the desktop app imported itself, an account whose list cannot be read, a chat without a
    /// transcript on this machine, and the like.
    LeftAlone,
}

impl ItemStatus {
    pub fn word(self) -> &'static str {
        match self {
            Self::InSync => "in_sync",
            Self::Ready => "ready",
            Self::Waits => "waits",
            Self::ToDecide => "to_decide",
            Self::KeptApart => "kept_apart",
            Self::LeftAlone => "left_alone",
        }
    }
}

/// How one member of the profile holds an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemAccount {
    /// `account/organization`.
    pub account: String,
    pub holding: Holding,
    /// A scheduled task: whether this account's copy is switched on.
    pub enabled: Option<bool>,
    /// A scheduled task: this account's copy is linked to a task in the cloud, so the sync
    /// keeps it switched off there; switching it on elsewhere does not reach it.
    pub cloud_linked: bool,
}

/// One chat, scheduled task or environment that a member of a profile lists, with how every
/// member holds it and where it stands. [`Plan::items`] makes these from what the plan read
/// and decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// The chat id, `task:ID` or `env:NAME`, as `claude sync decide` takes it.
    pub key: String,
    pub title: String,
    /// A chat: the folder it runs in.
    pub folder: Option<String>,
    /// A scheduled task: its cron line, as the app's list has it.
    pub cron: Option<String>,
    /// A one-time scheduled task: when it runs, in milliseconds since 1970.
    pub fire_at: Option<i64>,
    /// A scheduled task: whether it is switched on.
    pub enabled: Option<bool>,
    /// A scheduled task: its newest last run, as the app writes it.
    pub last_run: Option<String>,
    /// A scheduled task that is the desktop app's own import of a task of another account of
    /// the profile: the key of that task. The sync leaves such a copy alone.
    pub imported_from: Option<String>,
    /// An environment: the version the accounts are to hold, or the one used last.
    pub environment: Option<Summary>,
    /// An environment one account renamed, which the plan renames in the other accounts
    /// too: the key it had. Its old key is no item of its own then.
    pub renamed_from: Option<String>,
    /// A chat: when its entry changed last, the newest of the accounts.
    pub changed_at: Option<SystemTime>,
    /// Every member of the profile, in the profile's order.
    pub accounts: Vec<ItemAccount>,
    pub status: ItemStatus,
    /// For [`ItemStatus::Waits`]: why.
    pub waits: Vec<WaitReason>,
    /// An environment the plan found kept apart.
    apart: bool,
}

impl Item {
    /// An item as a sub-plan found it; its status is set by [`Plan::items`].
    fn found(kind: Kind, key: String, title: String, accounts: Vec<ItemAccount>) -> Self {
        Self {
            kind,
            key,
            title,
            folder: None,
            cron: None,
            fire_at: None,
            enabled: None,
            last_run: None,
            imported_from: None,
            environment: None,
            renamed_from: None,
            changed_at: None,
            accounts,
            status: ItemStatus::InSync,
            waits: Vec::new(),
            apart: false,
        }
    }
}

impl ItemAccount {
    fn holding(account: &str, holding: Holding) -> Self {
        Self {
            account: account.to_string(),
            holding,
            enabled: None,
            cloud_linked: false,
        }
    }
}

/// Why `step` waits, in the words of `claude sync pending`.
fn wait_reason(step: &Step) -> WaitReason {
    match step.kind {
        Kind::Environment => WaitReason::Environments,
        _ => step.cause.unwrap_or(WaitReason::AppOpen),
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub name: String,
    profile: Profile,
    /// Additions and updates.
    pub steps: Vec<Step>,
    /// Entries of chats that were deleted in another account. They only go after a yes.
    pub removals: Vec<Step>,
    /// Per chat in `removals`, the accounts that deleted it.
    deleted: BTreeMap<String, Vec<String>>,
    /// Chats other accounts list that have no transcript on this machine.
    pub without_transcript: usize,
    /// Accounts whose scheduled tasks were left alone, and why.
    pub task_notes: Vec<String>,
    /// Per scheduled task the desktop app would not take, why it is not copied.
    task_refused: BTreeMap<String, String>,
    /// Environments whose accounts hold different versions. They wait for a choice.
    pub conflicts: Vec<Conflict>,
    /// Why the environments of some accounts, or some environments, were left alone.
    pub environment_notes: Vec<String>,
    /// Per environment in `removals`, the version still listed.
    environment_summaries: BTreeMap<String, Summary>,
    /// The environment lists the plan was made from, so lists that changed before the plan
    /// is carried out are not written over.
    environments_seen: Option<environments::Seen>,
    /// Two environment versions picked in one decision that cannot both hold.
    environment_clash: Option<String>,
    /// The other environments a picked version changes along with it.
    environment_also: Vec<environments::Also>,
    listings: Vec<(String, PathBuf)>,
    /// The organization the app has open was known when the plan was made: a change for the
    /// app waits for that organization, not for the whole account.
    organization_known: bool,
    /// The same for the organization whose task list the app holds.
    tasks_organization_known: bool,
    /// The app was open and its settings did not say which account it is signed in with, so
    /// every list counted as held.
    account_unknown: bool,
    /// Every chat, scheduled task and environment the plan read, before their status is set.
    found: Vec<Item>,
    /// Why the desktop app's store of environments cannot be used now. The plan then holds
    /// no environment at all.
    pub environments_error: Option<String>,
    /// The read of the app's store the environments were planned from, to plan them again for
    /// a decision without reading again.
    environments_read: Option<std::sync::Arc<environments::Read>>,
}

impl Plan {
    /// The change to another environment that `step` makes along with a picked version.
    fn along(&self, step: &Step) -> Option<&environments::Also> {
        self.environment_also
            .iter()
            .find(|also| also.key == step.chat && also.account == step.account)
    }

    /// The environment part of this plan, planned again from the same read of the app's
    /// store for the records of `profile`: nothing is read again, and the chats and scheduled
    /// tasks are left out, so a decision about environments only is worked out without
    /// copying them. What a decision does to the environments does not depend on them.
    fn environments_only(&self, profile: &Profile) -> Plan {
        let saved = match &self.environments_read {
            Some(read) => environments::plan_from(
                read,
                &self.name,
                &self.listings,
                &profile.environments,
                profile.environment_records_error.as_deref(),
            ),
            None => environments::EnvironmentPlan::default(),
        };
        Plan {
            name: self.name.clone(),
            profile: profile.clone(),
            steps: saved.steps,
            removals: saved.removals,
            deleted: saved.deleted,
            without_transcript: 0,
            task_notes: Vec::new(),
            task_refused: BTreeMap::new(),
            conflicts: saved.conflicts,
            environment_notes: saved.notes,
            environment_summaries: saved.summaries,
            environments_seen: saved.seen,
            environment_clash: saved.clash,
            environment_also: saved.also,
            listings: self.listings.clone(),
            organization_known: self.organization_known,
            tasks_organization_known: self.tasks_organization_known,
            account_unknown: self.account_unknown,
            found: saved.items,
            environments_error: saved.unreadable,
            environments_read: self.environments_read.clone(),
        }
    }

    /// What every choice about the conflicts does, worked out by the code a decision runs:
    /// for each version the pick of it, and keeping the versions apart. From it each conflict
    /// gets `also_changes` (the other environments some pick changes along) and its
    /// `fingerprint`: what is shown of it and what every one of those choices does. Each
    /// choice plans the environments once more from the read this plan was made from; nothing
    /// is read again. With `only`, just the conflicts of those keys; the others keep both
    /// empty. A plan leaves them empty until this is asked for: only what shows them, or
    /// checks a fingerprint, pays for it.
    pub fn examine(&mut self, only: Option<&BTreeSet<String>>) {
        let found: Vec<Option<(Vec<String>, String)>> = self
            .conflicts
            .iter()
            .map(|conflict| {
                if only.is_some_and(|keys| !keys.contains(&conflict.key)) {
                    return None;
                }
                let picks = (0..conflict.versions.len())
                    .map(Picked::Use)
                    .chain([Picked::Apart]);
                let mut also: BTreeSet<String> = BTreeSet::new();
                let mut outcomes: Vec<Value> = Vec::new();
                for pick in picks {
                    let decision = Decision {
                        chosen: BTreeMap::new(),
                        picked: BTreeMap::from([(conflict.key.clone(), pick)]),
                    };
                    let (updated, unrecorded) = decided_records(self, &decision);
                    let after = self.environments_only(&updated);
                    // The write checks for the app itself; the outcome does not depend on it.
                    let worked = work_out(self, after, updated, &unrecorded, &decision, &|_| None);
                    if let Ok(decided) = &worked {
                        also.extend(decided.along_names());
                    }
                    outcomes.push(outcome_of(&worked, self));
                }
                let whole = environments::canonical(&json!({
                    "shown": conflict.shown(),
                    "outcomes": outcomes,
                }));
                let fingerprint = Sha256::digest(whole.to_string().as_bytes())
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                Some((also.into_iter().collect(), fingerprint))
            })
            .collect();
        for (conflict, found) in self.conflicts.iter_mut().zip(found) {
            if let Some((also, fingerprint)) = found {
                conflict.also_changes = also;
                conflict.fingerprint = fingerprint;
            }
        }
    }
}

impl Step {
    /// This step, waiting when `app` holds the list it changes.
    fn held_by(mut self, app: &AppState) -> Self {
        self.cause = app.blocks(&self);
        self.waits = self.cause.is_some();
        self
    }
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.removals.is_empty()
    }

    /// Steps that can run now.
    pub fn ready(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| !step.waits)
    }

    /// The chats that wait for a decision: deleted in one account, still listed in another.
    pub fn pending(&self) -> Vec<Pending> {
        let mut found: BTreeMap<&str, Pending> = BTreeMap::new();
        for step in &self.removals {
            let entry = found.entry(step.chat.as_str()).or_insert_with(|| Pending {
                kind: step.kind,
                chat: step.chat.clone(),
                title: step.title.clone(),
                deleted_in: self.deleted.get(&step.chat).cloned().unwrap_or_default(),
                listed_in: Vec::new(),
                remove_waits: false,
                environment: self.environment_summaries.get(&step.chat).cloned(),
            });
            if entry.title.is_empty() {
                entry.title = step.title.clone();
            }
            if step.kind == Kind::Environment {
                // Every member of the account lists it: they share one list.
                entry.listed_in.extend(self.members(&step.account));
            } else {
                entry.listed_in.push(step.account.clone());
            }
            entry.remove_waits |= step.waits;
        }
        found.into_values().collect()
    }

    /// The additions and updates that wait for the desktop app, counted per account and
    /// reason. Removals are not in here: they wait for a decision first.
    pub fn waiting(&self) -> Vec<Waiting> {
        let mut counts: BTreeMap<(&str, WaitReason), usize> = BTreeMap::new();
        for step in self.steps.iter().filter(|step| step.waits) {
            *counts
                .entry((step.account.as_str(), wait_reason(step)))
                .or_default() += 1;
        }
        counts
            .into_iter()
            .map(|((account, reason), changes)| Waiting {
                account: account.to_string(),
                changes,
                reason,
            })
            .collect()
    }

    /// Every chat, scheduled task and environment a member of the profile lists, each with
    /// how every member holds it and where it stands. The status comes from this plan alone:
    /// what waits for a decision is what [`Plan::pending`] and `conflicts` hold, and what a
    /// sync changes or holds back is in its steps, so this never disagrees with a sync.
    pub fn items(&self) -> Vec<Item> {
        let decide: BTreeSet<(Kind, &str)> = self
            .removals
            .iter()
            .map(|step| (step.kind, step.chat.as_str()))
            .chain(
                self.conflicts
                    .iter()
                    .map(|conflict| (Kind::Environment, conflict.key.as_str())),
            )
            .collect();
        let mut items = self.found.clone();
        for item in &mut items {
            let steps: Vec<&Step> = self
                .steps
                .iter()
                .filter(|step| step.kind == item.kind && step.chat == item.key)
                .collect();
            let waits: BTreeSet<WaitReason> = steps
                .iter()
                .filter(|step| step.waits)
                .map(|step| wait_reason(step))
                .collect();
            item.status = if decide.contains(&(item.kind, item.key.as_str())) {
                ItemStatus::ToDecide
            } else if !waits.is_empty() {
                ItemStatus::Waits
            } else if !steps.is_empty() {
                ItemStatus::Ready
            } else if item.apart {
                ItemStatus::KeptApart
            } else if item.imported_from.is_some() || !self.held_alike(item) {
                ItemStatus::LeftAlone
            } else {
                ItemStatus::InSync
            };
            if item.status == ItemStatus::Waits {
                item.waits = waits.into_iter().collect();
            }
        }
        items
    }

    /// Whether every member holds `item` as the others do: it lists it, runs the app's own
    /// import of it, or the user chose to keep it out of that member after it was deleted
    /// there.
    fn held_alike(&self, item: &Item) -> bool {
        let kept = |member: &str| match item.kind {
            Kind::Environment => self
                .profile
                .environments
                .kept
                .get(&item.key)
                .is_some_and(|ids| ids.contains(short(member))),
            Kind::Chat | Kind::Task => self
                .profile
                .kept
                .get(&item.key)
                .is_some_and(|members| members.contains(member)),
        };
        item.accounts.iter().all(|account| match account.holding {
            Holding::Listed | Holding::Imported => true,
            Holding::Missing => kept(&account.account),
            Holding::Differs | Holding::Unknown => false,
        })
    }

    /// The members of the profile that belong to the account of member `account`.
    fn members(&self, account: &str) -> Vec<String> {
        self.listings
            .iter()
            .filter(|(label, _)| short(label) == short(account))
            .map(|(label, _)| label.clone())
            .collect()
    }
}

/// The warning for `count` environments whose accounts hold different versions.
pub fn differ_warning(name: &str, count: usize) -> Option<String> {
    (count > 0).then(|| {
        format!(
            "{} between the accounts; choose a version with chatkeep claude sync decide {name}, or in the Chatkeep app",
            ui::plural(count, "environment differs", "environments differ")
        )
    })
}

fn short(account: &str) -> &str {
    account.split('/').next().unwrap_or(account)
}

/// What the desktop app holds right now. It reads a chat list and a task list once, when it
/// opens their organization, and writes its own copy back over any change, so a change to a
/// list it holds has to wait. And it may go on holding single chats of a list it left.
struct AppState {
    open: bool,
    /// The process the app's settings name as the running app, when it runs.
    pid: Option<u32>,
    /// The account the app was last signed in with.
    signed_in: Option<String>,
    /// What the app's log says since it started. None when there is nothing to go by.
    look: Option<open::Look>,
    /// The chats that have a running process, each with the second its process started when
    /// that is known (the earliest, when a chat has several). Looked up only while `look` is
    /// known.
    running: HashMap<String, Option<i64>>,
    /// What chatkeep remembers about the lists the app has left.
    record: held::Record,
    /// When this look was taken, in seconds since 1970.
    now: i64,
}

/// One look at the desktop app: its processes, its settings, and what its log says since it
/// started. Both the sync and [`open_app`] start from it, so they never disagree.
struct AppLook {
    processes: Vec<crate::cursor::process::ProcessInfo>,
    apps: Vec<u32>,
    settings: open::Settings,
    look: Option<open::Look>,
}

impl AppLook {
    fn read(rt: &Runtime) -> Result<Self> {
        let processes = rt.processes.processes()?;
        let apps = live::desktop_apps(&processes);
        let settings = open::settings(&rt.layout);
        let look = if apps.is_empty() {
            None
        } else {
            open::look(&rt.layout, &settings, &apps)
        };
        Ok(Self {
            processes,
            apps,
            settings,
            look,
        })
    }
}

/// What the desktop app has open, as the sync sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenApp {
    /// The desktop app runs.
    pub running: bool,
    /// The list (`account/organization`) it has open, when its settings and its log say so
    /// beyond doubt. None while it is quit, and while it runs and that is not known.
    pub open: Option<String>,
}

/// Whether the desktop app runs, and which account and organization it has open. The same
/// look the sync takes before it lets a change wait; it reads and writes nothing else.
pub fn open_app(rt: &Runtime) -> Result<OpenApp> {
    let AppLook {
        apps,
        settings,
        look,
        ..
    } = AppLook::read(rt)?;
    // The log is only believed for the account the settings name (see `open::look`).
    let open = look
        .and_then(|look| look.organization)
        .zip(settings.signed_in)
        .map(|(organization, account)| format!("{account}/{}", organization.id));
    Ok(OpenApp {
        running: !apps.is_empty(),
        open,
    })
}

impl AppState {
    fn read(rt: &Runtime) -> Result<Self> {
        let AppLook {
            processes,
            apps,
            settings,
            look,
        } = AppLook::read(rt)?;
        let mut running: HashMap<String, Option<i64>> = HashMap::new();
        if look.is_some() {
            for session in live::sessions(&rt.layout, &processes)? {
                let Some(chat) = session.session_id else {
                    continue;
                };
                let started = session.started_at.map(|millis| millis / 1000);
                running
                    .entry(chat)
                    // A start that is not known may be any: it stays not known.
                    .and_modify(|known| *known = (*known).zip(started).map(|(a, b)| a.min(b)))
                    .or_insert(started);
            }
        }
        let record = match &look {
            Some(look) => held::Record::load(&rt.layout.chatkeep_home, look.started),
            None => held::Record::default(),
        };
        Ok(Self {
            open: !apps.is_empty(),
            pid: settings.pid().filter(|pid| apps.contains(pid)),
            signed_in: settings.signed_in,
            look,
            running,
            record,
            now: held::millis(SystemTime::now()) / 1000,
        })
    }

    /// Whether `account` (`account/organization`) is of the account the app is signed in
    /// with, and when `open` is known, of that organization too.
    fn within(&self, account: &str, open: Option<&str>) -> bool {
        let (id, organization) = account.split_once('/').unwrap_or((account, ""));
        self.signed_in.as_deref() == Some(id) && open.is_none_or(|open| open == organization)
    }

    /// The organization of the signed in account the app has open, when its log says so
    /// beyond doubt. Without it, every list of the account counts as held.
    fn organization(&self) -> Option<&open::Organization> {
        self.look.as_ref()?.organization.as_ref()
    }

    /// The organization whose task list the app holds, when its log says that too.
    fn tasks_organization(&self) -> Option<&open::Organization> {
        self.organization().filter(|open| open.tasks)
    }

    /// Whether the app holds the chat list of `account`. When the app is open and its
    /// settings do not say which account (it may be writing them), every list counts.
    fn holds_chats(&self, account: &str) -> bool {
        let open = self.organization().map(|open| open.id.as_str());
        self.open && (self.signed_in.is_none() || self.within(account, open))
    }

    /// Whether the app holds the task list of `account`. When the app is open and its
    /// settings do not say which account (it may be writing them), every list counts.
    fn holds_tasks(&self, account: &str) -> bool {
        let open = self.tasks_organization().map(|open| open.id.as_str());
        self.open && (self.signed_in.is_none() || self.within(account, open))
    }

    /// When the app left the list of `account`, if it opened that list since it started and
    /// is not in it now. When its log does not show everything it did since it started, every
    /// list it does not hold may have been opened and left, at a time that is not known.
    fn left(&self, account: &str) -> Option<Left> {
        let look = self.look.as_ref().filter(|_| self.open)?;
        if self.holds_chats(account) {
            return None;
        }
        match look.left.get(account) {
            Some(at) => Some(Left::At {
                early: at.early,
                late: at.late,
            }),
            None if look.complete => None,
            None => Some(Left::Unknown(look.started)),
        }
    }

    /// Whether `chat` runs in a process the app may have kept when it left a list. The app
    /// ends every process it does not keep when it leaves (and starts a chat it shows in the
    /// next list anew), so only a process from before that moment can be a kept one. A chat
    /// the user works on after the switch runs in a process that started later, and is free
    /// in the list that was left.
    fn runs_from_before(&self, chat: &str, left: Left) -> bool {
        match (self.running.get(chat), left) {
            (None, _) => false,
            // When the app left is not known, or when the process started: it may be kept.
            (Some(_), Left::Unknown(_)) | (Some(None), Left::At { .. }) => true,
            // The later of the two moments the app may have left: a process from before
            // that one may be kept.
            (Some(Some(started)), Left::At { late, .. }) => *started <= late + KEPT_MARGIN,
        }
    }

    /// Why the app may still hold `chat` of the list of `account`, a list it has left, and so
    /// would write its own copy of the entry `file` back. None when it does not.
    ///
    /// With several accounts signed in, the app keeps a chat that is at work in memory when
    /// it switches to another account or organization. It goes on saving that chat's entry in
    /// the list it left, also after the chat's process has stopped (the last save comes a few
    /// seconds after that), until it opens that list again, the account signs out, or the app
    /// quits. The app does not say which chats it kept, so a chat counts as kept when it runs
    /// in a process from before the app left, did so at an earlier look, or has an entry that
    /// was written since the app left by something other than chatkeep.
    fn kept(&self, account: &str, chat: &str, file: &Path) -> Option<WaitReason> {
        let left = self.left(account)?;
        let reason = match left {
            Left::At { .. } => WaitReason::ChatHeld,
            Left::Unknown(_) => WaitReason::LogIncomplete,
        };
        if self.runs_from_before(chat, left) || self.record.seen(account, left.second(), chat) {
            return Some(reason);
        }
        let modified = fs::metadata(file).and_then(|meta| meta.modified()).ok()?;
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        // The log has whole seconds: an entry written in the second the app left counts.
        (held::millis(modified) >= left.second().saturating_mul(1000)
            && !self.record.ours(account, &name, modified))
        .then_some(reason)
    }

    /// Why `step` cannot be carried out now. None when it can.
    fn blocks(&self, step: &Step) -> Option<WaitReason> {
        match step.kind {
            // A new entry is a file the app does not know yet: it has no copy to write back.
            Kind::Chat if step.action == Action::Add => None,
            Kind::Chat if self.holds_chats(&step.account) => Some(WaitReason::AppOpen),
            Kind::Chat => self.kept(&step.account, &step.chat, &step.dest),
            Kind::Task => self
                .holds_tasks(&step.account)
                .then_some(WaitReason::AppOpen),
            // The write of the environments checks for the app itself.
            Kind::Environment => None,
        }
    }

    /// Put on record what this look and the writes of `wrote` say: the chats that run now in
    /// a process the app may have kept from a list it left, and the entries chatkeep wrote
    /// itself, so the next look does not take them for the app's.
    fn remember(&mut self, rt: &Runtime, lists: &[(String, PathBuf)], wrote: &[&Step]) {
        if !self.open {
            // The app is gone: what was remembered was about that run of it.
            held::forget(&rt.layout.chatkeep_home);
            return;
        }
        // The app runs and nothing is known about it right now (its settings may be being
        // written): what is on record stays, for the next look that knows more.
        let Some(started) = self.look.as_ref().map(|look| look.started) else {
            return;
        };
        for (account, _) in lists {
            let Some(left) = self.left(account) else {
                continue;
            };
            // Right after the app left, a process from before may only be one the app is
            // still ending (it ends every process it does not keep). Such a chat waits while
            // it runs, like any other from before, but goes on record only when it still runs
            // once that is over.
            if !left.settled(self.now) {
                continue;
            }
            let chats: Vec<&String> = self
                .running
                .keys()
                .filter(|chat| self.runs_from_before(chat, left))
                .collect();
            self.record
                .note_seen(account, left.second(), chats.into_iter());
        }
        let entries = wrote
            .iter()
            .filter(|step| step.kind == Kind::Chat && step.action != Action::Remove);
        for step in entries {
            let Some(name) = step.dest.file_name() else {
                continue;
            };
            let Ok(modified) = fs::metadata(&step.dest).and_then(|meta| meta.modified()) else {
                continue;
            };
            // An older time is from before the app started, so before it left any list: such
            // an entry is never taken for one the app saved since.
            if held::millis(modified) >= started.saturating_mul(1000) {
                self.record
                    .note_wrote(&step.account, &name.to_string_lossy(), modified);
            }
        }
        let mut record = std::mem::take(&mut self.record);
        // The changes are made; a note that cannot be written must not undo them. Without it
        // chatkeep takes its own writes for the app's, and those chats wait: the safe side.
        let left = |list: &str| self.left(list).map(Left::second);
        if let Err(err) = record.save(&rt.layout.chatkeep_home, left) {
            ui::warn(&format!(
                "what chatkeep remembers about the lists the desktop app left was not saved: {err:#}"
            ));
        }
        self.record = record;
    }
}

/// When the app left a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// As its log has it. A clock time that occurs twice (the hour a clock is set back) gives
    /// two moments, the earlier and the later; else they are the same second.
    At { early: i64, late: i64 },
    /// At some time since it started at this second: its log does not go back that far.
    Unknown(i64),
}

impl Left {
    /// The second that counts for what was written: an entry written since may be the app's.
    /// The earlier of two moments, so nothing the app wrote is missed.
    fn second(self) -> i64 {
        match self {
            Self::At { early, .. } => early,
            Self::Unknown(second) => second,
        }
    }

    /// Whether, at `now` (seconds since 1970), the app has had the time to end the processes
    /// it did not keep when it left.
    fn settled(self, now: i64) -> bool {
        match self {
            Self::At { late, .. } => now >= late + TEARDOWN_SECONDS,
            Self::Unknown(_) => true,
        }
    }
}

/// How long after it leaves a list the app may still be ending the processes it does not
/// keep.
const TEARDOWN_SECONDS: i64 = 10;

/// How many seconds after the app left a list a process may have started and still count as
/// one from before: the log has whole seconds, and the two clocks are read apart.
const KEPT_MARGIN: i64 = 2;

/// The entry `winner` becomes in another account: the same chat, under that account's own
/// entry name, keeping what belongs to that account.
fn merged(winner: &Entry, target: Option<&Entry>, name: &str) -> Result<String> {
    let mut json = (*winner.json).clone();
    let object = json
        .as_object_mut()
        .context("list entry is not an object")?;
    for key in ACCOUNT_BOUND {
        object.shift_remove(key);
        if let Some(own) = target.and_then(|entry| entry.json.get(key)) {
            object.insert(key.to_string(), own.clone());
        }
    }
    object.insert("sessionId".to_string(), Value::String(name.to_string()));
    Ok(serde_json::to_string(&json)?)
}

/// The fields two entries of one chat disagree on.
fn differing(old: &Value, new: &Value) -> Vec<String> {
    let (Some(old), Some(new)) = (old.as_object(), new.as_object()) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = new
        .iter()
        .filter(|(key, value)| old.get(*key) != Some(value))
        .map(|(key, _)| key.clone())
        .collect();
    keys.extend(old.keys().filter(|key| !new.contains_key(*key)).cloned());
    keys
}

/// Work out what brings the accounts of `profile` in step. Nothing is written.
pub fn plan(rt: &Runtime, name: &str, profile: &Profile) -> Result<Plan> {
    let all = accounts::listings(&rt.layout)?;
    let mut listings: Vec<(String, PathBuf)> = Vec::new();
    for label in &profile.accounts {
        let Some(found) = all
            .iter()
            .find(|listing: &&Listing| &listing.label() == label)
        else {
            return Err(ui::hinted(
                format!("sync profile {name}: account {label} has no chat list on this machine"),
                format!(
                    "Set the profile again with: chatkeep claude sync set {name} ACCOUNT ACCOUNT"
                ),
            ));
        };
        listings.push((label.clone(), found.dir.clone()));
    }
    let app = AppState::read(rt)?;

    let Lists {
        entries,
        superseded,
    } = read_lists(listings.iter().map(|(_, dir)| dir.as_path()))?;
    let on_disk = store::session_ids(rt)?;
    let chats: BTreeSet<&String> = entries.iter().flat_map(|found| found.keys()).collect();
    let mut found: Vec<Item> = chats
        .iter()
        .filter_map(|chat| chat_item(chat, &listings, &entries))
        .collect();
    let empty = BTreeSet::new();
    let mut steps = Vec::new();
    // An entry left over from an older session of a chat that its list also holds on a newer
    // one only duplicates that chat, so it goes without a question. The chat stays listed.
    for ((account, _), left) in listings.iter().zip(&superseded) {
        for (chat, entry) in left {
            steps.push(
                Step {
                    kind: Kind::Chat,
                    task: None,
                    seen: None,
                    environment: None,
                    action: Action::Remove,
                    chat: chat.clone(),
                    title: entry.title(),
                    account: account.clone(),
                    dest: entry.file.clone(),
                    content: None,
                    waits: false,
                    cause: None,
                    changed: Vec::new(),
                }
                .held_by(&app),
            );
        }
    }
    let mut removals = Vec::new();
    let mut deleted = BTreeMap::new();
    let mut without_transcript = 0usize;
    for chat in chats {
        let holders: Vec<usize> = (0..listings.len())
            .filter(|index| entries[*index].contains_key(chat))
            .collect();
        let deleted_in: Vec<usize> = (0..listings.len())
            .filter(|index| {
                !entries[*index].contains_key(chat)
                    && profile
                        .known
                        .get(&listings[*index].0)
                        .unwrap_or(&empty)
                        .contains(chat)
            })
            .collect();
        // A chat the user chose to keep syncs on between the other accounts, as long as no
        // account deleted it since.
        let kept = profile.kept.get(chat).is_some_and(|accounts| {
            deleted_in
                .iter()
                .all(|index| accounts.contains(&listings[*index].0))
        });
        if !deleted_in.is_empty() && !kept {
            deleted.insert(
                chat.clone(),
                deleted_in
                    .iter()
                    .map(|index| listings[*index].0.clone())
                    .collect(),
            );
            for index in holders {
                let entry = &entries[index][chat];
                removals.push(
                    Step {
                        kind: Kind::Chat,
                        task: None,
                        seen: None,
                        environment: None,
                        action: Action::Remove,
                        chat: chat.clone(),
                        title: entry.title(),
                        account: listings[index].0.clone(),
                        dest: entry.file.clone(),
                        content: None,
                        waits: false,
                        cause: None,
                        changed: Vec::new(),
                    }
                    .held_by(&app),
                );
            }
            continue;
        }
        let Some(winner) = newest_entry(holders.iter().map(|index| &entries[*index][chat])) else {
            continue;
        };
        for (index, (account, dir)) in listings.iter().enumerate() {
            match entries[index].get(chat) {
                Some(entry) if entry.agrees(winner) => {}
                Some(entry) => {
                    let own = entry
                        .json
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            entry
                                .file
                                .file_stem()
                                .map(|stem| stem.to_string_lossy().to_string())
                        })
                        .unwrap_or_default();
                    steps.push(
                        Step {
                            kind: Kind::Chat,
                            task: None,
                            seen: None,
                            environment: None,
                            action: Action::Update,
                            chat: chat.clone(),
                            title: winner.title(),
                            account: account.clone(),
                            dest: entry.file.clone(),
                            content: Some((merged(winner, Some(entry), &own)?, winner.modified)),
                            waits: false,
                            cause: None,
                            changed: differing(&entry.shared(), &winner.shared()),
                        }
                        .held_by(&app),
                    );
                }
                None => {
                    if deleted_in.contains(&index) {
                        continue;
                    }
                    if !on_disk.contains(chat) {
                        without_transcript += 1;
                        continue;
                    }
                    let mut stem = winner
                        .file
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if stem.is_empty() || exists(&dir.join(format!("{stem}.json"))) {
                        stem = format!("local_{}", uuid::Uuid::new_v4());
                    }
                    steps.push(Step {
                        kind: Kind::Chat,
                        task: None,
                        seen: None,
                        environment: None,
                        action: Action::Add,
                        chat: chat.clone(),
                        title: winner.title(),
                        account: account.clone(),
                        dest: dir.join(format!("{stem}.json")),
                        content: Some((merged(winner, None, &stem)?, winner.modified)),
                        waits: false,
                        cause: None,
                        changed: Vec::new(),
                    });
                }
            }
        }
    }
    let mut scheduled = tasks::plan(&listings, profile, |account| app.holds_tasks(account));
    for step in scheduled.steps.iter_mut().chain(&mut scheduled.removals) {
        step.cause = step.waits.then_some(WaitReason::AppOpen);
    }
    steps.extend(scheduled.steps);
    removals.extend(scheduled.removals);
    deleted.extend(scheduled.deleted);
    let read = std::sync::Arc::new(environments::read(rt, &listings));
    let saved = environments::plan_from(
        &read,
        name,
        &listings,
        &profile.environments,
        profile.environment_records_error.as_deref(),
    );
    steps.extend(saved.steps);
    removals.extend(saved.removals);
    deleted.extend(saved.deleted);
    found.extend(scheduled.items);
    found.extend(saved.items);
    let environments_error = saved.unreadable;
    Ok(Plan {
        name: name.to_string(),
        profile: profile.clone(),
        steps,
        removals,
        deleted,
        without_transcript,
        task_notes: scheduled.notes,
        task_refused: scheduled.refused,
        conflicts: saved.conflicts,
        environment_notes: saved.notes,
        environment_summaries: saved.summaries,
        environments_seen: saved.seen,
        environment_clash: saved.clash,
        environment_also: saved.also,
        listings,
        organization_known: app.organization().is_some(),
        tasks_organization_known: app.tasks_organization().is_some(),
        account_unknown: app.open && app.signed_in.is_none(),
        found,
        environments_error,
        environments_read: Some(read),
    })
}

/// The entry that stands for a chat among `holders`: the one changed last. A sync takes its
/// title and the rest of what the list shows to every account.
fn newest_entry<'a>(holders: impl Iterator<Item = &'a Entry>) -> Option<&'a Entry> {
    holders.max_by(|a, b| {
        a.modified
            .cmp(&b.modified)
            .then_with(|| b.file.cmp(&a.file))
    })
}

/// How the members in `listings` hold `chat`, with what the entry that stands for it shows.
fn chat_item(
    chat: &str,
    listings: &[(String, PathBuf)],
    entries: &[BTreeMap<String, Entry>],
) -> Option<Item> {
    let winner = newest_entry(entries.iter().filter_map(|found| found.get(chat)))?;
    let accounts = listings
        .iter()
        .zip(entries)
        .map(|((account, _), found)| {
            let holding = if found.contains_key(chat) {
                Holding::Listed
            } else {
                Holding::Missing
            };
            ItemAccount::holding(account, holding)
        })
        .collect();
    let mut item = Item::found(Kind::Chat, chat.to_string(), winner.title(), accounts);
    item.folder = winner
        .json
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::to_string);
    item.changed_at = Some(winner.modified);
    Some(item)
}

fn describe(plan: &Plan, steps: &[&Step], report: &mut Report) {
    let mut counts: BTreeMap<(&str, &str, &str), (Kind, usize)> = BTreeMap::new();
    for step in steps {
        counts
            .entry((step.kind.word(), step.action.verb(), step.account.as_str()))
            .or_insert((step.kind, 0))
            .1 += 1;
    }
    for ((_, verb, account), (kind, count)) in counts {
        report.applied.push(format!(
            "{verb} {} ({}) -> {}",
            kind.counted(count),
            plan.name,
            short(account)
        ));
    }
}

/// Apply `plan`: every addition and update that does not have to wait, and the removals when
/// `remove` says the user agreed. Remembers what each account lists now, and logs every
/// change under `source`: `manual` or `watch`.
pub fn execute(rt: &Runtime, plan: &Plan, remove: bool, source: &str) -> Result<Report> {
    Ok(carry_out(rt, plan, remove, source)?.0)
}

/// [`execute`], and next to the report what it says about the write of the environments, for
/// the watcher's log.
fn carry_out(
    rt: &Runtime,
    plan: &Plan,
    remove: bool,
    source: &str,
) -> Result<(Report, Vec<String>)> {
    let mut report = Report::default();
    // The plan can be older than this moment (someone answered a question in between), and the
    // desktop app may hold a list now that it did not hold then: it was opened, or switched
    // to another account or organization. A change to that list waits too.
    // An environment change is refused by the write itself when the app has started since.
    let mut app = AppState::read(rt)?;
    let cause = |step: &Step| step.cause.or_else(|| app.blocks(step));
    let waits = |step: &Step| step.waits || cause(step).is_some();
    let mut run: Vec<&Step> = plan.steps.iter().filter(|step| !waits(step)).collect();
    if remove {
        run.extend(plan.removals.iter().filter(|step| !waits(step)));
    }
    describe(plan, &run, &mut report);
    let held_back = |reason: WaitReason| {
        plan.steps
            .iter()
            .chain(&plan.removals)
            .filter(|step| step.kind != Kind::Environment && cause(step) == Some(reason))
            .count()
    };
    let waiting = held_back(WaitReason::AppOpen);
    if waiting > 0 && app.open && app.signed_in.is_none() {
        report.warnings.push(format!(
            "{}: the desktop app is open and its settings do not say which account it is signed in with, so every list counts as in use; sync again in a moment, or quit the app",
            ui::plural(waiting, "change waits", "changes wait")
        ));
    } else if waiting > 0 && app.organization().is_some() {
        report.warnings.push(format!(
            "{} for the organization the desktop app is open with; quit the app or switch it to another organization, and sync again",
            ui::plural(waiting, "change waits", "changes wait")
        ));
    } else if waiting > 0 {
        report.warnings.push(format!(
            "{} for the account the desktop app is open with; quit the app and sync again",
            ui::plural(waiting, "change waits", "changes wait")
        ));
    }
    let kept = held_back(WaitReason::ChatHeld);
    if kept > 0 {
        report.warnings.push(format!(
            "{}: the desktop app still holds {} from an organization it left, and would write its own copy back; quit the app, or switch it back to that organization and away again, and sync again",
            ui::plural(kept, "change waits", "changes wait"),
            if kept == 1 { "that chat" } else { "those chats" }
        ));
    }
    let unsure = held_back(WaitReason::LogIncomplete);
    if unsure > 0 {
        report.warnings.push(format!(
            "{}: the log of the desktop app does not go back to when the app started, so chatkeep cannot tell which chats the app still holds from lists it left; quit the app once and sync again",
            ui::plural(unsure, "change waits", "changes wait")
        ));
    }
    // Environments wait for the app as a whole, whichever account it is open with.
    let saved_waiting = plan
        .steps
        .iter()
        .chain(plan.removals.iter().filter(|_| remove))
        .filter(|step| step.kind == Kind::Environment && step.waits)
        .count();
    report
        .warnings
        .extend(environments::wait_warning(saved_waiting));
    for (kind, was, were) in [
        (Kind::Chat, "chat was", "chats were"),
        (Kind::Task, "scheduled task was", "scheduled tasks were"),
        (Kind::Environment, "environment was", "environments were"),
    ] {
        let pending: BTreeSet<&str> = plan
            .removals
            .iter()
            .filter(|step| step.kind == kind && (!remove || step.waits))
            .map(|step| step.chat.as_str())
            .collect();
        if !pending.is_empty() && !remove {
            report.warnings.push(format!(
                "{} deleted in one account and still listed in another; decide with chatkeep claude sync decide {}, or in the Chatkeep app",
                ui::plural(pending.len(), was, were),
                plan.name
            ));
        }
    }
    report
        .warnings
        .extend(differ_warning(&plan.name, plan.conflicts.len()));
    report.warnings.extend(plan.task_notes.iter().cloned());
    report.warnings.extend(plan.task_refused.values().cloned());
    report
        .warnings
        .extend(plan.environment_notes.iter().cloned());
    if plan.without_transcript > 0 {
        report.warnings.push(format!(
            "skipped {}: no transcript on this machine, so there is nothing to open",
            ui::plural(plan.without_transcript, "chat", "chats")
        ));
    }
    if rt.dry_run {
        let (would, failed) = rehearse_environments(rt, plan.environments_seen.as_ref(), &run);
        if would.len() < run.len() {
            report.applied.clear();
            describe(plan, &would, &mut report);
        }
        report.warnings.extend(failed.iter().cloned());
        return Ok((report, failed));
    }
    let wrote = write_steps(
        rt,
        &plan.name,
        plan.environments_seen.as_ref(),
        &run,
        source,
    )?;
    if wrote.done.len() < run.len() {
        report.applied.clear();
        describe(plan, &wrote.done, &mut report);
    }
    report.warnings.extend(wrote.warnings);
    app.remember(rt, &plan.listings, &wrote.done);
    report.warnings.extend(remember(rt, plan)?);
    Ok((report, wrote.environments))
}

/// How the log names what a line is about: nothing for a chat, as before tasks were synced.
fn log_kind(kind: Kind) -> String {
    match kind {
        Kind::Chat => String::new(),
        Kind::Task | Kind::Environment => kind.word().to_string(),
    }
}

/// What a dry run does with the environment changes of `run`: the write of the app's storage
/// runs every check and changes nothing. Returns the steps of `run` that would be made, and
/// why the environments among them would not.
fn rehearse_environments<'a>(
    rt: &Runtime,
    seen: Option<&environments::Seen>,
    run: &[&'a Step],
) -> (Vec<&'a Step>, Vec<String>) {
    let saved: Vec<&Step> = run
        .iter()
        .copied()
        .filter(|step| step.kind == Kind::Environment)
        .collect();
    let wrote = environments::write(rt, seen, &saved);
    if wrote.done.len() == saved.len() {
        return (run.to_vec(), wrote.warnings);
    }
    let rest = run
        .iter()
        .copied()
        .filter(|step| step.kind != Kind::Environment)
        .collect();
    (rest, wrote.warnings)
}

/// What became of the changes of one run.
struct Written<'a> {
    /// The changes that were made.
    done: Vec<&'a Step>,
    /// Why a task list or the environments were not changed.
    warnings: Vec<String>,
    /// The part of `warnings` that is about the environments.
    environments: Vec<String>,
}

/// Make the list changes of `run`, and log each one made under `source`. The chats go in one
/// journal entry, each task list in its own, and the environments of every account in one
/// write of the app's storage, which keeps its own backup. `seen` is what the plan of the
/// environment changes was made from.
fn write_steps<'a>(
    rt: &Runtime,
    name: &str,
    seen: Option<&environments::Seen>,
    run: &[&'a Step],
    source: &str,
) -> Result<Written<'a>> {
    let mut warnings = Vec::new();
    let chats: Vec<&Step> = run
        .iter()
        .copied()
        .filter(|step| step.kind == Kind::Chat)
        .collect();
    if !chats.is_empty() {
        write_chats(rt, &chats)?;
    }
    // Each task list on its own, after the chats: one that cannot be written stays as it was,
    // and leaves the chats and the other lists as they are.
    let mut written = chats;
    let mut lists: BTreeMap<&Path, Vec<&Step>> = BTreeMap::new();
    for step in run.iter().copied().filter(|step| step.kind == Kind::Task) {
        lists.entry(step.dest.as_path()).or_default().push(step);
    }
    for steps in lists.into_values() {
        let mut outcome = None;
        let wrote = in_journal(rt, "claude-sync-tasks", |journal| {
            outcome = Some(tasks::write(journal, &steps)?);
            Ok(())
        });
        match (wrote, outcome) {
            (Ok(()), Some((done, left))) => {
                written.extend(done);
                warnings.extend(left);
            }
            (Ok(()), None) => {}
            // The whole error: what went wrong, and what became of the list.
            (Err(err), _) => warnings.push(format!(
                "scheduled tasks of {} were not changed: {err:#}",
                short(&steps[0].account)
            )),
        }
    }
    // The environments last: when their write fails, the chats and tasks above stay written.
    let saved: Vec<&Step> = run
        .iter()
        .copied()
        .filter(|step| step.kind == Kind::Environment)
        .collect();
    let wrote = environments::write(rt, seen, &saved);
    written.extend(wrote.done);
    warnings.extend(wrote.warnings.iter().cloned());
    log_steps(rt, name, &written, source);
    Ok(Written {
        done: written,
        warnings,
        environments: wrote.warnings,
    })
}

/// Make the chat list changes of `run` in one journal entry.
fn write_chats(rt: &Runtime, run: &[&Step]) -> Result<()> {
    in_journal(rt, "claude-sync", |journal| {
        for step in run {
            match (&step.action, &step.content) {
                (Action::Remove, _) => journal.stash(&step.dest)?,
                (action, Some((text, modified))) => {
                    if *action == Action::Add {
                        journal.created(&step.dest)?;
                    } else {
                        journal.save(&step.dest)?;
                    }
                    let permissions = fs::metadata(&step.dest).ok().map(|meta| meta.permissions());
                    write_atomic(&step.dest, text.as_bytes())?;
                    if let Some(permissions) = permissions {
                        fs::set_permissions(&step.dest, permissions)?;
                    }
                    // The copy is as old as the entry it came from, so the next sync
                    // does not mistake it for a newer change.
                    fs::File::options()
                        .write(true)
                        .open(&step.dest)
                        .and_then(|file| file.set_modified(*modified))
                        .with_context(|| {
                            format!("failed to set the time of {}", step.dest.display())
                        })?;
                }
                (_, None) => {}
            }
        }
        Ok(())
    })
}

/// Log each change of `run` under `source`.
fn log_steps(rt: &Runtime, name: &str, run: &[&Step], source: &str) {
    if run.is_empty() {
        return;
    }
    let at = chrono::Utc::now().to_rfc3339();
    let entries: Vec<LogEntry> = run
        .iter()
        .map(|step| LogEntry {
            at: at.clone(),
            profile: name.to_string(),
            action: step.action.verb().to_string(),
            chat: step.chat.clone(),
            title: step.title.clone(),
            account: step.account.clone(),
            kind: log_kind(step.kind),
            source: source.to_string(),
            changed: step.changed.clone(),
            times: 1,
        })
        .collect();
    // The changes are made; a log that cannot be written must not undo them.
    if let Err(err) = append_log(&rt.layout.chatkeep_home, &entries) {
        ui::warn(&format!("the sync log was not written: {err:#}"));
    }
}

/// Carry out what the user decided for chats that one account deleted and another still
/// lists. Each of `choices` names a waiting chat by its id or the start of it. A removal for
/// the account the desktop app is open with waits, as in a sync.
pub fn decide(rt: &Runtime, name: &str, choices: &[(String, Choice)]) -> Result<Report> {
    decide_with(rt, name, choices, &[])
}

/// What the user picked for one environment whose accounts hold different versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    /// The version at this place among the versions of the environment.
    Use(usize),
    Apart,
}

/// The accounts that still list `chat`, one line each: an environment account under its
/// first member, as its members share one list.
fn per_account(chat: &Pending) -> Vec<&String> {
    if chat.kind != Kind::Environment {
        return chat.listed_in.iter().collect();
    }
    let mut found: Vec<&String> = Vec::new();
    for member in &chat.listed_in {
        if !found.iter().any(|known| short(known) == short(member)) {
            found.push(member);
        }
    }
    found
}

/// The one of `items` that `spec` names: its key, or with [`Matching::Start`] the start of it.
fn named<'a, T>(
    items: &'a [T],
    key: impl Fn(&T) -> &str,
    spec: &str,
    matching: Matching,
) -> std::result::Result<&'a T, usize> {
    let exact: Vec<&T> = items.iter().filter(|item| key(item) == spec).collect();
    let matches = if exact.is_empty() && !spec.is_empty() && matching == Matching::Start {
        items
            .iter()
            .filter(|item| key(item).starts_with(spec))
            .collect()
    } else {
        exact
    };
    match matches.as_slice() {
        [found] => Ok(*found),
        _ => Err(matches.len()),
    }
}

/// [`decide`], plus what the user decided for environments whose accounts hold different
/// versions. Each of `resolutions` names such an environment by its key (`env:NAME`) or the
/// start of it. Keeping the versions apart works at once; a version picked while the desktop
/// app is open waits, as every change to the environments does.
pub fn decide_with(
    rt: &Runtime,
    name: &str,
    choices: &[(String, Choice)],
    resolutions: &[(String, Resolution)],
) -> Result<Report> {
    decide_matching(rt, name, choices, resolutions, Matching::Start, &[])
}

/// [`decide_with`], finding what each choice and resolution names as `matching` says. Any
/// of them that names nothing is an error before anything changes.
///
/// Each of `expected` is a conflict key (found as `matching` says) with the
/// [`Conflict::fingerprint`] it had when it was shown. Before anything else, every one of
/// them must still be a conflict with that fingerprint; otherwise the whole run is refused
/// with the reason `conflict_changed` and nothing changes.
pub fn decide_matching(
    rt: &Runtime,
    name: &str,
    choices: &[(String, Choice)],
    resolutions: &[(String, Resolution)],
    matching: Matching,
    expected: &[(String, String)],
) -> Result<Report> {
    let home = &rt.layout.chatkeep_home;
    let config = load(home)?;
    let profile = selected(&config, Some(name))?.remove(0).1;
    let mut before = plan(rt, name, &profile)?;
    let see_pending = || format!("Run chatkeep claude sync pending {name} to see what waits.");
    let changed = |what: &str| {
        ui::reasoned(
            "conflict_changed",
            format!("{what} changed since it was shown. Look at it again before you choose."),
        )
    };
    // The conflicts `expected` names; only their fingerprints are worked out.
    let mut named_keys: Vec<Option<String>> = Vec::new();
    for (spec, _) in expected {
        match named(
            &before.conflicts,
            |conflict| conflict.key.as_str(),
            spec,
            matching,
        ) {
            Ok(found) => named_keys.push(Some(found.key.clone())),
            Err(0) => named_keys.push(None),
            Err(_) => {
                return Err(ui::hinted(
                    format!(
                        "{spec:?} is the start of more than one environment that differs in profile {name}"
                    ),
                    see_pending(),
                ));
            }
        }
    }
    let keys: BTreeSet<String> = named_keys.iter().flatten().cloned().collect();
    if !keys.is_empty() {
        before.examine(Some(&keys));
    }
    // The titles of those conflicts, found as they were shown.
    let mut held: Vec<String> = Vec::new();
    for ((spec, fingerprint), key) in expected.iter().zip(&named_keys) {
        let Some(found) = key.as_ref().and_then(|key| {
            before
                .conflicts
                .iter()
                .find(|conflict| conflict.key == *key)
        }) else {
            return Err(changed(spec));
        };
        if found.fingerprint != *fingerprint {
            return Err(changed(&found.title));
        }
        held.push(found.title.clone());
    }
    let before = before;
    let decision = resolve(&before, name, choices, resolutions, matching)?;
    let (updated, unrecorded) = decided_records(&before, &decision);
    // What is written comes from a second read: the one above found the conflicts as shown.
    let after = plan(rt, name, &updated)?;
    // The checked fingerprints are of the first read. When the second read makes the same
    // decision do anything else, or be refused for another reason, they do not hold for what
    // is written. What the app holds now does not change what is done to the environments
    // (their write checks for the app itself), so this is asked first.
    if let Some(title) = held.first() {
        let outcome = |after: Plan| {
            let worked = work_out(
                &before,
                after,
                updated.clone(),
                &unrecorded,
                &decision,
                &|_| None,
            );
            outcome_of(&worked, &before)
        };
        if outcome(before.environments_only(&updated)) != outcome(after.clone())
            || after.environments_seen != before.environments_seen
        {
            return Err(changed(title));
        }
    }
    // The app may have opened a list, or switched, since the plans were made: what it holds
    // now waits too, as in a sync.
    let mut app = AppState::read(rt)?;
    let decided = work_out(
        &before,
        after,
        updated,
        &unrecorded,
        &decision,
        &|step: &Step| app.blocks(step),
    )?;
    let Decided {
        after,
        mut updated,
        run,
        mut report,
        described,
        apart,
        ..
    } = decided;
    let run: Vec<&Step> = run.iter().collect();
    let seen = after.environments_seen.as_ref();
    if rt.dry_run {
        let (would, failed) = rehearse_environments(rt, seen, &run);
        if would.len() < run.len() {
            let keeps = report.applied.split_off(described);
            report.applied.clear();
            describe(&before, &would, &mut report);
            report.applied.extend(keeps);
        }
        report.warnings.extend(failed);
        return Ok(report);
    }

    let wrote = write_steps(rt, name, seen, &run, "manual")?;
    app.remember(rt, &before.listings, &wrote.done);
    if wrote.done.len() < run.len() {
        let keeps = report.applied.split_off(described);
        report.applied.clear();
        describe(&before, &wrote.done, &mut report);
        report.applied.extend(keeps);
    }
    report.warnings.extend(wrote.warnings);
    updated.environments = finished_records(&after, &updated.environments, &wrote.done, &apart);
    let at = chrono::Utc::now().to_rfc3339();
    let keep = |chat: &str, title: &str, account: &str, kind: Kind| LogEntry {
        at: at.clone(),
        profile: name.to_string(),
        action: "keep".to_string(),
        chat: chat.to_string(),
        title: title.to_string(),
        account: account.to_string(),
        kind: log_kind(kind),
        source: "manual".to_string(),
        changed: Vec::new(),
        times: 1,
    };
    let pending = before.pending();
    let mut entries: Vec<LogEntry> = pending
        .iter()
        .filter(|chat| decision.wants(&chat.chat, Choice::Keep))
        .flat_map(|chat| {
            per_account(chat)
                .into_iter()
                .map(|account| keep(&chat.chat, &chat.title, account, chat.kind))
        })
        .collect();
    // Keeping versions apart: one line per account, under its first member.
    for conflict in &apart {
        for version in &conflict.versions {
            for id in &version.ids {
                if let Some(member) = version.accounts.iter().find(|member| short(member) == id) {
                    entries.push(keep(
                        &conflict.key,
                        &conflict.title,
                        member,
                        Kind::Environment,
                    ));
                }
            }
        }
    }
    if !entries.is_empty()
        && let Err(err) = append_log(home, &entries)
    {
        ui::warn(&format!("the sync log was not written: {err:#}"));
    }
    let mut config = load(home)?;
    if let Some(stored) = config.profiles.get_mut(name) {
        stored.known = updated.known.clone();
        stored.kept = updated.kept.clone();
        // A picked version is not stored: once written, the accounts agree on it. What the
        // watcher noted stays as it recorded it.
        if stored.environment_records_error.is_none() {
            stored.environments = Environments {
                chosen: BTreeMap::new(),
                noted: std::mem::take(&mut stored.environments.noted),
                ..updated.environments.clone()
            };
        }
        report.warnings.extend(save_all(home, &config)?);
    }
    if let Some(warning) = remember(rt, &after)?
        && !report.warnings.contains(&warning)
    {
        report.warnings.push(warning);
    }
    Ok(report)
}

/// What the user decided, found in the plan that showed what waits.
#[derive(Debug, Clone, Default)]
struct Decision {
    /// Per chat, scheduled task or environment that waits for a decision: what to do.
    chosen: BTreeMap<String, Choice>,
    /// Per environment whose accounts hold different versions: what to do.
    picked: BTreeMap<String, Picked>,
}

impl Decision {
    fn wants(&self, chat: &str, choice: Choice) -> bool {
        self.chosen.get(chat) == Some(&choice)
    }

    fn uses(&self, chat: &str) -> bool {
        matches!(self.picked.get(chat), Some(Picked::Use(_)))
    }
}

/// Find what `choices` and `resolutions` name among what `before` says waits.
fn resolve(
    before: &Plan,
    name: &str,
    choices: &[(String, Choice)],
    resolutions: &[(String, Resolution)],
    matching: Matching,
) -> Result<Decision> {
    let pending = before.pending();
    let see_pending = || format!("Run chatkeep claude sync pending {name} to see what waits.");
    let mut decision = Decision::default();
    for (spec, choice) in choices {
        let found = named(&pending, |chat| chat.chat.as_str(), spec, matching).map_err(|matches| {
            ui::hinted(
                if matches == 0 {
                    format!(
                        "no chat, scheduled task or environment {spec:?} waits for a decision in profile {name}"
                    )
                } else {
                    format!(
                        "{spec:?} is the start of more than one chat, scheduled task or environment that waits in profile {name}"
                    )
                },
                see_pending(),
            )
        })?;
        match decision.chosen.insert(found.chat.clone(), *choice) {
            Some(earlier) if earlier != *choice => {
                bail!("{} got two different decisions", found.chat)
            }
            _ => {}
        }
    }
    for (spec, resolution) in resolutions {
        let found =
            named(&before.conflicts, |conflict| conflict.key.as_str(), spec, matching).map_err(|matches| {
                ui::hinted(
                    if matches == 0 {
                        format!(
                            "no environment {spec:?} differs between the accounts of profile {name}"
                        )
                    } else {
                        format!(
                            "{spec:?} is the start of more than one environment that differs in profile {name}"
                        )
                    },
                    see_pending(),
                )
            })?;
        let choice = match resolution {
            Resolution::Use(account) => Picked::Use(found.version_of(account, matching)?),
            Resolution::KeepApart => Picked::Apart,
        };
        // Removing it everywhere leaves no version to pick or keep apart.
        if decision.chosen.get(&found.key) == Some(&Choice::Remove) {
            bail!("environment {} got two different decisions", found.key);
        }
        match decision.picked.insert(found.key.clone(), choice) {
            Some(earlier) if earlier != choice => {
                bail!("environment {} got two different decisions", found.key)
            }
            _ => {}
        }
    }
    Ok(decision)
}

/// What a put back takes off the record of an account that deleted an environment: the
/// account, the environment, and the id its preset had there.
type Unrecorded = Vec<(String, String, String)>;

/// The profile as `decision` leaves its records, before anything is written: what is kept,
/// put back, picked or kept apart.
fn decided_records(before: &Plan, decision: &Decision) -> (Profile, Unrecorded) {
    let mut updated = before.profile.clone();
    let mut unrecorded: Unrecorded = Vec::new();
    for chat in &before.pending() {
        if chat.kind == Kind::Environment {
            let ids = environments::ids(&chat.deleted_in);
            if decision.wants(&chat.chat, Choice::Keep) {
                updated
                    .environments
                    .kept
                    .entry(chat.chat.clone())
                    .or_default()
                    .extend(ids.iter().cloned());
            }
            if decision.wants(&chat.chat, Choice::Restore) {
                for id in ids {
                    let old = updated
                        .environments
                        .known
                        .get_mut(&id)
                        .and_then(|keys| keys.remove(&chat.chat));
                    if let Some(old) = old {
                        unrecorded.push((id, chat.chat.clone(), old));
                    }
                }
            }
            continue;
        }
        if decision.wants(&chat.chat, Choice::Keep) {
            updated
                .kept
                .entry(chat.chat.clone())
                .or_default()
                .extend(chat.deleted_in.iter().cloned());
        }
        if decision.wants(&chat.chat, Choice::Restore) {
            for account in &chat.deleted_in {
                if let Some(keys) = updated.known.get_mut(account) {
                    keys.remove(&chat.chat);
                }
            }
        }
    }
    for conflict in &before.conflicts {
        match decision.picked.get(&conflict.key) {
            Some(Picked::Apart) => {
                let versions = conflict
                    .versions
                    .iter()
                    .flat_map(|version| {
                        version
                            .ids
                            .iter()
                            .map(|id| (id.clone(), version.shared.clone()))
                    })
                    .collect();
                updated
                    .environments
                    .apart
                    .insert(conflict.key.clone(), versions);
            }
            Some(Picked::Use(at)) => {
                updated
                    .environments
                    .chosen
                    .insert(conflict.key.clone(), conflict.versions[*at].preset.clone());
            }
            None => {}
        }
    }
    (updated, unrecorded)
}

/// Everything a decision does, worked out from the plan that showed what waits (`before`)
/// and the plan made with the records it leaves (`after`). Nothing is written.
struct Decided {
    after: Plan,
    updated: Profile,
    /// The changes to make now.
    run: Vec<Step>,
    report: Report,
    /// How many lines of `report.applied` describe `run`.
    described: usize,
    /// The conflicts whose versions are kept apart.
    apart: Vec<Conflict>,
    /// The warnings about the environments, also in `report.warnings`, apart from the lines
    /// about other environments a picked one changes along.
    environment_warnings: Vec<String>,
}

/// What `decision` does: one way to work it out, for a real run and for the fingerprint of a
/// conflict alike. `blocks` says why a step cannot be carried out now.
fn work_out(
    before: &Plan,
    mut after: Plan,
    mut updated: Profile,
    unrecorded: &Unrecorded,
    decision: &Decision,
    blocks: &dyn Fn(&Step) -> Option<WaitReason>,
) -> Result<Decided> {
    let name = before.name.as_str();
    let pending = before.pending();
    let wants = |chat: &str, choice: Choice| decision.wants(chat, choice);
    if let Some(clash) = &after.environment_clash {
        bail!("{clash}");
    }
    // A chat without a transcript here cannot be listed again. A scheduled task cannot be
    // listed where the desktop app holds the task list, nor as a copy the app would not
    // take. An environment cannot be put back while its accounts hold different versions, or
    // while the app is open. Each of them keeps waiting.
    let mut stuck: BTreeMap<&str, usize> = BTreeMap::new();
    let mut refused: Vec<String> = Vec::new();
    let mut versions_differ = 0usize;
    let mut app_open = 0usize;
    let mut held_back = 0usize;
    for chat in &pending {
        let adds: Vec<&Step> = after
            .steps
            .iter()
            .filter(|step| step.action == Action::Add && step.chat == chat.chat)
            .collect();
        let restorable = adds.iter().any(|step| !step.waits);
        if !wants(&chat.chat, Choice::Restore) || restorable {
            continue;
        }
        if chat.kind == Kind::Environment {
            let differ = after
                .conflicts
                .iter()
                .any(|conflict| conflict.key == chat.chat)
                || updated.environments.apart.contains_key(&chat.chat);
            match (differ, adds.is_empty()) {
                (true, _) => versions_differ += 1,
                (false, false) => app_open += 1,
                (false, true) => held_back += 1,
            }
            for (id, key, old) in unrecorded.iter().filter(|(_, key, _)| *key == chat.chat) {
                updated
                    .environments
                    .known
                    .entry(id.clone())
                    .or_default()
                    .insert(key.clone(), old.clone());
            }
            continue;
        }
        match after.task_refused.get(&chat.chat) {
            Some(why) if adds.is_empty() => refused.push(why.clone()),
            _ => *stuck.entry(chat.kind.word()).or_default() += 1,
        }
        for account in &chat.deleted_in {
            updated
                .known
                .entry(account.clone())
                .or_default()
                .insert(chat.chat.clone());
        }
    }
    after.profile = updated.clone();

    let free = |step: &Step| !step.waits && blocks(step).is_none();
    let mut run: Vec<&Step> = before
        .removals
        .iter()
        .filter(|step| free(step) && wants(&step.chat, Choice::Remove))
        .collect();
    // A picked version goes to every account that lists the environment, and to the ones
    // that never had it. With it go the changes it makes to other environments in the same
    // folder of such an account.
    run.extend(after.steps.iter().filter(|step| {
        free(step)
            && ((step.action == Action::Add && wants(&step.chat, Choice::Restore))
                || (step.kind == Kind::Environment
                    && (decision.uses(&step.chat) || after.along(step).is_some())))
    }));
    let mut report = Report::default();
    describe(before, &run, &mut report);
    let described = report.applied.len();
    let mut keeps: BTreeMap<(&str, &str), (Kind, usize)> = BTreeMap::new();
    for chat in pending
        .iter()
        .filter(|chat| wants(&chat.chat, Choice::Keep))
    {
        for account in per_account(chat) {
            keeps
                .entry((chat.kind.word(), account.as_str()))
                .or_insert((chat.kind, 0))
                .1 += 1;
        }
    }
    for ((_, account), (kind, count)) in &keeps {
        report.applied.push(format!(
            "keep {} ({name}) in {}",
            kind.counted(*count),
            short(account)
        ));
    }
    let apart: Vec<Conflict> = before
        .conflicts
        .iter()
        .filter(|conflict| decision.picked.get(&conflict.key) == Some(&Picked::Apart))
        .cloned()
        .collect();
    if !apart.is_empty() {
        report.applied.push(format!(
            "keep {} apart ({name}): every account keeps its own version",
            Kind::Environment.counted(apart.len())
        ));
    }
    // What the app holds, in the words that are true now: one organization when its log
    // says which, else the whole account.
    let (holder, release) = if after.account_unknown {
        (
            "the desktop app, whose settings do not say which account it is signed in with",
            "try again in a moment, or quit the app,",
        )
    } else if after.organization_known {
        (
            "the organization the desktop app is open with",
            "quit the app or switch it to another organization",
        )
    } else {
        ("the account the desktop app is open with", "quit the app")
    };
    let (task_holder, task_release, task_freed) = if after.tasks_organization_known {
        (
            "the organization the desktop app is open with",
            "quit the app or switch it to another organization",
            "the app is quit or switched to another organization",
        )
    } else {
        (
            "the account the desktop app is open with",
            "quit the app",
            "the app is quit",
        )
    };
    // A task that is put back, but not yet for the list the desktop app holds.
    let later = pending
        .iter()
        .filter(|chat| {
            chat.kind != Kind::Environment
                && wants(&chat.chat, Choice::Restore)
                && after
                    .steps
                    .iter()
                    .any(|step| step.chat == chat.chat && step.action == Action::Add && step.waits)
                && run.iter().any(|step| step.chat == chat.chat)
        })
        .count();
    if later > 0 {
        report.warnings.push(format!(
            "{} put back for {task_holder} once {task_freed} and a sync runs",
            ui::plural(later, "scheduled task is", "scheduled tasks are")
        ));
    }
    let waiting = |saved: bool| {
        pending
            .iter()
            .filter(|chat| {
                (chat.kind == Kind::Environment) == saved
                    && chat.remove_waits
                    && wants(&chat.chat, Choice::Remove)
            })
            .count()
    };
    // A removal waits for the list the app holds, or for a chat the app kept from a list it
    // left. Tasks follow the task list, which the app may hold for the whole account still.
    let removal_waits = |chat: &&Pending, reason: WaitReason, kind: Kind| {
        chat.kind == kind
            && wants(&chat.chat, Choice::Remove)
            && before.removals.iter().any(|step| {
                step.chat == chat.chat && step.cause.or_else(|| blocks(step)) == Some(reason)
            })
    };
    let count = |reason: WaitReason, kind: Kind| {
        pending
            .iter()
            .filter(|chat| removal_waits(chat, reason, kind))
            .count()
    };
    let chats_held = count(WaitReason::AppOpen, Kind::Chat);
    let chats_kept = count(WaitReason::ChatHeld, Kind::Chat);
    let chats_unsure = count(WaitReason::LogIncomplete, Kind::Chat);
    let tasks_held = count(WaitReason::AppOpen, Kind::Task);
    if chats_held > 0 {
        report.warnings.push(format!(
            "{} for {holder}; {release} and decide again",
            ui::plural(chats_held, "removal waits", "removals wait")
        ));
    }
    if chats_kept > 0 {
        report.warnings.push(format!(
            "{}: the desktop app still holds {} from an organization it left, and would write its own copy back; quit the app, or switch it back to that organization and away again, and decide again",
            ui::plural(chats_kept, "removal waits", "removals wait"),
            if chats_kept == 1 { "that chat" } else { "those chats" }
        ));
    }
    if chats_unsure > 0 {
        report.warnings.push(format!(
            "{}: the log of the desktop app does not go back to when the app started, so chatkeep cannot tell which chats the app still holds from lists it left; quit the app once and decide again",
            ui::plural(chats_unsure, "removal waits", "removals wait")
        ));
    }
    if tasks_held > 0 {
        report.warnings.push(format!(
            "{} for {task_holder}; {task_release} and decide again",
            ui::plural(
                tasks_held,
                "removal of a scheduled task waits",
                "removals of scheduled tasks wait"
            )
        ));
    }
    let mut environment_warnings: Vec<String> = Vec::new();
    if waiting(true) > 0 {
        environment_warnings.push(format!(
            "{} until the Claude app is quit; quit the app and decide again",
            ui::plural(
                waiting(true),
                "environment removal waits",
                "environment removals wait"
            )
        ));
    }
    let versions_waiting = decision
        .picked
        .iter()
        .filter(|(key, choice)| {
            matches!(choice, Picked::Use(_))
                && after
                    .steps
                    .iter()
                    .any(|step| step.kind == Kind::Environment && step.chat == **key && step.waits)
        })
        .count();
    if versions_waiting > 0 {
        environment_warnings.push(format!(
            "{} until the Claude app is quit; quit the app and decide again",
            ui::plural(
                versions_waiting,
                "chosen environment version waits",
                "chosen environment versions wait"
            )
        ));
    }
    report.warnings.extend(environment_warnings.iter().cloned());
    if let Some(count) = stuck.get(Kind::Chat.word()) {
        report.warnings.push(format!(
            "{} cannot be put back: no transcript on this machine",
            ui::plural(*count, "chat", "chats")
        ));
    }
    if let Some(count) = stuck.get(Kind::Task.word()) {
        report.warnings.push(format!(
            "{} cannot be put back while the desktop app holds the task list of {}; {task_release} and decide again",
            ui::plural(*count, "scheduled task", "scheduled tasks"),
            if after.tasks_organization_known {
                "that organization"
            } else {
                "that account"
            }
        ));
    }
    if !refused.is_empty() {
        report.warnings.push(format!(
            "{} cannot be put back: the desktop app would not take the copy that is left",
            ui::plural(refused.len(), "scheduled task", "scheduled tasks")
        ));
        report.warnings.extend(refused);
    }
    let mut later_warnings: Vec<String> = Vec::new();
    if versions_differ > 0 {
        later_warnings.push(format!(
            "{} cannot be put back until a version is chosen: the accounts that still list {} hold different versions; choose one with chatkeep claude sync decide {name} --use KEY=ACCOUNT, or in the Chatkeep app",
            ui::plural(versions_differ, "environment", "environments"),
            if versions_differ == 1 { "it" } else { "them" }
        ));
    }
    if app_open > 0 {
        later_warnings.push(format!(
            "{} cannot be put back while the Claude app is open; quit the app and decide again",
            ui::plural(app_open, "environment", "environments")
        ));
    }
    if held_back > 0 {
        later_warnings.push(format!(
            "{} cannot be put back right now; see why with chatkeep claude sync -n {name}",
            ui::plural(held_back, "environment", "environments")
        ));
    }
    environment_warnings.extend(later_warnings.iter().cloned());
    // Nobody asked for what a picked version does to its neighbours in the folder: say it.
    later_warnings.extend(
        run.iter()
            .filter_map(|step| Some(after.along(step)?.line.clone())),
    );
    report.warnings.extend(later_warnings);
    let run: Vec<Step> = run.into_iter().cloned().collect();
    Ok(Decided {
        after,
        updated,
        run,
        report,
        described,
        apart,
        environment_warnings,
    })
}

/// The records of the environments once the steps of `done` are written: an environment
/// that changed along with a picked one waits for a choice of its own from here on; one
/// whose versions are kept apart has had it.
fn finished_records(
    after: &Plan,
    records: &Environments,
    done: &[&Step],
    apart: &[Conflict],
) -> Environments {
    let mut records = records.clone();
    for step in done {
        if let Some(also) = after.along(step) {
            records
                .touched
                .insert(also.key.clone(), also.fields.clone());
        }
    }
    for conflict in apart {
        records.touched.remove(&conflict.key);
    }
    records
}

impl Decided {
    /// What this decision does to the environments, in a form that is equal exactly when
    /// it does the same: every write (account, change, the preset as the accounts have to
    /// agree on it), what it says about them, and every change to the records of the
    /// environments once all of it is written. What a write makes up for a new copy (its
    /// id and times) is left out, and lists whose order means nothing are in one order.
    fn environment_outcome(&self, before: &Plan) -> Value {
        let environment_run: Vec<&Step> = self
            .run
            .iter()
            .filter(|step| step.kind == Kind::Environment)
            .collect();
        let read = self.after.environments_read.as_deref();
        let writes: Vec<Value> = environment_run
            .iter()
            .map(|step| {
                let account = short(&step.account);
                // What an update or a removal replaces, as the plan read it: the environment,
                // and the folder values a write of it sets.
                let replaced = step.environment.as_ref().and_then(|preset| {
                    let id = preset.get("id").and_then(Value::as_str)?;
                    self.after.environments_seen.as_ref()?.replaced(account, id)
                });
                let folder = match step.action {
                    Action::Remove => None,
                    _ => step
                        .environment
                        .as_ref()
                        .and_then(|preset| read?.place_values_of(account, preset)),
                };
                json!({
                    "account": account,
                    "action": step.action.verb(),
                    "key": step.chat,
                    "title": step.title,
                    "preset": step.environment.as_ref().map(environments::agreed_form),
                    "replaces": replaced,
                    "replaces_folder_values": folder,
                    "changed": step.changed,
                })
            })
            .collect();
        let mut applied = Report::default();
        describe(before, &environment_run, &mut applied);
        if !self.apart.is_empty() {
            applied.applied.push(format!(
                "keep {} apart",
                Kind::Environment.counted(self.apart.len())
            ));
        }
        let records = finished_records(
            &self.after,
            &self.updated.environments,
            &environment_run,
            &self.apart,
        );
        let saved = |records: &Environments| {
            serde_json::to_value(Environments {
                chosen: BTreeMap::new(),
                noted: BTreeSet::new(),
                ..records.clone()
            })
            .unwrap_or(Value::Null)
        };
        outcome_value(OutcomeParts {
            writes,
            applied: applied.applied,
            warnings: self.environment_warnings.clone(),
            records: changes(&saved(&before.profile.environments), &saved(&records)),
            store: read.and_then(|read| read.refusal(&environment_run)),
        })
    }

    /// The names of the other environments this decision changes along with a picked one,
    /// as its writes would carry them out once nothing waits.
    fn along_names(&self) -> BTreeSet<String> {
        self.after
            .steps
            .iter()
            .filter(|step| step.kind == Kind::Environment)
            .filter_map(|step| Some(self.after.along(step)?.name.clone()))
            .collect()
    }
}

/// What a decision does to the environments, or that it is refused and why: what a
/// fingerprint holds per choice, and what `decide --expect` compares between its two reads.
fn outcome_of(worked: &Result<Decided>, before: &Plan) -> Value {
    match worked {
        Ok(decided) => decided.environment_outcome(before),
        Err(err) => json!({"refused": format!("{err:#}")}),
    }
}

/// The parts of what a decision does to the environments, see
/// [`Decided::environment_outcome`].
struct OutcomeParts {
    /// Every write: account, change, the environment written and what it replaces.
    writes: Vec<Value>,
    /// What the report says it applies.
    applied: Vec<String>,
    /// What the report warns about the environments, apart from the lines about other
    /// environments a picked one changes along: those are in `writes` (their own write, with
    /// the fields it changes) and in `records` (they wait for a choice of their own after).
    warnings: Vec<String>,
    /// Every change to the records of the environments.
    records: Value,
    /// Why the store would not take the writes, as the write would say it.
    store: Option<String>,
}

/// The parts as one value, equal exactly when every part is; lists whose order means nothing
/// in one order.
fn outcome_value(parts: OutcomeParts) -> Value {
    let lines = |lines: &[String]| {
        environments::in_any_order(&lines.iter().map(|line| json!(line)).collect::<Vec<_>>())
    };
    environments::canonical(&json!({
        "writes": environments::in_any_order(&parts.writes),
        "applied": lines(&parts.applied),
        "warnings": lines(&parts.warnings),
        "records": parts.records,
        "store": parts.store,
    }))
}

/// Every place where `old` and `new` differ, by its path, with the value it has in each.
fn changes(old: &Value, new: &Value) -> Value {
    let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
    leaves("", old, &mut before);
    leaves("", new, &mut after);
    let paths: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let mut found = serde_json::Map::new();
    for path in paths {
        let (was, is) = (before.get(path), after.get(path));
        if was != is {
            found.insert(path.clone(), json!([was, is]));
        }
    }
    Value::Object(found)
}

/// Every value in `value` that is no object, by its path of object fields.
fn leaves(path: &str, value: &Value, out: &mut BTreeMap<String, Value>) {
    match value {
        Value::Object(object) => {
            for (name, inner) in object {
                leaves(&format!("{path}/{}", name.replace('/', "~1")), inner, out);
            }
        }
        other => {
            out.insert(path.to_string(), other.clone());
        }
    }
}

/// Record what every account of the profile lists now. A chat an account deleted stays on
/// record for it while another account still lists that chat, so it is not added back.
fn remember(rt: &Runtime, plan: &Plan) -> Result<Option<String>> {
    let mut now: Vec<BTreeSet<String>> =
        read_lists(plan.listings.iter().map(|(_, dir)| dir.as_path()))?
            .entries
            .into_iter()
            .map(|found| found.into_keys().collect())
            .collect();
    // Scheduled tasks are on record as `task:ID`. An account whose task list cannot be read
    // keeps its task records exactly as they were: whether it lists a task or deleted it is
    // not known this time.
    let scheduled = tasks::listed(&plan.listings);
    let empty = BTreeSet::new();
    let mut unread: Vec<usize> = Vec::new();
    let mut carried: BTreeSet<&String> = BTreeSet::new();
    for (index, (account, _)) in plan.listings.iter().enumerate() {
        match scheduled.get(account) {
            Some(list) => now[index].extend(list.keys.iter().cloned()),
            None => {
                unread.push(index);
                let before = plan.profile.known.get(account).unwrap_or(&empty);
                carried.extend(before.iter().filter(|key| tasks::is_task(key)));
            }
        }
    }
    let mut listed: BTreeSet<&String> = now.iter().flatten().collect();
    listed.extend(carried.iter().copied());
    let mut known = BTreeMap::new();
    for (index, (account, _)) in plan.listings.iter().enumerate() {
        let mut keys = now[index].clone();
        // The app could not read this list at the last sync and can now: what it dropped from
        // the list leaves the record, so it goes back like to an account that never had it.
        // What the user chose to keep out of this account stays on record.
        let recovered = plan.profile.task_unreadable.contains(account)
            && scheduled.get(account).is_some_and(|list| !list.broken);
        let kept_out = |key: &String| {
            plan.profile
                .kept
                .get(key)
                .is_some_and(|accounts| accounts.contains(account))
        };
        if let Some(before) = plan.profile.known.get(account) {
            keys.extend(
                before
                    .iter()
                    .filter(|key| {
                        if unread.contains(&index) && tasks::is_task(key) {
                            return true;
                        }
                        listed.contains(key)
                            && !(recovered && tasks::is_task(key) && !kept_out(key))
                    })
                    .cloned(),
            );
        }
        known.insert(account.clone(), keys);
    }
    // Which lists the app could not read at this sync. One that cannot be read at all keeps
    // what was on record.
    let task_unreadable: BTreeSet<String> = plan
        .listings
        .iter()
        .filter(|(account, _)| match scheduled.get(account) {
            Some(list) => list.broken,
            None => plan.profile.task_unreadable.contains(account),
        })
        .map(|(account, _)| account.clone())
        .collect();
    let home = &rt.layout.chatkeep_home;
    let mut config = load(home)?;
    let Some(profile) = config.profiles.get_mut(&plan.name) else {
        return Ok(None);
    };
    // A kept chat no account lists anymore has nothing left to keep, and an account that
    // lists it again no longer counts as having deleted it.
    let kept: BTreeMap<String, BTreeSet<String>> = profile
        .kept
        .iter()
        .filter(|(chat, _)| listed.contains(chat))
        .filter_map(|(chat, accounts)| {
            let still: BTreeSet<String> = accounts
                .iter()
                .filter(|account| {
                    plan.listings
                        .iter()
                        .position(|(label, _)| label == *account)
                        .is_some_and(|index| {
                            // A task list that could not be read has not listed it again.
                            !now[index].contains(chat)
                                || (unread.contains(&index) && tasks::is_task(chat))
                        })
                })
                .cloned()
                .collect();
            (!still.is_empty()).then(|| (chat.clone(), still))
        })
        .collect();
    // What the accounts agree on now is what a later change is measured against, together with
    // the accounts that hold it. While they differ (a change waits for the app to quit), the
    // last agreement stands. So it does while an account that listed the task cannot be read:
    // its copy is not known, and once it can be read, a change made elsewhere in the meantime
    // has to stand out against it.
    let mut task_base = profile.task_base.clone();
    task_base.retain(|key, _| listed.contains(key));
    let mut task_agreed = profile.task_agreed.clone();
    task_agreed.retain(|key, _| task_base.contains_key(key));
    for (key, copies) in tasks::shared_now(&plan.listings) {
        if carried.contains(&key) {
            continue;
        }
        let mut held = copies.values();
        if let Some(first) = held.next()
            && held.all(|copy| copy == first)
        {
            task_base.insert(key.clone(), first.clone());
            task_agreed.insert(key, copies.keys().cloned().collect());
        }
    }
    // Environments are on record in their own form. Without a readable record of them they
    // were left alone, and so is the record.
    let saved = if profile.environment_records_error.is_none() {
        environments::remember(rt, &plan.listings, &profile.environments)
    } else {
        profile.environments.clone()
    };
    if profile.known != known
        || profile.kept != kept
        || profile.task_base != task_base
        || profile.task_agreed != task_agreed
        || profile.task_unreadable != task_unreadable
        || profile.environments != saved
    {
        profile.known = known;
        profile.kept = kept;
        profile.task_base = task_base;
        profile.task_agreed = task_agreed;
        profile.task_unreadable = task_unreadable;
        profile.environments = saved;
        return save_all(home, &config);
    }
    Ok(None)
}

/// Everything a change to which means a sync may have work: the list entries of every
/// account in a profile, the profiles themselves, the files of the store the desktop app
/// keeps its environments in, whether the desktop app is open, the account and the
/// organization it is open with (a change that waited for those can go once it switches),
/// and while that organization is known, the chats that run. The store itself is not read
/// here: its files' names, sizes and times tell whether it changed.
pub fn fingerprint(rt: &Runtime) -> Result<String> {
    Ok(fingerprint_and_app(rt)?.0)
}

/// What a look at the app alone says, as one line: whether it runs, its account, and the
/// organization it has open. The watcher compares it between two full looks.
fn app_line(open: bool, signed_in: Option<&str>, look: Option<&open::Look>) -> String {
    let organization = look.and_then(|look| look.organization.as_ref());
    format!(
        "app={open}\naccount={}\norganization={}\ntasks={}",
        signed_in.unwrap_or_default(),
        organization
            .map(|open| open.id.as_str())
            .unwrap_or_default(),
        organization.is_some_and(|open| open.tasks)
    )
}

/// The running app as the watcher keeps it between two full looks: its process, and what
/// [`app_line`] said about it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AppMark {
    pid: u32,
    line: String,
}

impl AppMark {
    /// Whether the app quit, or switched account or organization, since this was taken.
    /// This asks about one process and reads what the app added to its log and, when they
    /// changed, its settings: no process table, no chat list. When it cannot tell, nothing
    /// changed: the next full look will.
    fn moved(&self, rt: &Runtime) -> bool {
        let Ok(alive) = rt.processes.alive(self.pid) else {
            return false;
        };
        if !alive {
            return true;
        }
        let settings = open::settings(&rt.layout);
        let look = open::look(&rt.layout, &settings, &[self.pid]);
        app_line(true, settings.signed_in.as_deref(), look.as_ref()) != self.line
    }
}

/// [`fingerprint`], and the running app as the watcher keeps it.
fn fingerprint_and_app(rt: &Runtime) -> Result<(String, Option<AppMark>)> {
    let home = &rt.layout.chatkeep_home;
    let config = load(home)?;
    let all = accounts::listings(&rt.layout)?;
    let mut parts = vec![serde_json::to_string(
        &config
            .profiles
            .iter()
            .map(|(name, profile)| (name, &profile.accounts))
            .collect::<Vec<_>>(),
    )?];
    for profile in config.profiles.values() {
        for label in &profile.accounts {
            let Some(listing) = all.iter().find(|listing| &listing.label() == label) else {
                continue;
            };
            let files = list_stamps(&listing.dir);
            parts.push(format!("{label}={}", files.join(",")));
        }
    }
    parts.push(format!(
        "environments={}",
        super::environments::stamp(&rt.layout)
    ));
    let app = AppState::read(rt)?;
    // A change that waited for the organization the app had open can go once it switches.
    let line = app_line(app.open, app.signed_in.as_deref(), app.look.as_ref());
    parts.push(line.clone());
    // A chat that starts to run may be one the app keeps from a list it left: the next sync
    // has to see it run and remember that.
    let running: BTreeSet<&String> = app.running.keys().collect();
    parts.push(format!(
        "running={}",
        running.into_iter().cloned().collect::<Vec<_>>().join(",")
    ));
    let mark = app.pid.map(|pid| AppMark { pid, line });
    Ok((parts.join("\n"), mark))
}

/// How often the watcher looks at the app alone while changes wait for it. Quitting the app
/// and opening it again takes a few seconds, and the changes have to go in between.
const APP_LOOK: std::time::Duration = std::time::Duration::from_secs(1);

/// What the watcher remembers between two rounds.
#[derive(Debug, Default)]
pub struct Watcher {
    /// The [`fingerprint`] after the last round that ran.
    last: String,
    /// Changes waited for the desktop app at the last round that ran.
    waiting: bool,
    /// The running app at the last round.
    app: Option<AppMark>,
}

impl Watcher {
    /// One round: [`watch_round`], remembering whether changes wait for the app.
    pub fn round(&mut self, rt: &Runtime, only: Option<&str>) -> Result<Option<Report>> {
        let (done, app) = round(rt, only, &mut self.last)?;
        self.app = app;
        let Some((report, waiting)) = done else {
            return Ok(None);
        };
        self.waiting = waiting;
        Ok(Some(report))
    }

    /// Whether changes waited for the desktop app at the last round that ran.
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    /// Pause until the next round: `interval` long, in sleeps `sleep` makes. While changes
    /// wait for the app, the pause is cut in short sleeps with a look at the app alone after
    /// each, and ends as soon as the app quit or switched account or organization, so the
    /// changes are made right then. That look is cheap; the chat lists are only read again by
    /// the next round.
    pub fn idle(
        &self,
        rt: &Runtime,
        interval: std::time::Duration,
        mut sleep: impl FnMut(std::time::Duration),
    ) {
        let Some(app) = self.app.as_ref().filter(|_| self.waiting) else {
            sleep(interval);
            return;
        };
        let mut rest = interval;
        while !rest.is_zero() {
            let nap = rest.min(APP_LOOK);
            sleep(nap);
            rest -= nap;
            if app.moved(rt) {
                return;
            }
        }
    }
}

/// What a round did, with whether additions or updates wait for the app; and the running app.
type Round = (Option<(Report, bool)>, Option<AppMark>);

/// One round of the watcher: sync every profile when something changed since `last`.
/// Additions and updates only; removals always wait for a person, and so does an environment
/// whose accounts hold different versions. Returns what it did, or `None` when nothing
/// changed.
pub fn watch_round(rt: &Runtime, only: Option<&str>, last: &mut String) -> Result<Option<Report>> {
    Ok(round(rt, only, last)?.0.map(|(report, _)| report))
}

/// [`watch_round`], with next to the report whether additions or updates wait for the app,
/// and the running app as the watcher keeps it.
fn round(rt: &Runtime, only: Option<&str>, last: &mut String) -> Result<Round> {
    let (seen, app) = fingerprint_and_app(rt)?;
    if seen == *last {
        return Ok((None, app));
    }
    let config = load(&rt.layout.chatkeep_home)?;
    let mut report = Report::default();
    let mut waiting = false;
    for (name, profile) in selected(&config, only)? {
        let found = plan(rt, &name, &profile)?;
        waiting |= found.steps.iter().any(|step| step.waits);
        let (done, failed) = carry_out(rt, &found, false, "watch")?;
        note_environments(rt, &found, &failed)?;
        report.applied.extend(done.applied);
        report.warnings.extend(done.warnings);
    }
    // No one reads the watcher's terminal: what it says about scheduled tasks goes in the log,
    // where the same note again only counts up.
    for line in report
        .warnings
        .iter()
        .filter(|line| line.contains("scheduled task"))
    {
        if let Err(err) = log_note(&rt.layout.chatkeep_home, line) {
            ui::warn(&format!("the sync log was not written: {err:#}"));
        }
    }
    // The sync itself changed files; what counts as "last seen" is the state after it.
    let (seen, app) = fingerprint_and_app(rt)?;
    *last = seen;
    Ok((Some((report, waiting)), app))
}

/// What the watcher has to say about the environments of `plan`: per note, the state it
/// stands for, the environment it is about (or nothing), and its text. `failed` is what the
/// write of the environments said.
fn environment_notes(plan: &Plan, failed: &[String]) -> Vec<(String, String, String)> {
    let name = &plan.name;
    let mut notes: Vec<(String, String, String)> = plan
        .environment_notes
        .iter()
        .chain(failed)
        .map(|text| (format!("note:{text}"), String::new(), text.clone()))
        .collect();
    let waiting = plan
        .steps
        .iter()
        .filter(|step| step.kind == Kind::Environment && step.waits)
        .count();
    if let Some(text) = environments::wait_warning(waiting) {
        notes.push((format!("wait:{text}"), String::new(), text));
    }
    for conflict in &plan.conflicts {
        notes.push((
            format!("differs:{}", conflict.state()),
            conflict.key.clone(),
            format!(
                "environment {} differs between the accounts; choose a version with chatkeep claude sync decide {name}, or in the Chatkeep app",
                conflict.title
            ),
        ));
    }
    for chat in plan
        .pending()
        .iter()
        .filter(|chat| chat.kind == Kind::Environment)
    {
        notes.push((
            format!("deleted:{}:{}", chat.chat, chat.deleted_in.join(",")),
            chat.chat.clone(),
            format!(
                "environment {} was deleted in one account and is still listed in another; decide with chatkeep claude sync decide {name}, or in the Chatkeep app",
                chat.title
            ),
        ));
    }
    notes
}

/// Log what the watcher has to say about environments, each note once while its state lasts:
/// a conflict that stays the same is not logged again every round. Which states were logged
/// is on record with the environments; without a readable record nothing is noted.
fn note_environments(rt: &Runtime, plan: &Plan, failed: &[String]) -> Result<()> {
    if rt.dry_run {
        return Ok(());
    }
    let notes = environment_notes(plan, failed);
    let home = &rt.layout.chatkeep_home;
    let mut config = load(home)?;
    let Some(profile) = config.profiles.get_mut(&plan.name) else {
        return Ok(());
    };
    if profile.environment_records_error.is_some() {
        return Ok(());
    }
    let at = chrono::Utc::now().to_rfc3339();
    let fresh: Vec<LogEntry> = notes
        .iter()
        .filter(|(state, _, _)| !profile.environments.noted.contains(state))
        .map(|(_, chat, text)| LogEntry {
            at: at.clone(),
            profile: plan.name.clone(),
            action: "note".to_string(),
            chat: chat.clone(),
            title: text.clone(),
            account: String::new(),
            kind: Kind::Environment.word().to_string(),
            source: "watch".to_string(),
            changed: Vec::new(),
            times: 1,
        })
        .collect();
    if let Err(err) = append_log(home, &fresh) {
        ui::warn(&format!("the sync log was not written: {err:#}"));
    }
    let states: BTreeSet<String> = notes.into_iter().map(|(state, _, _)| state).collect();
    if profile.environments.noted != states {
        profile.environments.noted = states;
        save(home, &config)?;
    }
    Ok(())
}

/// How long ago `at` was, in words.
fn ago(at: chrono::DateTime<chrono::Utc>) -> String {
    let minutes = (chrono::Utc::now() - at).num_minutes().max(0) as usize;
    match minutes {
        0 => "just now".to_string(),
        1..=59 => format!("{} ago", ui::plural(minutes, "minute", "minutes")),
        60..=1439 => format!("{} ago", ui::plural(minutes / 60, "hour", "hours")),
        _ => format!("{} ago", ui::plural(minutes / 1440, "day", "days")),
    }
}

/// The backup [`restore_environments`] put back, or in a dry run would.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredBackup {
    pub path: PathBuf,
    /// What names it: the name of its folder. [`restore_environments`] takes it to put back
    /// only this backup.
    pub id: String,
    /// When it was taken: the moment the page storage goes back to.
    pub taken_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Where what was replaced is kept. None in a dry run.
    pub kept: Option<PathBuf>,
}

impl RestoredBackup {
    /// When the backup was taken, for a sentence: the local time and how long ago that is.
    pub fn moment(&self) -> String {
        match self.taken_at {
            Some(at) => format!(
                "{} ({})",
                at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M"),
                ago(at)
            ),
            None => "an unknown time".to_string(),
        }
    }
}

/// Put the newest backup of the desktop app's page storage back: the database the app keeps
/// its environments in and the file that mirrors it, as they were before the last sync that
/// changed them. That database holds more than environments, and it holds every account's:
/// all of it goes back to the moment of the backup. What is there now is backed up first, so
/// doing this once more undoes it. The app must be quit. After that the profiles no longer
/// hold what their accounts agreed on, so environments that differ wait for a choice instead
/// of being brought in step again.
///
/// With `expected` (the `id` of the backup a dry run showed) it puts back only that backup,
/// and refuses when the newest one is another. A refusal for a reason an app tells apart
/// carries that reason (see [`ui::Reasoned`]).
pub fn restore_environments(
    rt: &Runtime,
    expected: Option<&str>,
) -> Result<(Report, RestoredBackup)> {
    let restored = match environments::restore(rt, expected) {
        Ok(restored) => restored,
        Err(crate::claude::environments::Error::Refused(refusal)) => match refusal.reason() {
            Some(reason) => return Err(ui::reasoned(reason, refusal.to_string())),
            None => bail!("{refusal}"),
        },
        Err(err) => bail!("{err}"),
    };
    let backup = RestoredBackup {
        id: restored.id,
        path: restored.backup,
        taken_at: restored.taken_at,
        kept: restored.replaced,
    };
    let shown = ui::home_relative(&backup.path.display().to_string());
    let mut report = Report::default();
    let line = format!(
        "put all page storage of the Claude app, of every account, back to how it was on {}, from the backup in {shown}",
        backup.moment()
    );
    report.applied.push(line.clone());
    if rt.dry_run {
        return Ok((report, backup));
    }
    if let Some(kept) = &backup.kept {
        report.applied.push(format!(
            "kept what was there until now in the backup in {}; chatkeep claude sync restore-environments once more puts that back",
            ui::home_relative(&kept.display().to_string())
        ));
    }
    let home = &rt.layout.chatkeep_home;
    let mut config = load(home)?;
    if config.environment_records_error.is_none() {
        let mut held = false;
        for profile in config.profiles.values_mut() {
            held |= !profile.environments.base.is_empty();
            profile.environments.forget_agreements();
        }
        if held {
            report.warnings.extend(save_all(home, &config)?);
            report.warnings.push(
                "environments that now differ between the accounts of a sync profile wait for your choice; chatkeep claude sync pending shows them"
                    .to_string(),
            );
        }
    }
    let note = LogEntry {
        at: chrono::Utc::now().to_rfc3339(),
        profile: String::new(),
        action: "note".to_string(),
        chat: String::new(),
        title: line,
        account: String::new(),
        kind: Kind::Environment.word().to_string(),
        source: "manual".to_string(),
        changed: Vec::new(),
        times: 1,
    };
    if let Err(err) = append_log(home, &[note]) {
        ui::warn(&format!("the sync log was not written: {err:#}"));
    }
    Ok((report, backup))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts() -> OutcomeParts {
        OutcomeParts {
            writes: vec![json!({"account": "b", "action": "update", "key": "env:api"})],
            applied: vec!["update 1 environment (work) -> b".to_string()],
            warnings: vec!["1 chosen environment version waits".to_string()],
            records: json!({"/touched/env:tests": [null, ["model"]]}),
            store: None,
        }
    }

    #[test]
    fn an_outcome_is_the_same_for_the_same_parts_in_any_order() {
        let mut swapped = parts();
        swapped
            .writes
            .push(json!({"account": "a", "action": "add", "key": "env:api"}));
        let mut other = parts();
        other.writes.insert(
            0,
            json!({"action": "add", "key": "env:api", "account": "a"}),
        );
        assert_eq!(outcome_value(swapped), outcome_value(other));
    }

    /// A plan of profile `work` with nothing in it, and a decision that does nothing.
    fn nothing_decided() -> (Plan, Decided) {
        let plan = Plan {
            name: "work".to_string(),
            profile: Profile::default(),
            steps: Vec::new(),
            removals: Vec::new(),
            deleted: BTreeMap::new(),
            without_transcript: 0,
            task_notes: Vec::new(),
            task_refused: BTreeMap::new(),
            conflicts: Vec::new(),
            environment_notes: Vec::new(),
            environment_summaries: BTreeMap::new(),
            environments_seen: None,
            environment_clash: None,
            environment_also: Vec::new(),
            listings: Vec::new(),
            organization_known: false,
            tasks_organization_known: false,
            account_unknown: false,
            found: Vec::new(),
            environments_error: None,
            environments_read: None,
        };
        let decided = Decided {
            after: plan.clone(),
            updated: Profile::default(),
            run: Vec::new(),
            report: Report::default(),
            described: 0,
            apart: Vec::new(),
            environment_warnings: Vec::new(),
        };
        (plan, decided)
    }

    #[test]
    fn what_a_decision_does_counts_every_part_of_it() {
        let (before, nothing) = nothing_decided();
        let one = nothing.environment_outcome(&before);
        // Only a line of the report: versions kept apart, with nothing written or recorded.
        let (_, mut apart) = nothing_decided();
        apart.apart.push(Conflict {
            key: "env:api".to_string(),
            title: "Api".to_string(),
            agreed_before: false,
            waits: false,
            differs: Vec::new(),
            versions: Vec::new(),
            also_changes: Vec::new(),
            fingerprint: String::new(),
        });
        assert_ne!(apart.environment_outcome(&before), one, "applied");
        // Only a warning.
        let (_, mut warned) = nothing_decided();
        warned
            .environment_warnings
            .push("1 chosen environment version waits".to_string());
        assert_ne!(warned.environment_outcome(&before), one, "warnings");
        // Only a record.
        let (_, mut recorded) = nothing_decided();
        recorded
            .updated
            .environments
            .touched
            .insert("env:tests".to_string(), vec!["model".to_string()]);
        assert_ne!(recorded.environment_outcome(&before), one, "records");
        // What a write changes along is in the records: the same write, once said to change
        // Tests along with a picked environment, leaves Tests waiting for a choice.
        let step = Step {
            kind: Kind::Environment,
            action: Action::Update,
            chat: "env:tests".to_string(),
            title: "Tests".to_string(),
            account: "b/org-b".to_string(),
            dest: PathBuf::new(),
            content: None,
            task: None,
            seen: None,
            environment: Some(json!({"id": "b2", "name": "Tests"})),
            waits: false,
            cause: None,
            changed: vec!["model".to_string()],
        };
        let (_, mut written) = nothing_decided();
        written.run.push(step);
        let alone = written.environment_outcome(&before);
        written.after.environment_also.push(environments::Also {
            key: "env:tests".to_string(),
            name: "Tests".to_string(),
            account: "b/org-b".to_string(),
            fields: vec!["model".to_string()],
            line: "choosing Api also changes the model of environment Tests in b/org-b".to_string(),
        });
        assert_ne!(
            written.environment_outcome(&before),
            alone,
            "along, in the records"
        );
    }

    /// A decision that writes `step`, and nothing else.
    fn writing(step: Step) -> Decided {
        let (_, mut decided) = nothing_decided();
        decided.run.push(step);
        decided
    }

    fn update_of_tests() -> Step {
        Step {
            kind: Kind::Environment,
            action: Action::Update,
            chat: "env:tests".to_string(),
            title: "Tests".to_string(),
            account: "b/org-b".to_string(),
            dest: PathBuf::new(),
            content: None,
            task: None,
            seen: None,
            environment: Some(json!({"id": "b2", "name": "Tests", "settings": {"modelId": "x"}})),
            waits: false,
            cause: None,
            changed: vec!["model".to_string()],
        }
    }

    #[test]
    fn what_a_decision_does_counts_every_field_of_every_write() {
        let (before, _) = nothing_decided();
        let one = writing(update_of_tests()).environment_outcome(&before);
        let changes: Vec<(&str, Step)> = vec![
            (
                "preset",
                Step {
                    environment: Some(
                        json!({"id": "b2", "name": "Tests", "settings": {"modelId": "y"}}),
                    ),
                    ..update_of_tests()
                },
            ),
            (
                "changed",
                Step {
                    changed: vec!["effort".to_string()],
                    ..update_of_tests()
                },
            ),
            (
                "title",
                Step {
                    title: "Tests2".to_string(),
                    ..update_of_tests()
                },
            ),
            (
                "key",
                Step {
                    chat: "env:tests2".to_string(),
                    ..update_of_tests()
                },
            ),
        ];
        for (field, step) in changes {
            assert_ne!(writing(step).environment_outcome(&before), one, "{field}");
        }
        // Two writes that the report counts alike, once with their accounts and once with
        // their changes the other way round.
        let two = |first: Step, second: Step| {
            let mut decided = writing(first);
            decided.run.push(second);
            decided.environment_outcome(&before)
        };
        let docs = |account: &str, action: Action| Step {
            chat: "env:docs".to_string(),
            title: "Docs".to_string(),
            account: account.to_string(),
            action,
            ..update_of_tests()
        };
        let tests = |account: &str, action: Action| Step {
            account: account.to_string(),
            action,
            ..update_of_tests()
        };
        let across = two(
            docs("b/org-b", Action::Update),
            tests("c/org-c", Action::Update),
        );
        assert_ne!(
            two(
                docs("c/org-c", Action::Update),
                tests("b/org-b", Action::Update)
            ),
            across,
            "account"
        );
        let within = two(
            docs("b/org-b", Action::Add),
            tests("b/org-b", Action::Update),
        );
        assert_ne!(
            two(
                docs("b/org-b", Action::Update),
                tests("b/org-b", Action::Add)
            ),
            within,
            "action"
        );
    }

    #[test]
    fn a_refused_decision_counts_with_its_reason() {
        let (before, nothing) = nothing_decided();
        let refused = |why: &str| -> Result<Decided> { Err(anyhow::anyhow!(why.to_string())) };
        let one = outcome_of(
            &refused("environments Api and Tests start in the same folder"),
            &before,
        );
        assert_ne!(
            outcome_of(
                &refused("environments Api and Docs start in the same folder"),
                &before
            ),
            one
        );
        assert_ne!(outcome_of(&Ok(nothing), &before), one);
    }

    #[test]
    fn an_outcome_differs_when_only_one_of_its_parts_does() {
        let one = outcome_value(parts());
        let changed: Vec<(&str, OutcomeParts)> = vec![
            (
                "writes",
                OutcomeParts {
                    writes: Vec::new(),
                    ..parts()
                },
            ),
            (
                "applied",
                OutcomeParts {
                    applied: Vec::new(),
                    ..parts()
                },
            ),
            (
                "warnings",
                OutcomeParts {
                    warnings: Vec::new(),
                    ..parts()
                },
            ),
            (
                "records",
                OutcomeParts {
                    records: json!({}),
                    ..parts()
                },
            ),
            (
                "store",
                OutcomeParts {
                    store: Some("environments were not changed: too large".to_string()),
                    ..parts()
                },
            ),
        ];
        for (part, parts) in changed {
            assert_ne!(outcome_value(parts), one, "{part}");
        }
    }

    fn app(running: &[(&str, Option<i64>)]) -> AppState {
        AppState {
            open: true,
            pid: Some(7),
            signed_in: Some("acct".to_string()),
            look: None,
            running: running
                .iter()
                .map(|(chat, started)| (chat.to_string(), *started))
                .collect(),
            record: held::Record::default(),
            now: 0,
        }
    }

    #[test]
    fn a_leave_in_the_hour_that_occurs_twice_uses_the_safe_moment_for_each_rule() {
        // The app left at one of two moments an hour apart.
        let left = Left::At {
            early: 10_000,
            late: 13_600,
        };
        // A process that started between the two may be from before the leave: kept.
        assert!(app(&[("chat", Some(12_000))]).runs_from_before("chat", left));
        assert!(app(&[("chat", Some(13_600 + KEPT_MARGIN))]).runs_from_before("chat", left));
        // One from after the later moment is from after the leave whichever it was.
        assert!(!app(&[("chat", Some(13_600 + KEPT_MARGIN + 1))]).runs_from_before("chat", left));
        assert!(!app(&[]).runs_from_before("chat", left));
        // An entry written since the earlier moment may be the app's.
        assert_eq!(left.second(), 10_000);
        // The processes the app does not keep are ended some seconds after the later moment.
        assert!(!left.settled(13_600 + TEARDOWN_SECONDS - 1));
        assert!(left.settled(13_600 + TEARDOWN_SECONDS));
    }

    fn entry(json: Value) -> Entry {
        Entry {
            file: PathBuf::from("local_x.json"),
            json: Arc::new(json),
            modified: SystemTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn agreeing_entries_are_the_ones_whose_shared_part_is_equal() {
        let base = serde_json::json!({
            "sessionId": "local_a", "cliSessionId": "c", "title": "t",
            "bridgeSessionIds": ["x"], "lastFocusedAt": 1
        });
        let cases = [
            serde_json::json!({
                "sessionId": "local_b", "cliSessionId": "c", "title": "t",
                "bridgeSessionIds": ["y"], "lastFocusedAt": 1
            }),
            serde_json::json!({"cliSessionId": "c", "title": "t", "lastFocusedAt": 1}),
            serde_json::json!({
                "lastFocusedAt": 1, "title": "t", "cliSessionId": "c",
                "remoteMcpServersConfig": {}
            }),
            serde_json::json!({"cliSessionId": "c", "title": "t", "lastFocusedAt": 2}),
            serde_json::json!({"cliSessionId": "c", "title": "t"}),
            serde_json::json!({"cliSessionId": "c", "title": "t", "lastFocusedAt": 1, "x": 0}),
            serde_json::json!([1]),
        ];
        let a = entry(base);
        for other in cases {
            let b = entry(other);
            assert_eq!(a.agrees(&b), a.shared() == b.shared(), "{}", b.json);
            assert_eq!(b.agrees(&a), b.shared() == a.shared(), "{}", b.json);
        }
    }

    #[test]
    fn read_lists_reads_an_entry_again_only_when_it_changed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("local_1.json");
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let put = |title: &str, at: SystemTime| {
            fs::write(
                &file,
                format!(r#"{{"cliSessionId":"c","title":"{title}"}}"#),
            )
            .unwrap();
            fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        let title = || {
            read_lists([dir.path()]).unwrap().entries[0]
                .get("c")
                .map(Entry::title)
        };

        put("a", at);
        assert_eq!(title().as_deref(), Some("a"));
        // Same size and time: the memory answers.
        put("b", at);
        assert_eq!(title().as_deref(), Some("a"));
        // A new modification time: read again.
        put("b", at + std::time::Duration::from_secs(1));
        assert_eq!(title().as_deref(), Some("b"));
        // Gone from the list: gone from the result and from the memory.
        fs::remove_file(&file).unwrap();
        assert_eq!(title(), None);
        assert!(!SEEN_ENTRIES.lock().unwrap().contains_key(&file));
    }
}
