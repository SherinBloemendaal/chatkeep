//! Who the desktop app's accounts are. The app lists an account only by its id, so chatkeep
//! learns an account's e-mail address, and the names of the person and of the organizations,
//! where this machine has them: where Claude Code writes them down, and in the storage of the
//! desktop app (see [`app`]). The user can give each account a name too. Commands then show
//! and accept those instead of ids.

pub mod app;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::{Layout, Runtime, config};
use crate::engine::fsops::write_atomic;

/// One account as it is written down somewhere on this machine: its id, and what else was
/// there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub account: String,
    /// The organization the account was used with there.
    pub organization: Option<String>,
    pub organization_name: Option<String>,
    pub email: Option<String>,
    /// The name of the person.
    pub full_name: Option<String>,
    /// Every organization the source lists the account as a member of.
    pub memberships: Vec<Organization>,
}

/// An organization of an account: its id, and its name where the source has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Organization {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The account a Claude Code session runs with, from the variables the desktop app starts it
/// with. Only set when chatkeep itself runs inside such a session.
pub fn from_env(var: impl Fn(&str) -> Option<String>) -> Option<Seen> {
    let filled = |key: &str| var(key).filter(|value| !value.is_empty());
    Some(Seen {
        account: filled("CLAUDE_CODE_ACCOUNT_UUID")?,
        organization: filled("CLAUDE_CODE_ORGANIZATION_UUID"),
        email: filled("CLAUDE_CODE_USER_EMAIL"),
        ..Seen::default()
    })
}

/// The last login Claude Code saved in `.claude.json`. Any Claude Code writes it, the copy the
/// desktop app runs included, so it is not necessarily the account the app uses now.
pub fn last_login(layout: &Layout) -> Result<Option<Seen>> {
    let Some(json) = config::read(&layout.config_file)? else {
        return Ok(None);
    };
    let Some(login) = json.get("oauthAccount") else {
        return Ok(None);
    };
    let text = |key: &str| {
        login
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Ok(text("accountUuid").map(|account| Seen {
        account,
        organization: text("organizationUuid"),
        organization_name: text("organizationName"),
        email: text("emailAddress"),
        ..Seen::default()
    }))
}

/// What chatkeep remembers about accounts, in `accounts.json` in its home.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    /// The names the user gave, by account id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, String>,
    /// E-mail addresses seen on this machine, by account id. Kept after the login that showed
    /// them is gone, so an account the app no longer uses still has a face.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub emails: BTreeMap<String, String>,
    /// The name of the person behind an account, by account id, kept in the same way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub full_names: BTreeMap<String, String>,
    /// The names of organizations, by organization id, kept in the same way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub organizations: BTreeMap<String, String>,
}

pub fn book_path(home: &Path) -> PathBuf {
    home.join("accounts.json")
}

pub fn load(home: &Path) -> Result<Book> {
    let path = book_path(home);
    if !path.is_file() {
        return Ok(Book::default());
    }
    let raw =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("{} is not valid JSON", path.display()))
}

fn save(home: &Path, book: &Book) -> Result<()> {
    fs::create_dir_all(home).with_context(|| format!("failed to create {}", home.display()))?;
    write_atomic(
        &book_path(home),
        serde_json::to_string_pretty(book)?.as_bytes(),
    )
}

/// The accounts Claude Code is or was last signed in with: the one of the session chatkeep
/// runs in, and the last login.
pub fn logins(rt: &Runtime) -> Result<Vec<Seen>> {
    let mut found: Vec<Seen> = rt.session_account.iter().cloned().collect();
    found.extend(last_login(&rt.layout)?);
    Ok(found)
}

/// Every account this machine says something about now: what the desktop app's storage
/// shows, then what Claude Code wrote down. Where two disagree, the later one counts.
pub fn sightings(rt: &Runtime) -> Result<Vec<Seen>> {
    seen_now(rt, !rt.dry_run)
}

/// With `remember`, the look at the app's storage is saved so the next one is quick.
fn seen_now(rt: &Runtime, remember: bool) -> Result<Vec<Seen>> {
    let mut found = app::open_account(&rt.layout, remember);
    found.extend(logins(rt)?);
    Ok(found)
}

/// The book, with everything seen now added. The additions are saved, except in a dry run; a
/// book that cannot be saved still serves this run.
pub fn book(rt: &Runtime) -> Result<Book> {
    let (book, learned) = with_sightings(rt, !rt.dry_run)?;
    if learned && !rt.dry_run {
        save(&rt.layout.chatkeep_home, &book)?;
    }
    Ok(book)
}

/// The book with everything seen now added, for a command that only reads: nothing is saved.
pub fn book_unsaved(rt: &Runtime) -> Result<Book> {
    Ok(with_sightings(rt, false)?.0)
}

/// The book as saved, with everything seen now added, and whether that changed it. A look
/// that finds nothing changes nothing.
fn with_sightings(rt: &Runtime, remember: bool) -> Result<(Book, bool)> {
    let saved = load(&rt.layout.chatkeep_home)?;
    let mut book = saved.clone();
    for seen in seen_now(rt, remember)? {
        book.learn(seen);
    }
    let learned = book != saved;
    Ok((book, learned))
}

/// Give `account` the name `name`, or take its name away with `None`.
pub fn set_name(rt: &Runtime, account: &str, name: Option<&str>) -> Result<()> {
    let home = &rt.layout.chatkeep_home;
    let mut book = book(rt)?;
    match name.map(str::trim) {
        Some(name) => {
            valid_name(name)?;
            if let Some((other, _)) = book
                .names
                .iter()
                .find(|(id, taken)| id.as_str() != account && taken.eq_ignore_ascii_case(name))
            {
                bail!("account {other} is already named {name}");
            }
            book.names.insert(account.to_string(), name.to_string());
        }
        None => {
            book.names.remove(account);
        }
    }
    if !rt.dry_run {
        save(home, &book)?;
    }
    Ok(())
}

/// A name stands in for an id on the command line, so it may not look like a path or a pair.
fn valid_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("an account name cannot be empty");
    }
    if name.contains('/') || name.chars().any(char::is_control) {
        bail!("an account name cannot hold / or control characters: {name:?}");
    }
    Ok(())
}

impl Book {
    /// Add what one sighting says. What it does not say stays as it was.
    fn learn(&mut self, seen: Seen) {
        if let Some(email) = seen.email {
            self.emails.insert(seen.account.clone(), email);
        }
        if let Some(full_name) = seen.full_name {
            self.full_names.insert(seen.account, full_name);
        }
        let used = seen.organization.map(|id| Organization {
            id,
            name: seen.organization_name,
        });
        for organization in seen.memberships.into_iter().chain(used) {
            if let Some(name) = organization.name {
                self.organizations.insert(organization.id, name);
            }
        }
    }

    pub fn name(&self, account: &str) -> Option<&str> {
        self.names.get(account).map(String::as_str)
    }

    pub fn email(&self, account: &str) -> Option<&str> {
        self.emails.get(account).map(String::as_str)
    }

    /// The name of the person behind `account`, when a source showed it.
    pub fn full_name(&self, account: &str) -> Option<&str> {
        self.full_names.get(account).map(String::as_str)
    }

    pub fn organization_name(&self, organization: &str) -> Option<&str> {
        self.organizations.get(organization).map(String::as_str)
    }

    /// How to show an organization: its name, else `org` and the start of its id.
    pub fn organization_label(&self, organization: &str) -> String {
        match self.organization_name(organization) {
            Some(name) => name.to_string(),
            None => format!("org {}", short(organization)),
        }
    }

    /// How to show `account`: its name, else its e-mail address, else the start of its id.
    pub fn label(&self, account: &str) -> String {
        self.name(account)
            .or_else(|| self.email(account))
            .map(str::to_string)
            .unwrap_or_else(|| short(account).to_string())
    }

    /// The account a name or e-mail address stands for, case-insensitively. `None` when `spec`
    /// is neither, so the caller treats it as an id.
    pub fn resolve(&self, spec: &str) -> Option<String> {
        let wanted = spec.trim();
        self.names
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(wanted))
            .or_else(|| {
                self.emails
                    .iter()
                    .find(|(_, email)| email.eq_ignore_ascii_case(wanted))
            })
            .map(|(account, _)| account.clone())
    }

    /// `spec` with a name or e-mail address before its `/` replaced by the account id.
    pub fn expand(&self, spec: &str) -> String {
        let (account, organization) = match spec.split_once('/') {
            Some((account, organization)) => (account, Some(organization)),
            None => (spec, None),
        };
        match (self.resolve(account), organization) {
            (Some(id), Some(organization)) => format!("{id}/{organization}"),
            (Some(id), None) => id,
            (None, _) => spec.to_string(),
        }
    }
}

/// The first block of an id, enough to tell accounts apart on one machine.
pub fn short(id: &str) -> &str {
    id.split('-').next().unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Book {
        Book {
            names: BTreeMap::from([("aaaa-1".to_string(), "Work".to_string())]),
            emails: BTreeMap::from([
                ("aaaa-1".to_string(), "me@work.test".to_string()),
                ("bbbb-2".to_string(), "Me@Home.test".to_string()),
            ]),
            ..Book::default()
        }
    }

    #[test]
    fn a_label_prefers_the_name_then_the_address_then_the_id() {
        let book = book();
        assert_eq!(book.label("aaaa-1"), "Work");
        assert_eq!(book.label("bbbb-2"), "Me@Home.test");
        assert_eq!(book.label("cccc-3"), "cccc");
    }

    #[test]
    fn names_and_addresses_resolve_to_ids_in_any_case() {
        let book = book();
        assert_eq!(book.resolve("work").as_deref(), Some("aaaa-1"));
        assert_eq!(book.resolve("me@home.test").as_deref(), Some("bbbb-2"));
        assert_eq!(book.resolve("aaaa"), None);
        assert_eq!(book.expand("Work/org-1"), "aaaa-1/org-1");
        assert_eq!(book.expand("aaaa/org-1"), "aaaa/org-1");
    }

    #[test]
    fn the_environment_names_the_session_account() {
        let env = |key: &str| match key {
            "CLAUDE_CODE_ACCOUNT_UUID" => Some("aaaa-1".to_string()),
            "CLAUDE_CODE_USER_EMAIL" => Some("me@work.test".to_string()),
            "CLAUDE_CODE_ORGANIZATION_UUID" => Some(String::new()),
            _ => None,
        };
        let seen = from_env(env).unwrap();
        assert_eq!(seen.account, "aaaa-1");
        assert_eq!(seen.email.as_deref(), Some("me@work.test"));
        assert_eq!(seen.organization, None);
        assert_eq!(from_env(|_| None), None);
    }

    #[test]
    fn a_sighting_adds_what_it_says_and_keeps_the_rest() {
        let mut book = book();
        book.learn(Seen {
            account: "bbbb-2".to_string(),
            organization: Some("org-1".to_string()),
            organization_name: Some("Home".to_string()),
            full_name: Some("Sam Example".to_string()),
            memberships: vec![
                Organization {
                    id: "org-2".to_string(),
                    name: Some("Work Org".to_string()),
                },
                Organization {
                    id: "org-3".to_string(),
                    name: None,
                },
            ],
            ..Seen::default()
        });
        assert_eq!(book.email("bbbb-2"), Some("Me@Home.test"));
        assert_eq!(book.full_name("bbbb-2"), Some("Sam Example"));
        assert_eq!(book.organization_label("org-1"), "Home");
        assert_eq!(book.organization_label("org-2"), "Work Org");
        assert_eq!(book.organization_name("org-3"), None);
        assert_eq!(book.organization_label("3ab1ac9b-9a6b"), "org 3ab1ac9b");
    }

    #[test]
    fn a_book_from_before_the_names_still_loads_and_writes_no_empty_parts() {
        let old = r#"{"names": {"aaaa-1": "Work"}, "emails": {"aaaa-1": "me@work.test"}}"#;
        let book: Book = serde_json::from_str(old).unwrap();
        assert_eq!(book.name("aaaa-1"), Some("Work"));
        assert!(book.full_names.is_empty() && book.organizations.is_empty());
        let written = serde_json::to_value(&book).unwrap();
        assert_eq!(written, serde_json::from_str::<Value>(old).unwrap());
    }
}
