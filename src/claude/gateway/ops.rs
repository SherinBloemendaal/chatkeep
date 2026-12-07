//! What each `gateway` command does, for the text and the JSON output alike. A dry run
//! finds out everything a real run would, and writes nothing.

use anyhow::Result;
use std::collections::BTreeMap;
use std::time::Duration;
use url::Url;

use super::args::{AddArgs, ToolsArgs};
use super::mcp::{self, Probe};
use super::names;
use super::refresh::{self, Refreshed};
use super::secrets::Secret;
use super::signin::{self, SignIn};
use super::store::{self, Auth, Connector, State, Store};
use super::{Ctx, MAX_KEY, app, http};
use crate::claude::Runtime;
use crate::claude::connectors::address;
use crate::claude::connectors::servers;
use crate::engine::Report;
use crate::ui;

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_NAME: usize = 100;

/// An account of the Claude app that has the same server as its own connector.
#[derive(Debug, Clone)]
pub struct AlsoIn {
    pub member: String,
    pub label: String,
    /// The name the account gave the connector.
    pub name: String,
}

/// Everything `ls` shows.
pub struct Overview {
    pub store: Store,
    pub prefixes: BTreeMap<String, String>,
    pub app: app::Entry,
    /// Per connector key, the accounts that connect the same address in Claude itself.
    pub also_in: BTreeMap<String, Vec<AlsoIn>>,
    /// Whether this system can keep sign-ins.
    pub keychain: bool,
}

impl Overview {
    pub fn load(rt: &Runtime) -> Result<Overview> {
        let store = Store::load(&rt.layout.chatkeep_home)?;
        let prefixes = names::prefixes(&store);
        // The app's own records are a bonus here: when they cannot be read, the gateway's
        // list is shown all the same.
        let claude = servers::Overview::load(rt).ok();
        let also_in = store
            .connectors
            .iter()
            .map(|connector| {
                let ours = address::address(&connector.url);
                let found: Vec<AlsoIn> = claude
                    .iter()
                    .flat_map(|overview| {
                        overview
                            .rows
                            .iter()
                            .filter(|row| row.address.as_ref().is_some_and(|a| a.same_as(&ours)))
                            .flat_map(move |row| {
                                row.accounts.iter().map(move |seen| AlsoIn {
                                    member: seen.member.clone(),
                                    label: overview.people.label_of(&seen.member),
                                    name: seen.name.clone(),
                                })
                            })
                    })
                    .collect();
                (connector.key.clone(), found)
            })
            .collect();
        Ok(Overview {
            store,
            prefixes,
            app: app::entry(&rt.layout),
            also_in,
            keychain: rt.gateway.keychain.available().is_ok(),
        })
    }

    pub fn prefix(&self, connector: &Connector) -> String {
        self.prefixes
            .get(&connector.key)
            .cloned()
            .unwrap_or_else(|| names::slug(&connector.name))
    }
}

fn bad_address(message: &str) -> anyhow::Error {
    ui::reasoned("bad_address", message.to_string())
}

fn clean_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ui::reasoned(
            "bad_name",
            format!("A name has 1 to {MAX_NAME} characters and no line breaks."),
        ));
    }
    Ok(name.to_string())
}

fn name_taken(store: &Store, name: &str, except: Option<&str>) -> Result<()> {
    let other = store
        .connectors
        .iter()
        .find(|c| Some(c.key.as_str()) != except && c.name.eq_ignore_ascii_case(name));
    match other {
        Some(other) => Err(ui::reasoned(
            "name_taken",
            format!("A gateway connector is called {} already.", other.name),
        )),
        None => Ok(()),
    }
}

fn duplicate(store: &Store, url: &str) -> Result<()> {
    let ours = address::address(url);
    match store
        .connectors
        .iter()
        .find(|c| address::address(&c.url).same_as(&ours))
    {
        Some(other) => Err(ui::reasoned(
            "duplicate_address",
            format!("Chatkeep has that address already, as {}.", other.name),
        )),
        None => Ok(()),
    }
}

fn checked_url(raw: &str) -> Result<String> {
    let url = Url::parse(raw.trim()).map_err(|_| bad_address("That is not a web address."))?;
    if !http::secure(&url) {
        return Err(bad_address(
            "The address has to start with https:// (http:// only for this computer).",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(bad_address(
            "The address may not hold a user name, a password or a # part.",
        ));
    }
    Ok(url.to_string())
}

/// After a change that made a connector usable: ask it for its tools now, so Claude gets
/// them without waiting for the next refresh. A failure is a warning: the change stands.
fn refresh_now(ctx: &Ctx, key: &str, report: &mut Report) {
    let Ok(store) = Store::load(&ctx.home) else {
        return;
    };
    let Ok(connector) = store.find(key) else {
        return;
    };
    if connector.state != State::Ready {
        return;
    }
    let done = refresh::refresh_all(ctx, vec![connector.clone()]);
    for refreshed in done {
        match (refreshed.tools, refreshed.error()) {
            (Some(tools), _) => report.applied.push(format!(
                "read {} of {}",
                ui::plural(tools, "tool", "tools"),
                refreshed.name
            )),
            (None, Some(error)) => report.warnings.push(error),
            (None, None) => {}
        }
    }
}

fn reload(ctx: &Ctx, key: &str) -> Result<Connector> {
    Ok(Store::load(&ctx.home)?.find(key)?.clone())
}

pub fn add(rt: &Runtime, args: &AddArgs) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    let name = clean_name(&args.name)?;
    let url = checked_url(&args.url)?;
    let store = Store::load(&ctx.home)?;
    name_taken(&store, &name, None)?;
    duplicate(&store, &url)?;
    let auth = match args.auth {
        Some(auth) => auth.auth(),
        None => match mcp::probe(&url, PROBE_TIMEOUT) {
            Ok(Probe::Open) => Auth::None,
            Ok(Probe::Challenged(_)) => Auth::Oauth,
            Err(http::HttpError::Unreachable) => return Err(oauth_unreachable(&name)),
            Err(http::HttpError::Status { code, .. }) => {
                return Err(ui::reasoned(
                    "bad_answer",
                    format!("{name} answered with error {code}. Check the address."),
                ));
            }
            Err(http::HttpError::Unreadable) => {
                return Err(ui::reasoned(
                    "bad_answer",
                    format!("{name} does not answer like an MCP server. Check the address."),
                ));
            }
        },
    };
    let key = names::unique(&names::slug(&name), |candidate| {
        store.connectors.iter().any(|c| c.key == candidate)
    });
    let connector = Connector {
        key: key.clone(),
        name: name.clone(),
        url: url.clone(),
        auth,
        state: if auth == Auth::None {
            State::Ready
        } else {
            State::SignedOut
        },
        enabled: true,
        disabled_tools: Vec::new(),
        tools: Vec::new(),
        tools_read_at: None,
        oauth: None,
        last_error: None,
        added_at: store::now(),
    };
    let mut report = Report::default();
    report.applied.push(format!(
        "add {name} as {key} ({})",
        address::address(&url).shown
    ));
    match auth {
        Auth::Oauth => report.warnings.push(format!(
            "{name} needs a sign-in: chatkeep claude gateway sign-in {key}"
        )),
        Auth::Key => report.warnings.push(format!(
            "{name} needs a key: chatkeep claude gateway set-key {key}, with the key on stdin"
        )),
        Auth::None => {}
    }
    if rt.dry_run {
        return Ok((report, connector));
    }
    // Checked again under the lock: another run may have added it meanwhile.
    let kept = connector.clone();
    Store::update(&ctx.home, move |store| {
        name_taken(store, &kept.name, None)?;
        duplicate(store, &kept.url)?;
        let mut kept = kept;
        kept.key = names::unique(&names::slug(&kept.name), |candidate| {
            store.connectors.iter().any(|c| c.key == candidate)
        });
        store.connectors.push(kept);
        Ok(())
    })?;
    let added = Store::load(&ctx.home)?
        .connectors
        .into_iter()
        .find(|c| c.url == url)
        .ok_or_else(store::unknown)?;
    refresh_now(&ctx, &added.key, &mut report);
    Ok((report, reload(&ctx, &added.key)?))
}

fn oauth_unreachable(name: &str) -> anyhow::Error {
    super::oauth::unreachable(name)
}

pub fn rename(rt: &Runtime, spec: &str, name: &str) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    let name = clean_name(name)?;
    let store = Store::load(&ctx.home)?;
    let mut connector = store.find(spec)?.clone();
    let mut report = Report::default();
    if connector.name == name {
        report
            .skipped
            .push(format!("{} has that name already", connector.name));
        return Ok((report, connector));
    }
    name_taken(&store, &name, Some(&connector.key))?;
    report
        .applied
        .push(format!("rename {} to {name}", connector.name));
    report.warnings.push(
        "Its tools get new names in Claude; tools Claude was allowed to use ask again.".to_string(),
    );
    if rt.dry_run {
        connector.name = name;
        return Ok((report, connector));
    }
    let key = connector.key.clone();
    Store::update(&ctx.home, |store| {
        name_taken(store, &name, Some(&key))?;
        store.find_mut(&key)?.name = name.clone();
        Ok(())
    })?;
    Ok((report, reload(&ctx, &key)?))
}

pub fn remove(rt: &Runtime, spec: &str) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    let connector = Store::load(&ctx.home)?.find(spec)?.clone();
    let mut report = Report::default();
    report.applied.push(format!(
        "remove {} ({}) and its sign-in",
        connector.name, connector.key
    ));
    if rt.dry_run {
        return Ok((report, connector));
    }
    // The secret goes first: a run stopped in between leaves a connector without a sign-in,
    // never a sign-in without a connector.
    // Where nothing can be kept, nothing was.
    if ctx.keychain.available().is_ok() {
        ctx.keychain.delete(&connector.key)?;
    }
    Store::update(&ctx.home, |store| {
        let key = store.find(&connector.key)?.key.clone();
        store.connectors.retain(|c| c.key != key);
        Ok(())
    })?;
    Ok((report, connector))
}

pub fn switch(rt: &Runtime, spec: &str, on: bool) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    let mut connector = Store::load(&ctx.home)?.find(spec)?.clone();
    let mut report = Report::default();
    let word = if on { "on" } else { "off" };
    if connector.enabled == on {
        report
            .skipped
            .push(format!("{} is {word} already", connector.name));
        return Ok((report, connector));
    }
    report
        .applied
        .push(format!("switch {} {word}", connector.name));
    if on && connector.state != State::Ready {
        report.warnings.push(format!(
            "{} hands Claude no tools until it is signed in.",
            connector.name
        ));
    }
    if rt.dry_run {
        connector.enabled = on;
        return Ok((report, connector));
    }
    let key = connector.key.clone();
    Store::update(&ctx.home, |store| {
        store.find_mut(&key)?.enabled = on;
        Ok(())
    })?;
    Ok((report, reload(&ctx, &key)?))
}

pub fn tools(rt: &Runtime, args: &ToolsArgs) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    let mut connector = Store::load(&ctx.home)?.find(&args.key)?.clone();
    let mut report = Report::default();
    if !args.changes() {
        return Ok((report, connector));
    }
    let known = connector.tool_names();
    let named = args
        .on
        .iter()
        .chain(&args.off)
        .chain(args.only.iter().flatten());
    if let Some(unknown) = named.clone().find(|tool| !known.contains(tool)) {
        return Err(ui::reasoned(
            "unknown_tool",
            format!(
                "{} has no tool called {}. chatkeep claude gateway refresh reads its tools again.",
                connector.name,
                mcp::clean(unknown)
            ),
        ));
    }
    let mut off: Vec<String> = connector.disabled_tools.clone();
    if args.all {
        off.clear();
    }
    if let Some(only) = &args.only {
        off = known
            .iter()
            .filter(|tool| !only.contains(tool))
            .cloned()
            .collect();
    }
    off.retain(|tool| !args.on.contains(tool));
    for tool in &args.off {
        if !off.contains(tool) {
            off.push(tool.clone());
        }
    }
    for tool in &known {
        let was = connector.tool_enabled(tool);
        let now = !off.contains(tool);
        if was != now {
            report.applied.push(format!(
                "switch {tool} of {} {}",
                connector.name,
                if now { "on" } else { "off" }
            ));
        }
    }
    if report.applied.is_empty() {
        report.skipped.push(format!(
            "the tools of {} are as asked already",
            connector.name
        ));
        return Ok((report, connector));
    }
    if rt.dry_run {
        connector.disabled_tools = off;
        return Ok((report, connector));
    }
    let key = connector.key.clone();
    Store::update(&ctx.home, |store| {
        store.find_mut(&key)?.disabled_tools = off.clone();
        Ok(())
    })?;
    Ok((report, reload(&ctx, &key)?))
}

pub fn sign_in(
    rt: &Runtime,
    spec: &str,
    wait: Option<u64>,
    announce: &dyn Fn(&str),
) -> Result<(Report, Connector, SignIn)> {
    let ctx = Ctx::of(rt);
    let wait = wait.map_or(signin::WAIT, Duration::from_secs);
    let done = signin::sign_in(
        &ctx,
        rt.gateway.browser.as_ref(),
        spec,
        wait,
        rt.dry_run,
        announce,
    )?;
    let mut report = Report::default();
    let registration = if done.reused {
        "with the registration of the last sign-in"
    } else {
        "registering Chatkeep there"
    };
    report.applied.push(format!(
        "sign in to {} at {} {registration}",
        done.name,
        address::address(&done.issuer).shown
    ));
    if done.renewable == Some(false) {
        report.warnings.push(format!(
            "{} gave no way to renew the sign-in: sign in again when it runs out.",
            done.name
        ));
    }
    if !rt.dry_run {
        refresh_now(&ctx, &done.key, &mut report);
    }
    let connector = reload(&ctx, &done.key)?;
    Ok((report, connector, done))
}

/// The key as it came in, without the line break a terminal or `echo` adds.
fn checked_key(raw: &str) -> Result<String> {
    let key = raw.trim_end_matches(['\n', '\r']);
    if key.is_empty() {
        return Err(ui::lacking(
            ui::Lacking::Argument,
            "set-key needs the key on stdin",
            "Pipe it in, for example from your password manager.",
        ));
    }
    if key.len() > MAX_KEY || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ui::reasoned(
            "bad_key",
            "That is not a key: it has spaces, line breaks, or is far too long.",
        ));
    }
    Ok(key.to_string())
}

pub fn set_key(rt: &Runtime, spec: &str) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    ctx.keychain.available()?;
    let mut connector = Store::load(&ctx.home)?.find(spec)?.clone();
    let mut report = Report::default();
    report.applied.push(format!(
        "check the key with {} and keep it in the Keychain",
        connector.name
    ));
    if rt.dry_run {
        return Ok((report, connector));
    }
    let key = checked_key(&rt.gateway.input.read(rt.interactive)?)?;
    mcp::check_key(&connector.url, &key, PROBE_TIMEOUT)
        .map_err(|failure| failure.error(&connector.name))?;
    ctx.keychain.write(&connector.key, &Secret::Key { key })?;
    let kept_key = connector.key.clone();
    Store::update(&ctx.home, |store| {
        let kept = store.find_mut(&kept_key)?;
        kept.auth = Auth::Key;
        kept.state = State::Ready;
        kept.last_error = None;
        Ok(())
    })?;
    refresh_now(&ctx, &kept_key, &mut report);
    connector = reload(&ctx, &kept_key)?;
    Ok((report, connector))
}

pub fn sign_out(rt: &Runtime, spec: &str) -> Result<(Report, Connector)> {
    let ctx = Ctx::of(rt);
    let mut connector = Store::load(&ctx.home)?.find(spec)?.clone();
    let mut report = Report::default();
    if connector.auth == Auth::None {
        report
            .skipped
            .push(format!("{} needs no sign-in", connector.name));
        return Ok((report, connector));
    }
    ctx.keychain.available()?;
    report.applied.push(format!(
        "remove the sign-in of {} from the Keychain",
        connector.name
    ));
    if rt.dry_run {
        connector.state = State::SignedOut;
        return Ok((report, connector));
    }
    ctx.keychain.delete(&connector.key)?;
    let key = connector.key.clone();
    Store::update(&ctx.home, |store| {
        let kept = store.find_mut(&key)?;
        kept.state = State::SignedOut;
        kept.last_error = None;
        Ok(())
    })?;
    connector = reload(&ctx, &key)?;
    Ok((report, connector))
}

/// Refresh one connector, or every one that can be used. A connector named on its own that
/// cannot be used is an error; in the full run it is left out.
pub fn refresh(rt: &Runtime, spec: Option<&str>) -> Result<Vec<Refreshed>> {
    let ctx = Ctx::of(rt);
    let store = Store::load(&ctx.home)?;
    let chosen: Vec<Connector> = match spec {
        Some(spec) => {
            let connector = store.find(spec)?;
            if connector.state != State::Ready {
                return Err(mcp::Failure::SignIn.error(&connector.name));
            }
            vec![connector.clone()]
        }
        None => store
            .connectors
            .iter()
            .filter(|c| c.state == State::Ready)
            .cloned()
            .collect(),
    };
    let mut done = refresh::refresh_all(&ctx, chosen);
    done.sort_by(|a, b| a.key.cmp(&b.key));
    if let (Some(_), [one]) = (spec, done.as_slice())
        && let Some(failure) = &one.failure
    {
        return Err(failure.error(&one.name));
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_loses_its_line_break_and_nothing_else() {
        assert_eq!(checked_key("abc123\n").unwrap(), "abc123");
        assert!(checked_key("\n").is_err());
        assert!(checked_key("two words").is_err());
        assert!(checked_key("a\nb").is_err());
    }

    #[test]
    fn only_a_secure_address_without_user_info_is_taken() {
        assert!(checked_url("https://mcp.linear.app/mcp").is_ok());
        assert!(checked_url("http://127.0.0.1:9/mcp").is_ok());
        assert!(checked_url("http://mcp.linear.app/mcp").is_err());
        assert!(checked_url("https://me:pw@mcp.linear.app/mcp").is_err());
        assert!(checked_url("not an address").is_err());
    }
}
