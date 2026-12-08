//! The accounts the Claude desktop app's own storage describes.
//!
//! The app keeps the page storage of claude.ai. Its IndexedDB holds what the page last
//! fetched, and in it the account that is open: its id, e-mail address and name, and the
//! organizations it is a member of. Only the open account is there, so chatkeep reads it
//! whenever it looks and remembers what it found (see [`super::Book`]).
//!
//! The storage is the user's and holds far more than this. Only the fields of
//! [`value::Account`] are taken out of it; nothing else is kept, written or shown. The
//! files are only read, never opened as a database, locked or changed: the app may be
//! running. A file that is gone or half written gives nothing this time.
//!
//! Reading megabytes on every command would be slow, so what each file gave is kept in
//! `accounts-app.json` in chatkeep's home with the file's size and time. A file that did not
//! change is not read again.

mod files;
mod value;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{Organization, Seen};
use crate::claude::Layout;
use crate::engine::fsops::write_atomic;

const DATABASE: &str = "https_claude.ai_0.indexeddb.leveldb";
const BLOBS: &str = "https_claude.ai_0.indexeddb.blob";
/// A larger file is not read: it is no page data chatkeep looks for.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Which of two files holds the newer data: a log is newer than a table, and a value the
/// app moved out to a file of its own sits between them, as the app removes such a file once
/// its value is replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Table,
    Blob,
    Log,
}

struct File {
    path: PathBuf,
    /// Its name in the record of what was read.
    name: String,
    kind: Kind,
    /// Its place among the files of its kind: the number in its name, or its time for a
    /// value in a file of its own. A higher one is newer.
    rank: u64,
    size: u64,
    modified: u64,
}

/// One account as a file described it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Found {
    account: String,
    email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    full_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    organizations: Vec<Organization>,
}

/// What one file gave when it had this size and time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Looked {
    size: u64,
    modified: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    accounts: Vec<Found>,
}

/// Raised when the reader learns to find an account it missed before, so files an older
/// chatkeep read are read again.
const READER: u32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// The [`READER`] that made this record.
    #[serde(default)]
    reader: u32,
    #[serde(default)]
    files: BTreeMap<String, Looked>,
}

pub fn record_path(home: &Path) -> PathBuf {
    home.join("accounts-app.json")
}

/// A record that is missing, cannot be read or was made by another reader counts for
/// nothing: every file is read again.
fn load(home: &Path) -> Record {
    fs::read_to_string(record_path(home))
        .ok()
        .and_then(|raw| serde_json::from_str::<Record>(&raw).ok())
        .filter(|record| record.reader == READER)
        .unwrap_or_default()
}

/// Every account the app's storage describes now, the open one and any it has not cleared
/// away yet. Empty when the app keeps no such storage here. With `remember`, what was read
/// is saved so the next look reads only the files that changed.
pub fn open_account(layout: &Layout, remember: bool) -> Vec<Seen> {
    let Some(mut files) = storage_files(layout) else {
        return Vec::new();
    };
    let home = &layout.chatkeep_home;
    let before = load(home);
    let mut now = Record {
        reader: READER,
        ..Record::default()
    };
    for file in &files {
        let looked = match before.files.get(&file.name) {
            Some(looked) if looked.size == file.size && looked.modified == file.modified => {
                looked.clone()
            }
            _ => {
                let Some(accounts) = read(file) else {
                    continue;
                };
                Looked {
                    size: file.size,
                    modified: file.modified,
                    accounts,
                }
            }
        };
        now.files.insert(file.name.clone(), looked);
    }
    if remember
        && now != before
        && let Ok(text) = serde_json::to_string(&now)
    {
        // Only a cache: when it cannot be saved, the next look reads the files again.
        let _ = write_atomic(&record_path(home), text.as_bytes());
    }

    files.sort_by(|a, b| (a.kind, a.rank, &a.name).cmp(&(b.kind, b.rank, &b.name)));
    let mut newest: BTreeMap<&str, &Found> = BTreeMap::new();
    for file in &files {
        for found in now.files.get(&file.name).iter().flat_map(|l| &l.accounts) {
            newest.insert(&found.account, found);
        }
    }
    newest
        .into_values()
        .map(|found| Seen {
            account: found.account.clone(),
            email: Some(found.email.clone()),
            full_name: found.full_name.clone(),
            memberships: found.organizations.clone(),
            ..Seen::default()
        })
        .collect()
}

/// The files that can hold the account, or nothing when the app keeps no page database here.
fn storage_files(layout: &Layout) -> Option<Vec<File>> {
    let root = layout.desktop_dir.as_ref()?.join("IndexedDB");
    let mut files = Vec::new();
    for entry in fs::read_dir(root.join(DATABASE)).ok()?.flatten() {
        let path = entry.path();
        let kind = match path.extension().and_then(|extension| extension.to_str()) {
            Some("log") => Kind::Log,
            Some("ldb") => Kind::Table,
            _ => continue,
        };
        let Some((size, modified)) = stamp(&path) else {
            continue;
        };
        let rank = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.parse().ok())
            .unwrap_or(0);
        files.push(File {
            name: entry.file_name().to_string_lossy().into_owned(),
            path,
            kind,
            rank,
            size,
            modified,
        });
    }
    let blobs = root.join(BLOBS);
    for entry in walkdir::WalkDir::new(&blobs)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Some((size, modified)) = stamp(entry.path()) else {
            continue;
        };
        let inside = entry.path().strip_prefix(&blobs).unwrap_or(entry.path());
        let parts: Vec<String> = inside
            .components()
            .map(|part| part.as_os_str().to_string_lossy().into_owned())
            .collect();
        files.push(File {
            name: format!("blob/{}", parts.join("/")),
            path: entry.path().to_path_buf(),
            kind: Kind::Blob,
            rank: modified,
            size,
            modified,
        });
    }
    Some(files)
}

/// The size of a file and the time it changed, in nanoseconds since 1970.
fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta
        .modified()
        .ok()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some((meta.len(), u64::try_from(modified).ok()?))
}

/// The accounts one file describes, each once, as it describes them last. `None` when the
/// file cannot be read now.
fn read(file: &File) -> Option<Vec<Found>> {
    if file.size > MAX_FILE {
        return Some(Vec::new());
    }
    let bytes = fs::read(&file.path).ok()?;
    let mut found: Vec<Found> = Vec::new();
    let mut keep = |account: value::Account| {
        found.retain(|known| known.account != account.uuid);
        found.push(Found {
            account: account.uuid,
            email: account.email,
            full_name: account.full_name.or(account.display_name),
            organizations: account
                .organizations
                .into_iter()
                .map(|(id, name)| Organization { id, name })
                .collect(),
        });
    };
    let mut look = |stored: &[u8]| value::accounts(&files::page_value(stored), &mut keep);
    match file.kind {
        Kind::Log => files::log_values(&bytes, &mut look),
        Kind::Table => files::table_values(&bytes, &mut look),
        Kind::Blob => look(&bytes),
    }
    Some(found)
}

/// A number as LevelDB and the page's values write it: seven bits per byte, lowest first, a
/// set top bit when more follows.
fn varint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (index, &byte) in bytes.iter().enumerate().take(10) {
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((value, &bytes[index + 1..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::files::tests::{batch, log, packed, table};
    use super::value::tests::stored;
    use super::*;

    const A: &str = "4ae0810a-55d1-4e5e-bd6a-3be83c7fd641";
    const B: &str = "bbbbbbbb-2222-4222-8222-222222222222";
    const ORG: &str = "697ca3f8-0000-4000-8000-000000000001";

    struct Fake {
        _root: tempfile::TempDir,
        layout: Layout,
    }

    impl Fake {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().to_path_buf();
            let layout = Layout {
                config_dir: path.join(".claude"),
                config_file: path.join(".claude.json"),
                desktop_dir: Some(path.join("Claude")),
                desktop_logs_dir: None,
                chatkeep_home: path.join("chatkeep"),
            };
            Self {
                _root: root,
                layout,
            }
        }

        fn storage(&self) -> PathBuf {
            self.layout.desktop_dir.clone().unwrap().join("IndexedDB")
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.storage().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        }

        fn database(&self, name: &str, bytes: &[u8]) -> PathBuf {
            self.write(&format!("{DATABASE}/{name}"), bytes)
        }
    }

    fn emails(seen: &[Seen]) -> Vec<(&str, &str)> {
        seen.iter()
            .map(|seen| (seen.account.as_str(), seen.email.as_deref().unwrap()))
            .collect()
    }

    #[test]
    fn no_storage_gives_nothing_and_saves_nothing() {
        let fake = Fake::new();
        assert!(open_account(&fake.layout, true).is_empty());
        fs::create_dir_all(fake.storage()).unwrap();
        assert!(open_account(&fake.layout, true).is_empty());
        assert!(!record_path(&fake.layout.chatkeep_home).exists());
    }

    #[test]
    fn the_newest_file_says_who_an_account_is() {
        let fake = Fake::new();
        let old = stored(A, "old@work.test", "Old Name", &[]);
        let newer = stored(A, "newer@work.test", "Newer Name", &[]);
        let newest = stored(A, "me@work.test", "Sam Example", &[(ORG, "Work Org")]);
        let other = stored(B, "me@home.test", "Sam", &[]);
        fake.database("000005.ldb", &table(&[(&[old.as_slice()], true)]));
        fake.database(
            "000012.ldb",
            &table(&[(&[newer.as_slice(), other.as_slice()], false)]),
        );
        // Twice in one log: the later one counts.
        fake.database(
            "000009.log",
            &log(&[batch(&[&old]), batch(&[b"other", &newest])]),
        );
        fake.database("MANIFEST-000001", &newer);
        fake.database("LOCK", b"");

        let seen = open_account(&fake.layout, false);
        assert_eq!(
            emails(&seen),
            vec![(A, "me@work.test"), (B, "me@home.test")]
        );
        assert_eq!(seen[0].full_name.as_deref(), Some("Sam Example"));
        assert_eq!(
            seen[0].memberships,
            vec![Organization {
                id: ORG.to_string(),
                name: Some("Work Org".to_string())
            }]
        );
        assert!(
            !record_path(&fake.layout.chatkeep_home).exists(),
            "a look that may not remember saves nothing"
        );
    }

    #[test]
    fn a_value_in_a_file_of_its_own_is_newer_than_a_table() {
        let fake = Fake::new();
        let old = stored(A, "old@work.test", "Old Name", &[]);
        let moved = stored(A, "me@work.test", "Sam Example", &[]);
        fake.database("000005.ldb", &table(&[(&[old.as_slice()], false)]));
        fake.write(&format!("{BLOBS}/1/00/2"), &moved);
        assert_eq!(
            emails(&open_account(&fake.layout, false)),
            vec![(A, "me@work.test")]
        );
    }

    #[test]
    fn a_value_the_page_packed_is_read_in_every_kind_of_file() {
        let value = stored(A, "me@work.test", "Sam Example", &[(ORG, "Work Org")]);
        let in_database = packed(&value, Some(4));
        for (name, bytes) in [
            (
                format!("{DATABASE}/000003.log"),
                log(&[batch(&[&in_database])]),
            ),
            (
                format!("{DATABASE}/000004.ldb"),
                table(&[(&[in_database.as_slice()], true)]),
            ),
            (format!("{BLOBS}/1/00/2"), packed(&value, None)),
        ] {
            let fake = Fake::new();
            fs::create_dir_all(fake.storage().join(DATABASE)).unwrap();
            fake.write(&name, &bytes);
            let seen = open_account(&fake.layout, false);
            assert_eq!(emails(&seen), vec![(A, "me@work.test")], "{name}");
            assert_eq!(seen[0].full_name.as_deref(), Some("Sam Example"));
        }
    }

    #[test]
    fn a_record_of_an_older_reader_is_not_trusted() {
        let fake = Fake::new();
        let value = stored(A, "me@work.test", "Sam Example", &[]);
        fake.database("000003.log", &log(&[batch(&[&packed(&value, Some(4))])]));
        open_account(&fake.layout, true);
        // The same record, as a reader that found nothing in this file left it.
        let path = record_path(&fake.layout.chatkeep_home);
        let mut record: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(record["reader"], READER);
        record["reader"] = serde_json::json!(READER - 1);
        record["files"]["000003.log"]["accounts"] = serde_json::json!([]);
        fs::write(&path, record.to_string()).unwrap();
        assert_eq!(
            emails(&open_account(&fake.layout, true)),
            vec![(A, "me@work.test")]
        );
        assert_eq!(load(&fake.layout.chatkeep_home).reader, READER);
    }

    #[test]
    fn a_file_that_did_not_change_is_not_read_again() {
        let fake = Fake::new();
        let value = stored(A, "me@work.test", "Sam Example", &[]);
        let bytes = log(&[batch(&[&value])]);
        let path = fake.database("000003.log", &bytes);
        assert_eq!(
            emails(&open_account(&fake.layout, true)),
            vec![(A, "me@work.test")]
        );

        // Other content of the same size and time: only a new read would notice.
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, vec![0u8; bytes.len()]).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(
            emails(&open_account(&fake.layout, true)),
            vec![(A, "me@work.test")]
        );

        // A file that changed is read again, and one that is gone leaves the record.
        fs::write(&path, vec![0u8; bytes.len() + 1]).unwrap();
        assert!(open_account(&fake.layout, true).is_empty());
        fs::remove_file(&path).unwrap();
        assert!(open_account(&fake.layout, true).is_empty());
        let record = load(&fake.layout.chatkeep_home);
        assert!(record.files.is_empty());
    }

    #[test]
    fn the_record_holds_only_what_chatkeep_shows() {
        let fake = Fake::new();
        let value = stored(A, "me@work.test", "Sam Example", &[(ORG, "Work Org")]);
        fake.database("000003.log", &log(&[batch(&[&value])]));
        open_account(&fake.layout, true);
        let record: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(record_path(&fake.layout.chatkeep_home)).unwrap(),
        )
        .unwrap();
        let file = &record["files"]["000003.log"];
        assert_eq!(
            file["accounts"],
            serde_json::json!([{
                "account": A,
                "email": "me@work.test",
                "full_name": "Sam Example",
                "organizations": [{ "id": ORG, "name": "Work Org" }],
            }])
        );
    }

    #[test]
    fn a_number_is_read_seven_bits_at_a_time() {
        assert_eq!(varint(&[0x05, 9]), Some((5, &[9u8][..])));
        assert_eq!(varint(&[0x92, 0x03]), Some((402, &[][..])));
        assert_eq!(varint(&[0x80]), None);
        assert_eq!(varint(&[0xff; 11]), None);
        assert_eq!(varint(&[]), None);
    }
}
