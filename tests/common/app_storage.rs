//! A fake of the storage the Claude desktop app keeps for its page: the write-ahead log of
//! its IndexedDB, with the account the app has open in one stored value, as Chromium and its
//! JavaScript engine lay them out.

use super::claude_home::Home;
use std::fs;
use std::path::PathBuf;

const LOG_BLOCK: usize = 32_768;
const LOG_HEADER: usize = 7;

/// The folder of the page's database.
pub fn dir(home: &Home) -> PathBuf {
    home.rt
        .layout
        .desktop_dir
        .clone()
        .unwrap()
        .join("IndexedDB")
        .join("https_claude.ai_0.indexeddb.leveldb")
}

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn text(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    varint(text.len() as u64, out);
    out.extend_from_slice(text.as_bytes());
}

fn pair(key: &str, value: &str, out: &mut Vec<u8>) {
    text(key, out);
    text(value, out);
}

/// The stored value that describes one account: an object with an `account` in it, and in
/// that the organizations (id and name) the account is a member of.
pub fn account(
    uuid: &str,
    email: &str,
    full_name: &str,
    organizations: &[(&str, &str)],
) -> Vec<u8> {
    let mut out = vec![0xff, 0x11, 0xff, 0x0f, b'o'];
    text("account", &mut out);
    out.push(b'o');
    pair("tagged_id", "user_01", &mut out);
    pair("uuid", uuid, &mut out);
    pair("email_address", email, &mut out);
    pair("full_name", full_name, &mut out);
    text("memberships", &mut out);
    out.push(b'A');
    varint(organizations.len() as u64, &mut out);
    for (id, name) in organizations {
        out.push(b'o');
        text("organization", &mut out);
        out.push(b'o');
        pair("uuid", id, &mut out);
        pair("name", name, &mut out);
        out.extend_from_slice(&[b'{', 2, b'{', 1]);
    }
    out.push(b'$');
    varint(0, &mut out);
    varint(organizations.len() as u64, &mut out);
    out.extend_from_slice(&[b'{', 5, b'{', 1]);
    out
}

/// A log whose one write puts each of `values`, cut into pieces at the block borders.
pub fn log(values: &[Vec<u8>]) -> Vec<u8> {
    let mut batch = vec![0; 8];
    batch.extend_from_slice(&(values.len() as u32).to_le_bytes());
    for (index, value) in values.iter().enumerate() {
        let key = format!("key-{index}");
        batch.push(1);
        varint(key.len() as u64, &mut batch);
        batch.extend_from_slice(key.as_bytes());
        varint(value.len() as u64, &mut batch);
        batch.extend_from_slice(value);
    }
    let mut out = Vec::new();
    let mut rest = batch.as_slice();
    let mut first = true;
    loop {
        let room = LOG_BLOCK - out.len() % LOG_BLOCK;
        let take = rest.len().min(room - LOG_HEADER);
        let last = take == rest.len();
        let kind = match (first, last) {
            (true, true) => 1,
            (true, false) => 2,
            (false, false) => 3,
            (false, true) => 4,
        };
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(take as u16).to_le_bytes());
        out.push(kind);
        out.extend_from_slice(&rest[..take]);
        rest = &rest[take..];
        first = false;
        if last {
            return out;
        }
    }
}

/// Write the log `name` of the page's database and say where it is.
pub fn put_log(home: &Home, name: &str, values: &[Vec<u8>]) -> PathBuf {
    let dir = dir(home);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, log(values)).unwrap();
    path
}
