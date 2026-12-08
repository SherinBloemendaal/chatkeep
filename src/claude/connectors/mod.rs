//! Connectors and plugins across the accounts of the Claude desktop app.
//!
//! Two kinds of things exist. Local ones belong to this machine and work under every account:
//! the servers in `.claude.json` and in the app's `claude_desktop_config.json`, the app's
//! extensions, and the plugins Claude Code installed. Account ones live on Anthropic's servers,
//! per account and organization: the claude.ai connectors and the account plugins. No file
//! changes those, so chatkeep only reads what the app cached about them, and tells the user
//! what to change in Claude itself.
//!
//! chatkeep never reads, copies or writes a token, a cookie or a Keychain entry. Of a local
//! server it reads the name, the kind and the address; of an address it shows nothing that
//! could be a secret.

pub mod address;
pub mod args;
pub mod cmd;
pub mod plugins;
pub mod render;
pub mod servers;
pub mod todo;
pub mod tool;

use anyhow::{Result, bail};
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::identity::{self, Book};
use super::{Layout, Runtime, accounts, desktop};

/// One organization of one account of the desktop app.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Member {
    pub account: String,
    pub organization: String,
}

impl Member {
    /// `ACCOUNT/ORGANIZATION`, as sync profiles write a member.
    pub fn id(&self) -> String {
        format!("{}/{}", self.account, self.organization)
    }
}

/// The accounts on this machine and what chatkeep knows about who they are.
#[derive(Debug, Clone)]
pub struct People {
    pub members: Vec<Member>,
    pub book: Book,
    /// The account the desktop app was last signed in with.
    pub signed_in: Option<String>,
}

impl People {
    pub fn load(rt: &Runtime) -> Result<Self> {
        Ok(Self {
            members: members(&rt.layout)?,
            book: identity::book(rt)?,
            signed_in: accounts::current(&rt.layout),
        })
    }

    pub fn is_signed_in(&self, member: &Member) -> bool {
        self.signed_in.as_deref() == Some(member.account.as_str())
    }

    /// How to show a member: the account's label, with the organization when the account has
    /// several.
    pub fn label(&self, member: &Member) -> String {
        let label = self.book.label(&member.account);
        let several = self
            .members
            .iter()
            .filter(|other| other.account == member.account)
            .count()
            > 1;
        if several {
            format!(
                "{label} ({})",
                self.book.organization_label(&member.organization)
            )
        } else {
            label
        }
    }

    pub fn label_of(&self, id: &str) -> String {
        self.members
            .iter()
            .find(|member| member.id() == id)
            .map(|member| self.label(member))
            .unwrap_or_else(|| id.to_string())
    }

    pub fn labels(&self, ids: &[String]) -> Vec<String> {
        ids.iter().map(|id| self.label_of(id)).collect()
    }

    /// The members `spec` names: a name, an e-mail address, an account id or the start of
    /// one, with or without `/ORGANIZATION`.
    pub fn matching(&self, spec: &str) -> Result<Vec<&Member>> {
        let wanted = self.book.expand(spec.trim());
        let (account, organization) = match wanted.split_once('/') {
            Some((account, organization)) => (account, Some(organization)),
            None => (wanted.as_str(), None),
        };
        let found: Vec<&Member> = self
            .members
            .iter()
            .filter(|member| {
                !account.is_empty()
                    && member.account.starts_with(account)
                    && organization.is_none_or(|org| member.organization.starts_with(org))
            })
            .collect();
        if found.is_empty() {
            bail!("no account {spec}");
        }
        let accounts: BTreeSet<&str> = found.iter().map(|member| member.account.as_str()).collect();
        if accounts.len() > 1 {
            bail!("{spec} matches several accounts; type more of the id");
        }
        Ok(found)
    }
}

/// Every account and organization the desktop app keeps something for: a chat list, account
/// plugins, or a plugin list.
pub fn members(layout: &Layout) -> Result<Vec<Member>> {
    let Some(root) = layout.desktop_dir.as_ref() else {
        return Ok(Vec::new());
    };
    let mut found = BTreeSet::new();
    for parent in [
        "claude-code-sessions",
        "local-agent-mode-sessions",
        "plugin-list",
    ] {
        for account in desktop::subdirs(&root.join(parent))? {
            let account_id = desktop::name_of(&account);
            // Next to the accounts, this folder holds the skills of every organization.
            if account_id == plugins::SKILLS_DIR {
                continue;
            }
            for organization in desktop::subdirs(&account)? {
                found.insert(Member {
                    account: account_id.clone(),
                    organization: desktop::name_of(&organization),
                });
            }
        }
    }
    Ok(found.into_iter().collect())
}

/// A time a file of the app gives in milliseconds. A value no clock can hold, or one from
/// before these files existed or from the future, is no time: the caller falls back.
pub(crate) fn record_time(millis: i64) -> Option<SystemTime> {
    const YEAR_2000: u64 = 946_684_800_000;
    let millis = u64::try_from(millis)
        .ok()
        .filter(|millis| *millis >= YEAR_2000)?;
    let at = UNIX_EPOCH.checked_add(Duration::from_millis(millis))?;
    let limit = SystemTime::now().checked_add(Duration::from_secs(24 * 60 * 60))?;
    (at <= limit).then_some(at)
}

/// How long ago `at` was, in words.
pub(crate) fn age(at: SystemTime) -> String {
    let millis = |time: SystemTime| {
        time.duration_since(UNIX_EPOCH)
            .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
            .unwrap_or(0)
    };
    crate::ui::ago(millis(at), millis(SystemTime::now()))
}

/// The sentence every plan to make something local carries: who it reaches.
pub(crate) fn reach_warning(people: &People) -> Option<String> {
    if people.members.is_empty() {
        return None;
    }
    let organizations: BTreeSet<&str> = people
        .members
        .iter()
        .map(|member| member.organization.as_str())
        .collect();
    let labels: Vec<String> = people
        .members
        .iter()
        .map(|member| people.label(member))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let scope = if organizations.len() > 1 {
        format!(
            "They belong to {} organizations, and the rules of one of them may not allow it.",
            organizations.len()
        )
    } else {
        "The rules of their organization may not allow it.".to_string()
    };
    Some(format!(
        "It will be used under every account on this machine: {}. {scope}",
        labels.join(", ")
    ))
}
