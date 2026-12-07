//! `chatkeep claude gateway` in JSON. No secret is ever part of it: the Keychain items are
//! only written and read, never shown.

use anyhow::Result;
use serde_json::{Value, json};

use super::shape;
use crate::claude;
use crate::claude::connectors::address;
use crate::claude::gateway::args::{AddressAction, GatewayAction, GatewayArgs, LogAction};
use crate::claude::gateway::cmd::{LogView, NEXT_STEP};
use crate::claude::gateway::local::{self, Status};
use crate::claude::gateway::ops::{self, Overview};
use crate::claude::gateway::service;
use crate::claude::gateway::store::{self, Connector};
use crate::claude::gateway::traffic;
use crate::claude::gateway::{app, names};
use crate::engine::Report;

fn connector(overview: &Overview, connector: &Connector) -> Value {
    let prefix = overview.prefix(connector);
    let tools: Vec<Value> = names::tool_names(&prefix, connector)
        .into_iter()
        .map(|(tool, exposed)| {
            let definition = connector
                .tools
                .iter()
                .find(|item| item.get("name").and_then(Value::as_str) == Some(tool.as_str()));
            let text = |key: &str| {
                definition
                    .and_then(|item| item.get(key))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            };
            json!({
                "name": tool,
                "exposed_name": exposed,
                "title": text("title"),
                "description": text("description"),
                "enabled": connector.tool_enabled(&tool),
            })
        })
        .collect();
    let enabled = tools
        .iter()
        .filter(|tool| tool["enabled"] == json!(true))
        .count();
    let shown = address::address(&connector.url);
    json!({
        "key": connector.key,
        "name": connector.name,
        "url": connector.url,
        "url_shown": shown.shown,
        "url_masked": shown.masked,
        "prefix": prefix,
        "auth": connector.auth.word(),
        "state": connector.state.word(),
        "enabled": connector.enabled,
        "listed": connector.listed(),
        "added_at": shape::rfc3339(&connector.added_at),
        "tools_total": tools.len(),
        "tools_enabled": enabled,
        "tools_read_at": connector.tools_read_at.as_deref().and_then(shape::rfc3339),
        "tools": tools,
        "last_error": connector.last_error.as_ref().map(|error| json!({
            "at": shape::rfc3339(&error.at),
            "reason": error.reason,
            "message": error.message,
        })),
        "sign_in": connector.oauth.as_ref().map(|client| json!({
            "issuer": client.issuer,
            "client_id": client.client_id,
            "scopes": client.scopes,
            "resource": client.resource,
            "token_endpoint": client.token_endpoint,
            "renewable": client.renewable,
        })),
        "also_in_claude": overview.also_in.get(&connector.key).map(|found| {
            found.iter().map(|seen| json!({
                "member": seen.member,
                "label": seen.label,
                "name": seen.name,
            })).collect::<Vec<_>>()
        }).unwrap_or_default(),
    })
}

fn list(rt: &claude::Runtime) -> Result<Value> {
    let overview = Overview::load(rt)?;
    Ok(json!({
        "store_path": shape::path(&store::path(&rt.layout.chatkeep_home)),
        "keychain": overview.keychain,
        "connectors": overview
            .store
            .connectors
            .iter()
            .map(|item| connector(&overview, item))
            .collect::<Vec<_>>(),
    }))
}

fn with(mut value: Value, extra: Value) -> Value {
    if let (Some(object), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, item) in extra {
            object.insert(key.clone(), item.clone());
        }
    }
    value
}

/// The report of a change to one connector, with the connector as it is afterwards (in a
/// dry run: as it would be). A connector that is not in the store, as after `remove` or
/// before `add`, gets the prefix it has or would have.
fn changed(
    rt: &claude::Runtime,
    title: &str,
    report: &Report,
    item: Option<&Connector>,
) -> Result<Value> {
    let mut overview = Overview::load(rt)?;
    if let Some(item) = item
        && !overview.prefixes.contains_key(&item.key)
    {
        let mut store = overview.store.clone();
        store.connectors.push(item.clone());
        overview.prefixes = names::prefixes(&store);
    }
    Ok(with(
        shape::report(title, report),
        json!({"connector": item.map(|item| connector(&overview, item))}),
    ))
}

pub fn gateway(rt: &claude::Runtime, args: GatewayArgs) -> Result<Value> {
    match args.action() {
        GatewayAction::Ls => list(rt),
        GatewayAction::Add(args) => {
            let (report, item) = ops::add(rt, &args)?;
            let next = match item.state {
                store::State::Ready => None,
                _ => Some(match item.auth {
                    store::Auth::Key => format!(
                        "Give Chatkeep the key: chatkeep claude gateway set-key {}, with the key on stdin.",
                        item.key
                    ),
                    _ => format!("Sign in: chatkeep claude gateway sign-in {}.", item.key),
                }),
            };
            Ok(with(
                changed(rt, "Gateway add", &report, Some(&item))?,
                json!({"next_step": next}),
            ))
        }
        GatewayAction::Rename(args) => {
            let (report, item) = ops::rename(rt, &args.key, &args.name)?;
            changed(rt, "Gateway rename", &report, Some(&item))
        }
        GatewayAction::Remove(args) => {
            let (report, item) = ops::remove(rt, &args.key)?;
            let shown = rt.dry_run.then_some(&item);
            changed(rt, "Gateway remove", &report, shown)
        }
        GatewayAction::On(args) => {
            let (report, item) = ops::switch(rt, &args.key, true)?;
            changed(rt, "Gateway on", &report, Some(&item))
        }
        GatewayAction::Off(args) => {
            let (report, item) = ops::switch(rt, &args.key, false)?;
            changed(rt, "Gateway off", &report, Some(&item))
        }
        GatewayAction::Tools(args) => {
            let (report, item) = ops::tools(rt, &args)?;
            changed(rt, "Gateway tools", &report, Some(&item))
        }
        GatewayAction::SignIn(args) => {
            let (report, item, done) = ops::sign_in(rt, &args.key, args.wait, &|_| {})?;
            Ok(with(
                changed(rt, "Gateway sign-in", &report, Some(&item))?,
                json!({"authorization": {
                    "issuer": done.issuer,
                    "scopes": done.scopes,
                    "reused_registration": done.reused,
                    "renewable": done.renewable,
                }}),
            ))
        }
        GatewayAction::SetKey(args) => {
            let (report, item) = ops::set_key(rt, &args.key)?;
            changed(rt, "Gateway set-key", &report, Some(&item))
        }
        GatewayAction::SignOut(args) => {
            let (report, item) = ops::sign_out(rt, &args.key)?;
            changed(rt, "Gateway sign-out", &report, Some(&item))
        }
        GatewayAction::Refresh(args) => {
            let done = ops::refresh(rt, args.key.as_deref())?;
            Ok(json!({
                "connectors": done.iter().map(|item| json!({
                    "key": item.key,
                    "name": item.name,
                    "ok": item.failure.is_none(),
                    "tools_total": item.tools,
                    "error": item.error(),
                    "reason": item.failure.as_ref().map(|failure| failure.reason()),
                })).collect::<Vec<_>>(),
            }))
        }
        GatewayAction::Uninstall(_) => {
            let changed = app::uninstall(&rt.layout, &rt.layout.chatkeep_home, rt.dry_run)?;
            let next = (!rt.dry_run && !changed.report.applied.is_empty()).then_some(NEXT_STEP);
            Ok(with(
                shape::report("Gateway uninstall", &changed.report),
                json!({
                    "config_path": changed.config.as_deref().map(shape::path),
                    "backup_path": changed.backup.as_deref().map(shape::path),
                    "next_step": next,
                }),
            ))
        }
        GatewayAction::Address(args) => address(rt, args.action()),
        GatewayAction::Log(args) => match &args.action {
            Some(LogAction::Clear(_)) => Ok(with(
                shape::report(
                    "Gateway log clear",
                    &traffic::clear_report(&rt.layout.chatkeep_home, rt.dry_run)?,
                ),
                json!({"path": shape::path(&traffic::path(&rt.layout.chatkeep_home))}),
            )),
            None => {
                let view = LogView::load(rt, &args)?;
                Ok(json!({
                    "path": shape::path(&view.path),
                    "total": view.total,
                    "shown": view.entries.len(),
                    "entries": view.entries,
                }))
            }
        },
        GatewayAction::Serve(_) => anyhow::bail!("gateway serve has no JSON output"),
    }
}

/// The address and its background service. Only `show` gives the whole address: the writes
/// leave the key out.
fn address_status(status: &Status, whole: bool) -> Value {
    let service = &status.service;
    let address = status.address.as_ref();
    let mut fields = json!({
        "settings_path": shape::path(&status.settings_path),
        "address": address.map(|address| {
            let mut shown = json!({
                "port": address.port,
                "made_at": shape::rfc3339(&address.made_at),
            });
            if whole {
                shown["url"] = json!(address.url());
            }
            shown
        }),
        "service": {
            "label": service::LABEL,
            "available": service.available,
            "agent_path": service.agent_path.as_deref().map(shape::path),
            "installed": service.installed,
            "running": service.running,
            "version": service.version,
            "this_version": env!("CARGO_PKG_VERSION"),
        },
    });
    if whole {
        fields["claude_code_command"] = json!(address.map(local::claude_code_command));
    }
    fields
}

fn address(rt: &claude::Runtime, action: AddressAction) -> Result<Value> {
    let (title, report) = match action {
        AddressAction::Show => return Ok(address_status(&Status::load(rt)?, true)),
        AddressAction::On(_) => ("Gateway address on", local::on(rt)?),
        AddressAction::Off(_) => ("Gateway address off", local::off(rt)?),
        AddressAction::New(_) => ("Gateway address new", local::renew(rt)?),
        AddressAction::Port(args) => ("Gateway address port", local::port(rt, args.port)?),
    };
    Ok(with(
        shape::report(title, &report),
        address_status(&Status::load(rt)?, false),
    ))
}
