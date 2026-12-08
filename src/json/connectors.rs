//! `chatkeep claude connectors` and `chatkeep claude plugins` in JSON. An address that may
//! hold a secret is only ever given with that part left out, and marked `url_masked`.

use anyhow::Result;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::SystemTime;

use super::shape;
use crate::claude;
use crate::claude::connectors::args::{
    ConnectorsAction, ConnectorsArgs, PluginsAction, PluginsArgs,
};
use crate::claude::connectors::todo::{self, AccountTodo};
use crate::claude::connectors::{People, cmd, plugins, servers};

type SeenAt = BTreeMap<String, Option<SystemTime>>;

/// The accounts for the connectors: what their chat records are worth as evidence.
fn connector_accounts(overview: &servers::Overview) -> Vec<Value> {
    let people = &overview.people;
    people
        .members
        .iter()
        .map(|member| {
            let id = member.id();
            let found = overview.evidence.get(&id);
            json!({
                "account": member.account,
                "organization": member.organization,
                "organization_name": people.book.organization_name(&member.organization),
                "member": id,
                "label": people.label(member),
                "name": people.book.name(&member.account),
                "email": people.book.email(&member.account),
                "full_name": people.book.full_name(&member.account),
                "signed_in": people.is_signed_in(member),
                "known": found.is_some_and(|found| found.fresh),
                "seen_at": found.and_then(|found| found.newest).map(shape::system_time),
                "records": found.map(|found| found.records),
            })
        })
        .collect()
}

/// The accounts of the desktop app, each with when its list was last saved (`null`: no list).
fn accounts(people: &People, seen_at: &SeenAt) -> Vec<Value> {
    people
        .members
        .iter()
        .map(|member| {
            let id = member.id();
            json!({
                "account": member.account,
                "organization": member.organization,
                "organization_name": people.book.organization_name(&member.organization),
                "member": id,
                "label": people.label(member),
                "name": people.book.name(&member.account),
                "email": people.book.email(&member.account),
                "full_name": people.book.full_name(&member.account),
                "signed_in": people.is_signed_in(member),
                "known": seen_at.contains_key(&id),
                "seen_at": seen_at.get(&id).copied().flatten().map(shape::system_time),
                "records": Value::Null,
            })
        })
        .collect()
}

fn connector(row: &servers::Row) -> Value {
    let removable = row
        .claude_code_servers()
        .iter()
        .any(|server| server.removable);
    let remove_blocked = match (row.in_claude_code(), row.local.first()) {
        (Some(_), _) if removable => None,
        (Some(server), _) => Some(format!(
            "The name {} holds characters chatkeep does not hand to Claude Code. Remove it yourself with claude mcp remove.",
            server.name
        )),
        (None, Some(server)) => Some(format!(
            "Set up in the {}. Remove it in the Claude app.",
            server.source.label()
        )),
        (None, None) => Some("Not local on this machine.".to_string()),
    };
    json!({
        "key": row.key,
        "name": row.name,
        "url": row.address.as_ref().map(|address| address.shown.clone()),
        "url_masked": row.needs_typed_url(),
        "built_in": row.built_in,
        "accounts": row.accounts.iter().map(|seen| json!({
            "member": seen.member,
            "name": seen.name,
            "uuid": seen.uuid,
            "seen_at": seen.seen_at.map(shape::system_time),
        })).collect::<Vec<_>>(),
        "missing_in": row.missing_in,
        "duplicate_in": row.duplicate_in(),
        "local": row.local.iter().map(|server| json!({
            "name": server.name,
            "source": server.source.word(),
            "transport": server.transport,
            "removable": server.removable,
        })).collect::<Vec<_>>(),
        "suggested_name": row.suggested_name(),
        "can_make_local": row.blocked().is_none(),
        "make_local_blocked": row.blocked(),
        "needs_url": row.blocked().is_none() && row.needs_typed_url(),
        "can_remove_local": removable,
        "remove_local_blocked": remove_blocked,
    })
}

fn connector_list(overview: &servers::Overview) -> Value {
    json!({
        "accounts": connector_accounts(overview),
        "connectors": overview.rows.iter().map(connector).collect::<Vec<_>>(),
        "claude_command": overview.cli.as_deref().map(shape::path),
    })
}

fn plugin(row: &plugins::Row) -> Value {
    json!({
        "key": row.key,
        "name": row.name,
        "install_name": row.install_name,
        "title": row.title(),
        "marketplace": row.marketplace,
        "kind": row.kind,
        "upstream_url": row.upstream,
        "accounts": row.accounts.iter().map(|seen| json!({
            "member": seen.member,
            "enabled": seen.enabled,
            "cached": seen.cached.is_some(),
        })).collect::<Vec<_>>(),
        "missing_in": row.missing_in,
        "local": row.local.as_ref().map(|local| json!({
            "id": local.id,
            "marketplace": local.marketplace,
            "version": local.version,
            "enabled": local.enabled,
        })),
        "sources": row.origins().iter().map(|origin| origin.word()).collect::<Vec<_>>(),
        "can_make_local": row.blocked().is_none(),
        "make_local_blocked": row.blocked(),
        "can_remove_local": row.can_remove(),
        "remove_local_blocked": (!row.can_remove()).then_some("Not installed on this machine."),
    })
}

fn plugin_list(overview: &plugins::Overview) -> Value {
    json!({
        "accounts": accounts(&overview.people, &overview.seen_at),
        "plugins": overview.rows.iter().map(plugin).collect::<Vec<_>>(),
        "skills": {
            "local": overview.local_skills,
            "accounts": overview.skills.iter().map(|skills| json!({
                "member": skills.member,
                "total": skills.total,
                "own": skills.own,
            })).collect::<Vec<_>>(),
        },
        "claude_command": overview.cli.as_deref().map(shape::path),
    })
}

fn todo_list(accounts: &[AccountTodo], unknown: &[String]) -> Value {
    json!({
        "accounts": accounts.iter().map(|account| json!({
            "account": account.member.account,
            "organization": account.member.organization,
            "member": account.member.id(),
            "label": account.label,
            "signed_in": account.signed_in,
            "items": account.items.iter().map(|item| json!({
                "action": item.action.word(),
                "kind": item.kind.word(),
                "name": item.name,
                "url": item.url,
                "url_masked": item.url_masked,
                "reason": item.reason,
                "steps": item.steps,
                "web_url": item.web_url,
                "app_url": item.app_url,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "unknown_accounts": unknown,
    })
}

fn with(mut value: Value, extra: Value) -> Value {
    if let (Some(object), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, item) in extra {
            object.insert(key.clone(), item.clone());
        }
    }
    value
}

pub fn connectors(rt: &claude::Runtime, args: ConnectorsArgs) -> Result<Value> {
    let overview = servers::Overview::load(rt)?;
    let plan = match args.action() {
        ConnectorsAction::Ls => return Ok(connector_list(&overview)),
        ConnectorsAction::Todo(args) => {
            let wanted = cmd::todo_members(&overview.people, &args)?;
            let accounts = cmd::only(
                todo::build(&overview.people, Some(&overview), None),
                wanted.as_deref(),
            );
            return Ok(todo_list(&accounts, &overview.unknown()));
        }
        ConnectorsAction::MakeLocal(args) => servers::plan_make_local(&overview, &args)?,
        ConnectorsAction::RemoveLocal(args) => {
            servers::plan_remove_local(&overview, args.name.as_deref().unwrap_or_default())?
        }
    };
    let cli = cmd::cli_for(rt, plan.nothing, overview.cli.as_deref())?;
    let report = servers::apply(rt, cli.as_ref(), &plan)?;
    Ok(with(
        shape::report(plan.title, &report),
        json!({
            "local_name": plan.local_name,
            "command": (!plan.command.is_empty()).then(|| plan.command.clone()),
            "affected_accounts": plan.affected,
            "next_step": plan.next_step.as_ref().filter(|_| !plan.nothing),
            "claude_command": overview.cli.as_deref().map(shape::path),
        }),
    ))
}

pub fn plugins(rt: &claude::Runtime, args: PluginsArgs) -> Result<Value> {
    let overview = plugins::Overview::load(rt)?;
    let plan = match args.action() {
        PluginsAction::Ls => return Ok(plugin_list(&overview)),
        PluginsAction::Todo(args) => {
            let wanted = cmd::todo_members(&overview.people, &args)?;
            let accounts = cmd::only(
                todo::build(&overview.people, None, Some(&overview)),
                wanted.as_deref(),
            );
            return Ok(todo_list(&accounts, &overview.unknown()));
        }
        PluginsAction::MakeLocal(args) => {
            let name = args.name.as_deref().unwrap_or_default();
            plugins::plan_make_local(rt, &overview, name, args.from)?
        }
        PluginsAction::RemoveLocal(args) => {
            plugins::plan_remove_local(rt, &overview, args.name.as_deref().unwrap_or_default())?
        }
    };
    let cli = cmd::cli_for(rt, plan.nothing, overview.cli.as_deref())?;
    let report = plugins::apply(rt, cli.as_ref(), &plan)?;
    Ok(with(
        shape::report(plan.title, &report),
        json!({
            "plugin": plan.plugin,
            "commands": plan.commands,
            "source": plan.origin.as_ref().map(|origin| origin.word()),
            "affected_accounts": plan.affected,
            "claude_command": overview.cli.as_deref().map(shape::path),
        }),
    ))
}
