//! The Claude Code side of `--json`.

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::path::PathBuf;

use super::{finished, settle, shape, split_value};
use crate::claude::identity::{Book, Seen};
use crate::claude::stats::Tokens;
use crate::claude::store::{self, Project, Session};
use crate::claude::{
    self, accounts, autosync, doctor, identity, index, stats, sync, transfer, view,
};
use crate::claude_cmd;
use crate::cli::{
    self, AccountsAction, ClaudeCacheAction, ClaudeCommand, Command, SplitArgs, SyncAction,
    SyncAutoAction,
};
use crate::engine::Report;

pub fn perform(rt: &claude::Runtime, command: Command) -> Result<Value> {
    match command {
        Command::Ls(args) => {
            let rt = if args.fresh { rt.fresh() } else { rt.clone() };
            match args.id {
                Some(id) => detail(&rt, &id),
                None => list(&rt),
            }
        }
        Command::Stats(args) => {
            let rt = if args.fresh { rt.fresh() } else { rt.clone() };
            Ok(stats_value(&stats::collect(&rt)?))
        }
        Command::Split(args) => split(rt, args),
        Command::Claude(cli::ClaudeArgs { command }) => match command {
            ClaudeCommand::Accounts(cli::AccountsArgs {
                action: AccountsAction::Ls,
            }) => account_list(rt),
            ClaudeCommand::Accounts(cli::AccountsArgs {
                action: AccountsAction::Doctor,
            }) => checkup(rt),
            ClaudeCommand::Cache(cli::ClaudeCacheArgs {
                action: ClaudeCacheAction::Stats,
            }) => cache_stats(rt),
            ClaudeCommand::Connectors(args) => super::connectors::connectors(rt, args),
            ClaudeCommand::Plugins(args) => super::connectors::plugins(rt, args),
            ClaudeCommand::Gateway(args) => super::gateway::gateway(rt, args),
            ClaudeCommand::Sync(cli::SyncArgs {
                action: Some(SyncAction::Profiles),
                ..
            }) => profiles(rt),
            ClaudeCommand::Sync(cli::SyncArgs {
                action: Some(SyncAction::Log(args)),
                ..
            }) => log(rt, args.last),
            ClaudeCommand::Sync(cli::SyncArgs {
                action: Some(SyncAction::Auto(args)),
                ..
            }) => auto(rt, &args.action),
            ClaudeCommand::Sync(cli::SyncArgs {
                action: Some(SyncAction::Pending(args)),
                ..
            }) => pending(rt, args.profile.as_deref()),
            ClaudeCommand::Sync(cli::SyncArgs {
                action: Some(SyncAction::Items(args)),
                ..
            }) => items(rt, args.profile.as_deref()),
            ClaudeCommand::Sync(cli::SyncArgs {
                action: Some(SyncAction::RestoreEnvironments(args)),
                ..
            }) => restore_environments(rt, args.backup.as_deref()),
            command => finished(claude_cmd::perform(
                rt,
                Command::Claude(cli::ClaudeArgs { command }),
            )?),
        },
        command => finished(claude_cmd::perform(rt, command)?),
    }
}

fn project(project: &Project) -> Value {
    let destination = match &project.path {
        None => "none",
        Some(_) if project.destination_missing() => "missing",
        Some(_) => "present",
    };
    json!({
        "tool": "claude",
        "id": project.slug,
        "kind": "project",
        "name": view::name(project),
        "path": project.path.as_deref().map(shape::path),
        "uri": Value::Null,
        "storage_dir": shape::path(&project.dir),
        "install": Value::Null,
        "profile": Value::Null,
        "profile_label": Value::Null,
        "chats": project.sessions.len(),
        "subagents": project.subagents(),
        "archived": Value::Null,
        "size_bytes": project.size,
        "last_active": project
            .sessions
            .iter()
            .filter_map(|session| session.modified)
            .max()
            .map(shape::system_time),
        "destination": destination,
        "destination_missing": project.destination_missing(),
        "memory_files": project.memory_files,
    })
}

fn list(rt: &claude::Runtime) -> Result<Value> {
    let mut projects = store::discover(rt)?;
    view::sort(&mut projects);
    Ok(json!({
        "index_as_of": Value::Null,
        "index_refreshing": false,
        "projects": projects.iter().map(project).collect::<Vec<_>>(),
    }))
}

fn tokens(tokens: &Tokens) -> Value {
    json!({
        "input": tokens.input,
        "output": tokens.output,
        "cache_write": tokens.cache_write,
        "cache_read": tokens.cache_read,
    })
}

fn session(found: &Project, session: &Session) -> Result<Value> {
    let usage = match &session.facts {
        Some(facts) => facts.usage.clone(),
        None => stats::read_usage(&session.transcript)?,
    };
    Ok(json!({
        "id": session.id,
        "title": store::title(found, session),
        "created_at": Value::Null,
        "updated_at": session.modified.map(shape::system_time),
        "archived": Value::Null,
        "subagent": false,
        "model": usage.model(),
        "tokens": tokens(&usage.tokens),
        "subagents": session.subagents,
        "size_bytes": session.size,
        "cwd": session.cwd,
        "transcript": shape::path(&session.transcript),
    }))
}

fn detail(rt: &claude::Runtime, id: &str) -> Result<Value> {
    let projects = store::discover(rt)?;
    let found = store::find(&projects, rt, id)
        .with_context(|| format!("no Claude Code project matches {id}"))?;
    let chats = found
        .sessions
        .iter()
        .map(|item| session(found, item))
        .collect::<Result<Vec<_>>>()?;
    let last_active = found
        .sessions
        .iter()
        .filter_map(|session| session.modified)
        .max()
        .map(shape::system_time);
    Ok(json!({
        "index_as_of": Value::Null,
        "index_refreshing": false,
        "details": [{
            "project": project(found),
            "last_active": last_active,
            "chats": chats,
        }],
    }))
}

fn stats_value(found: &stats::Stats) -> Value {
    let named = |items: &[stats::Named], unit: &str| -> Vec<Value> {
        items
            .iter()
            .map(|item| json!({"name": item.name, unit: item.value}))
            .collect()
    };
    json!({
        "projects": found.projects,
        "missing": found.missing,
        "sessions": found.sessions,
        "subagents": found.subagents,
        "memory_files": found.memory_files,
        "size_bytes": found.size,
        "tokens": tokens(&found.tokens),
        "subagent_tokens": tokens(&found.subagent_tokens),
        "models": shape::counted(&found.models, "model", "sessions"),
        "per_month": found.per_month.iter().map(|(month, count)| json!({
            "month": month,
            "sessions": count,
        })).collect::<Vec<_>>(),
        "busiest": named(&found.busiest, "sessions"),
        "largest": named(&found.largest, "size_bytes"),
    })
}

fn split(rt: &claude::Runtime, args: SplitArgs) -> Result<Value> {
    let source = args.source.context("split needs the project to split")?;
    let targets: Vec<PathBuf> = args.targets.iter().map(PathBuf::from).collect();
    let projects = store::discover(rt)?;
    let found = store::find(&projects, rt, &source)
        .with_context(|| format!("no Claude Code project matches {source}"))?;
    let suggested = transfer::suggest_split(rt, found, &targets)?;
    let suggestion = cli::with_assignments(suggested.clone(), &args.assign, &targets, |path| {
        rt.resolve_path(path)
    })?;
    let (assigned, warnings) = settle(&suggestion, rt.dry_run)?;
    let mut report = transfer::split(rt, found, &targets, &assigned, args.move_chats)?;
    report.warnings.splice(0..0, warnings);
    Ok(split_value(
        "Split (Claude Code)",
        &report,
        &suggested,
        &assigned,
        |path| rt.resolve_path(path),
    ))
}

/// Who an account is, as far as chatkeep knows.
fn person(book: &Book, account: &str) -> Value {
    json!({
        "account": account,
        "label": book.label(account),
        "name": book.name(account),
        "email": book.email(account),
        "full_name": book.full_name(account),
    })
}

fn account_list(rt: &claude::Runtime) -> Result<Value> {
    let listings = accounts::listings(&rt.layout)?;
    let known = accounts::known_sessions(rt)?;
    let book = identity::book(rt)?;
    // The accounts are listed also when the processes cannot be looked at: then whether the
    // app runs, and what it has open, is not known. A sync still refuses to run so.
    let app = match sync::open_app(rt) {
        Ok(app) => json!({
            "running": app.running,
            "open": app.open,
            // Quit means nothing is open; running without an `open` means the log does not say.
            "open_known": !app.running || app.open.is_some(),
            "error": Value::Null,
        }),
        Err(err) => json!({
            "running": Value::Null,
            "open": Value::Null,
            "open_known": false,
            "error": format!("{err:#}"),
        }),
    };
    Ok(json!({
        "app": app,
        "accounts": listings.iter().map(|listing| {
            let mut value = person(&book, &listing.account);
            if let Some(object) = value.as_object_mut() {
                object.insert("organization".to_string(), json!(listing.organization));
                object.insert(
                    "organization_name".to_string(),
                    json!(book.organization_name(&listing.organization)),
                );
                object.insert("member".to_string(), json!(listing.label()));
                object.insert("chats".to_string(), json!(listing.sessions.len()));
                object.insert("on_disk".to_string(), json!(accounts::on_disk(listing, &known)));
                object.insert("signed_in".to_string(), json!(listing.current));
                object.insert("dir".to_string(), json!(shape::path(&listing.dir)));
            }
            value
        }).collect::<Vec<_>>(),
    }))
}

fn seen(book: &Book, found: Option<&Seen>) -> Value {
    let Some(found) = found else {
        return Value::Null;
    };
    let organization_name = found.organization_name.as_deref().or_else(|| {
        found
            .organization
            .as_deref()
            .and_then(|id| book.organization_name(id))
    });
    json!({
        "account": found.account,
        "label": book.label(&found.account),
        "email": found.email,
        "full_name": book.full_name(&found.account),
        "organization": found.organization,
        "organization_name": organization_name,
    })
}

/// An account as the desktop app's storage describes it.
fn stored(book: &Book, found: &Seen) -> Value {
    json!({
        "account": found.account,
        "label": book.label(&found.account),
        "email": found.email,
        "full_name": found.full_name,
        "organizations": found
            .memberships
            .iter()
            .map(|organization| json!({"id": organization.id, "name": organization.name}))
            .collect::<Vec<_>>(),
    })
}

fn checkup(rt: &claude::Runtime) -> Result<Value> {
    let found = doctor::checkup(rt, doctor::cli_on_path())?;
    let book = identity::book(rt)?;
    let desktop = found.desktop.as_deref().map(|account| {
        let mut value = person(&book, account);
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "organizations".to_string(),
                json!(found.desktop_organizations),
            );
            object.insert(
                "organization_names".to_string(),
                json!(
                    found
                        .desktop_organizations
                        .iter()
                        .map(|id| book.organization_name(id))
                        .collect::<Vec<_>>()
                ),
            );
        }
        value
    });
    Ok(json!({
        "desktop_app": found.desktop_app,
        "desktop": desktop,
        "session": seen(&book, found.session.as_ref()),
        "login": seen(&book, found.login.as_ref()),
        "app_storage": found
            .app_storage
            .iter()
            .map(|account| stored(&book, account))
            .collect::<Vec<_>>(),
        "claude_command": found.cli.as_deref().map(shape::path),
        "stale_caches": found.stale,
        "findings": doctor::conclusions(&found, &book)
            .into_iter()
            .map(|(level, text)| json!({"level": level, "text": text}))
            .collect::<Vec<_>>(),
    }))
}

fn cache_stats(rt: &claude::Runtime) -> Result<Value> {
    let home = &rt.layout.chatkeep_home;
    let path = index::db_path(home);
    let size: u64 = index::files(home)
        .iter()
        .filter_map(|file| std::fs::metadata(file).ok())
        .map(|meta| meta.len())
        .sum();
    let counts = if rt.cache {
        index::Cache::open_existing(home)?
            .map(|cache| cache.counts())
            .transpose()?
    } else {
        None
    };
    Ok(json!({
        "enabled": rt.cache,
        "exists": path.exists(),
        "path": shape::path(&path),
        "size_bytes": size,
        "transcripts": counts.as_ref().map(|counts| counts.transcripts),
        "refreshed_at": counts.as_ref().and_then(|counts| counts.refreshed_at).and_then(shape::millis),
        "schema": counts.as_ref().map(|counts| counts.schema),
    }))
}

/// Whether the background sync is set up and running.
fn auto_status(rt: &claude::Runtime) -> Result<Value> {
    let installed = autosync::installed()?;
    let running = autosync::running()?;
    let state = match (installed, running) {
        (true, true) => "on",
        (true, false) => "stopped",
        (false, _) => "off",
    };
    Ok(json!({
        "state": state,
        "installed": installed,
        "running": running,
        "log_path": shape::path(&sync::log_path(&rt.layout.chatkeep_home)),
    }))
}

fn profiles(rt: &claude::Runtime) -> Result<Value> {
    let config = sync::load(&rt.layout.chatkeep_home)?;
    let signed_in = accounts::current(&rt.layout);
    let book = identity::book(rt)?;
    let profiles: Vec<Value> = config
        .profiles
        .iter()
        .map(|(name, profile)| {
            let members: Vec<Value> = profile
                .accounts
                .iter()
                .map(|member| {
                    let (account, organization) = match member.split_once('/') {
                        Some((account, organization)) => (account, Some(organization)),
                        None => (member.as_str(), None),
                    };
                    let mut value = person(&book, account);
                    if let Some(object) = value.as_object_mut() {
                        object.insert("organization".to_string(), json!(organization));
                        object.insert(
                            "organization_name".to_string(),
                            json!(organization.and_then(|id| book.organization_name(id))),
                        );
                        object.insert("member".to_string(), json!(member));
                        object.insert(
                            "signed_in".to_string(),
                            json!(
                                signed_in
                                    .as_deref()
                                    .is_some_and(|current| member.starts_with(current))
                            ),
                        );
                    }
                    value
                })
                .collect();
            json!({"name": name, "accounts": members})
        })
        .collect();
    Ok(json!({
        "profiles": profiles,
        "auto": auto_status(rt)?,
    }))
}

/// An environment as the app shows it: where a session starts, and with what.
fn environment(summary: &sync::Summary) -> Value {
    let folder_settings: serde_json::Map<String, Value> = summary
        .folder_settings
        .iter()
        .map(|(folder, setting)| {
            (
                folder.clone(),
                json!({"worktree": setting.worktree, "branch": setting.branch}),
            )
        })
        .collect();
    json!({
        "name": summary.name,
        "target": summary.target,
        "cwd": summary.cwd,
        "folders": summary.folders,
        "folder_settings": folder_settings,
        "model": summary.model,
        "effort": summary.effort,
        "worktree": summary.worktree,
        "fast_mode": summary.fast_mode,
        "last_used": summary.last_used.and_then(shape::millis),
    })
}

/// An environment whose accounts hold different versions.
fn conflict(conflict: &sync::Conflict) -> Value {
    json!({
        "key": conflict.key,
        "kind": sync::Kind::Environment.word(),
        "title": conflict.title,
        "agreed_before": conflict.agreed_before,
        "waits": conflict.waits,
        "differs": conflict.differs,
        "also_changes": conflict.also_changes,
        "fingerprint": conflict.fingerprint,
        "versions": conflict.versions.iter().map(|version| json!({
            "accounts": version.accounts,
            "environment": environment(&version.summary),
        })).collect::<Vec<_>>(),
    })
}

/// What waits, per profile: for a decision, the chats, scheduled tasks and environments one
/// account deleted and the environments whose accounts hold different versions; for the
/// desktop app, the changes that are ready. A profile that cannot be read says why instead of
/// hiding the others.
fn pending(rt: &claude::Runtime, name: Option<&str>) -> Result<Value> {
    let config = sync::load(&rt.layout.chatkeep_home)?;
    let profiles: Vec<Value> = match sync::selected(&config, name) {
        Ok(selected) => selected,
        Err(_) if name.is_none() => Vec::new(),
        Err(err) => return Err(err),
    }
    .into_iter()
    .map(|(name, profile)| match sync::plan(rt, &name, &profile) {
        Ok(mut plan) => {
            plan.examine(None);
            json!({
            "name": name,
            "error": Value::Null,
            "chats": plan.pending().iter().map(|chat| json!({
                "kind": chat.kind.word(),
                "chat": chat.chat,
                "title": (!chat.title.is_empty()).then(|| chat.title.clone()),
                "deleted_in": chat.deleted_in,
                "listed_in": chat.listed_in,
                "remove_waits": chat.remove_waits,
                "environment": chat.environment.as_ref().map(environment),
            })).collect::<Vec<_>>(),
            "conflicts": plan.conflicts.iter().map(conflict).collect::<Vec<_>>(),
            "waiting": plan.waiting().iter().map(|waiting| json!({
                "account": waiting.account,
                "changes": waiting.changes,
                "reason": waiting.reason.word(),
            })).collect::<Vec<_>>(),
            })
        }
        Err(err) => json!({
            "name": name,
            "error": format!("{err:#}"),
            "chats": [],
            "conflicts": [],
            "waiting": [],
        }),
    })
    .collect();
    Ok(json!({"profiles": profiles}))
}

/// One chat, scheduled task or environment of a profile, with how every member holds it.
fn item(item: &sync::Item) -> Value {
    let mut value = json!({
        "kind": item.kind.word(),
        "key": item.key,
        "title": (!item.title.is_empty()).then(|| item.title.clone()),
        "status": item.status.word(),
        "waits": item.waits.iter().map(|reason| reason.word()).collect::<Vec<_>>(),
        "changed_at": item.changed_at.map(shape::system_time),
        "accounts": item.accounts.iter().map(|account| {
            let mut value = json!({
                "account": account.account,
                "state": account.holding.word(),
            });
            if item.kind == sync::Kind::Task
                && let Some(object) = value.as_object_mut()
            {
                object.insert("enabled".to_string(), json!(account.enabled));
                object.insert("cloud_linked".to_string(), json!(account.cloud_linked));
            }
            value
        }).collect::<Vec<_>>(),
    });
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    match item.kind {
        sync::Kind::Chat => {
            object.insert("folder".to_string(), json!(item.folder));
        }
        sync::Kind::Task => {
            object.insert(
                "schedule".to_string(),
                json!({
                    "cron": item.cron,
                    "fire_at": item.fire_at.and_then(shape::millis),
                }),
            );
            object.insert("enabled".to_string(), json!(item.enabled));
            object.insert(
                "last_run".to_string(),
                json!(item.last_run.as_deref().and_then(shape::rfc3339)),
            );
            object.insert("imported_from".to_string(), json!(item.imported_from));
        }
        sync::Kind::Environment => {
            object.insert(
                "environment".to_string(),
                item.environment
                    .as_ref()
                    .map(environment)
                    .unwrap_or(Value::Null),
            );
            object.insert("renamed_from".to_string(), json!(item.renamed_from));
        }
    }
    value
}

/// Every chat, scheduled task and environment of each profile, one list per kind, with how
/// every member holds it and where it stands. It comes from the same plan as a sync and
/// `claude sync pending`, and writes nothing. A profile that cannot be read says why instead
/// of hiding the others.
fn items(rt: &claude::Runtime, name: Option<&str>) -> Result<Value> {
    let config = sync::load(&rt.layout.chatkeep_home)?;
    let profiles: Vec<Value> = match sync::selected(&config, name) {
        Ok(selected) => selected,
        Err(_) if name.is_none() => Vec::new(),
        Err(err) => return Err(err),
    }
    .into_iter()
    .map(|(name, profile)| {
        let found = sync::plan(rt, &name, &profile)
            .map(|plan| (plan.items(), plan.environments_error.clone()));
        let (error, found, environments_error) = match found {
            Ok((found, unreadable)) => (Value::Null, found, unreadable),
            Err(err) => (json!(format!("{err:#}")), Vec::new(), None),
        };
        let of = |kind: sync::Kind| {
            found
                .iter()
                .filter(|found| found.kind == kind)
                .map(item)
                .collect::<Vec<_>>()
        };
        json!({
            "name": name,
            "error": error,
            "accounts": profile.accounts,
            "chats": of(sync::Kind::Chat),
            "tasks": of(sync::Kind::Task),
            "environments": of(sync::Kind::Environment),
            "environments_error": environments_error,
        })
    })
    .collect();
    Ok(json!({"profiles": profiles}))
}

/// The report of putting a backup of the app's page storage back, with the backup itself:
/// where it is, when it was taken, and where what it replaced is kept.
fn restore_environments(rt: &claude::Runtime, expected: Option<&str>) -> Result<Value> {
    let (report, backup) = sync::restore_environments(rt, expected)?;
    let mut value = shape::report("Restore environments (Claude Code)", &report);
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "backup".to_string(),
            json!({
                "id": backup.id,
                "path": shape::path(&backup.path),
                "taken_at": backup.taken_at.and_then(|at| shape::rfc3339(&at.to_rfc3339())),
                "kept_path": backup.kept.as_deref().map(shape::path),
            }),
        );
    }
    Ok(value)
}

fn log(rt: &claude::Runtime, last: usize) -> Result<Value> {
    let mut rows = sync::read_log(&rt.layout.chatkeep_home)?;
    let skip = rows.len().saturating_sub(last.max(1));
    let rows = rows.split_off(skip);
    let text = |value: &String| (!value.is_empty()).then(|| value.clone());
    Ok(json!({
        "entries": rows.iter().map(|entry| json!({
            "at": shape::rfc3339(&entry.at),
            "profile": text(&entry.profile),
            "action": entry.action,
            "chat": text(&entry.chat),
            "title": text(&entry.title),
            "account": text(&entry.account),
            "kind": if entry.kind.is_empty() { "chat" } else { entry.kind.as_str() },
            "source": entry.source,
            "changed": entry.changed,
            "times": entry.times,
        })).collect::<Vec<_>>(),
    }))
}

fn auto(rt: &claude::Runtime, action: &SyncAutoAction) -> Result<Value> {
    let mut report = Report::default();
    let title = match action {
        SyncAutoAction::Status => return auto_status(rt),
        SyncAutoAction::On => {
            let config = sync::load(&rt.layout.chatkeep_home)?;
            sync::selected(&config, None)?;
            let path = autosync::enable()?;
            report
                .applied
                .push(format!("background sync is on ({})", shape::path(&path)));
            "Background sync on"
        }
        SyncAutoAction::Off => {
            if autosync::disable()? {
                report.applied.push("background sync is off".to_string());
            } else {
                report
                    .skipped
                    .push("background sync was not on".to_string());
            }
            "Background sync off"
        }
    };
    let mut value = shape::report(title, &report);
    if let Some(object) = value.as_object_mut() {
        object.insert("auto".to_string(), auto_status(rt)?);
    }
    Ok(value)
}
