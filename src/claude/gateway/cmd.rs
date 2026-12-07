//! `chatkeep claude gateway` in a terminal.

use anyhow::Result;
use std::time::SystemTime;

use super::address::{self, Address};
use super::args::{AddressAction, GatewayAction, GatewayArgs, ServeArgs};
use super::endpoint::{self, Endpoint};
use super::local::{self, Status};
use super::ops::{self, Overview};
use super::refresh::Refreshed;
use super::store::{Auth, Connector, State, Store};
use super::{Ctx, app, names, serve};
use crate::claude::Runtime;
use crate::claude::connectors::age;
use crate::cli::Outcome;
use crate::engine::Report;
use crate::ui::{self, Theme};

fn text(text: String) -> Outcome {
    Outcome::Text { text, note: None }
}

fn finished(rt: &Runtime, title: &'static str, report: Report) -> Outcome {
    Outcome::Finished {
        dry_run: rt.dry_run,
        title,
        report,
    }
}

/// Ask before a change that removes something. A dry run does not ask.
fn confirm(rt: &Runtime, question: &str) -> Result<()> {
    if rt.dry_run || ui::confirm(question, rt.yes, rt.interactive)? {
        return Ok(());
    }
    anyhow::bail!("aborted")
}

fn name_of(rt: &Runtime, spec: &str) -> Result<String> {
    Ok(Store::load(&rt.layout.chatkeep_home)?
        .find(spec)?
        .name
        .clone())
}

pub fn gateway(rt: &Runtime, args: GatewayArgs) -> Result<Outcome> {
    match args.action() {
        GatewayAction::Ls => Ok(text(render(Theme::stdout(), &Overview::load(rt)?))),
        GatewayAction::Add(args) => Ok(finished(rt, "Gateway add", ops::add(rt, &args)?.0)),
        GatewayAction::Rename(args) => Ok(finished(
            rt,
            "Gateway rename",
            ops::rename(rt, &args.key, &args.name)?.0,
        )),
        GatewayAction::Remove(args) => {
            let name = name_of(rt, &args.key)?;
            confirm(rt, &format!("Remove {name} and its sign-in?"))?;
            Ok(finished(
                rt,
                "Gateway remove",
                ops::remove(rt, &args.key)?.0,
            ))
        }
        GatewayAction::On(args) => Ok(finished(
            rt,
            "Gateway on",
            ops::switch(rt, &args.key, true)?.0,
        )),
        GatewayAction::Off(args) => Ok(finished(
            rt,
            "Gateway off",
            ops::switch(rt, &args.key, false)?.0,
        )),
        GatewayAction::Tools(args) => {
            let (report, connector) = ops::tools(rt, &args)?;
            if args.changes() {
                return Ok(finished(rt, "Gateway tools", report));
            }
            let overview = Overview::load(rt)?;
            Ok(text(tool_list(
                Theme::stdout(),
                &connector,
                &overview.prefix(&connector),
            )))
        }
        GatewayAction::SignIn(args) => {
            let quiet = rt.quiet;
            let announce = |page: &str| {
                if !quiet {
                    ui::info("Opening the sign-in page in your browser. Finish the sign-in there.");
                    ui::hint(&format!("If no page opened, open this one: {page}"));
                }
            };
            let (report, _, _) = ops::sign_in(rt, &args.key, args.wait, &announce)?;
            Ok(finished(rt, "Gateway sign-in", report))
        }
        GatewayAction::SetKey(args) => Ok(finished(
            rt,
            "Gateway set-key",
            ops::set_key(rt, &args.key)?.0,
        )),
        GatewayAction::SignOut(args) => {
            let name = name_of(rt, &args.key)?;
            confirm(rt, &format!("Remove the sign-in of {name}?"))?;
            Ok(finished(
                rt,
                "Gateway sign-out",
                ops::sign_out(rt, &args.key)?.0,
            ))
        }
        GatewayAction::Refresh(args) => Ok(text(refreshed(
            Theme::stdout(),
            &ops::refresh(rt, args.key.as_deref())?,
        ))),
        GatewayAction::Install(_) => {
            confirm(
                rt,
                "Add Chatkeep to the Claude app's settings, so it starts the gateway?",
            )?;
            let changed = app::install(&rt.layout, &rt.layout.chatkeep_home, rt.dry_run)?;
            if !rt.dry_run && !rt.quiet && !changed.report.applied.is_empty() {
                ui::hint(NEXT_STEP);
            }
            Ok(finished(rt, "Gateway install", changed.report))
        }
        GatewayAction::Uninstall(_) => {
            confirm(rt, "Take Chatkeep out of the Claude app's settings?")?;
            let changed = app::uninstall(&rt.layout, &rt.layout.chatkeep_home, rt.dry_run)?;
            Ok(finished(rt, "Gateway uninstall", changed.report))
        }
        GatewayAction::Address(args) => address_command(rt, args.action()),
        GatewayAction::Serve(args) => {
            run_serve(rt, &args)?;
            Ok(Outcome::Standalone)
        }
    }
}

/// What to do with the address once it changed.
const SHOW_ADDRESS: &str =
    "chatkeep claude gateway address shows the address to give your MCP client.";
const SHOW_NEW_ADDRESS: &str = "chatkeep claude gateway address shows the new address: give it to every client that used the old one.";

fn address_command(rt: &Runtime, action: AddressAction) -> Result<Outcome> {
    let hint = |line: &str| {
        if !rt.dry_run && !rt.quiet {
            ui::hint(line);
        }
    };
    match action {
        AddressAction::Show => Ok(text(address_text(Theme::stdout(), &Status::load(rt)?))),
        AddressAction::On(_) => {
            confirm(
                rt,
                "Keep the gateway address answering in the background, from login on?",
            )?;
            let report = local::on(rt)?;
            hint(SHOW_ADDRESS);
            Ok(finished(rt, "Gateway address on", report))
        }
        AddressAction::Off(_) => {
            confirm(rt, "Stop the gateway address in the background?")?;
            Ok(finished(rt, "Gateway address off", local::off(rt)?))
        }
        AddressAction::New(_) => {
            confirm(
                rt,
                "Make a new address? Every client that uses the old one stops working until it gets the new one.",
            )?;
            let report = local::renew(rt)?;
            hint(SHOW_NEW_ADDRESS);
            Ok(finished(rt, "Gateway address new", report))
        }
        AddressAction::Port(args) => {
            let report = local::port(rt, args.port)?;
            if !report.applied.is_empty() {
                hint(SHOW_NEW_ADDRESS);
            }
            Ok(finished(rt, "Gateway address port", report))
        }
    }
}

/// One line on the background service.
fn service_line(status: &Status) -> String {
    let service = &status.service;
    let port = status
        .address
        .as_ref()
        .map_or(address::DEFAULT_PORT, |a| a.port);
    match (service.installed, service.running, &service.version) {
        (true, true, Some(version)) => {
            format!("On: it answers in the background (chatkeep {version}).")
        }
        (true, true, None) => format!(
            "On, but nothing answers on port {port}: another program may use it. chatkeep claude gateway address port PORT picks another one."
        ),
        (true, false, _) => "Installed, but not running: chatkeep claude gateway address on starts it again.".to_string(),
        (false, _, Some(version)) => format!(
            "It answers now (chatkeep {version}), but not in the background: chatkeep claude gateway address on keeps it answering."
        ),
        (false, _, None) if service.available => {
            "Off: chatkeep claude gateway address on keeps it answering in the background.".to_string()
        }
        (false, _, None) => {
            "Not running. In the background it is not available on this system: run chatkeep claude gateway serve --http yourself.".to_string()
        }
    }
}

fn address_text(theme: Theme, status: &Status) -> String {
    let mut out = ui::section_line(theme, "Gateway address");
    out.push('\n');
    let Some(address) = &status.address else {
        out.push_str(&ui::info_line(
            theme,
            "No address yet: chatkeep claude gateway address on makes one and keeps it answering in the background.",
        ));
        out.push('\n');
        return out;
    };
    out.push_str(&format!("  {}\n", theme.bold(address.url())));
    out.push_str(&ui::info_line(theme, &service_line(status)));
    out.push('\n');
    if let Some(version) = &status.service.version
        && version != env!("CARGO_PKG_VERSION")
        && status.service.installed
    {
        out.push_str(&ui::warn_line(
            theme,
            &format!(
                "The background service runs chatkeep {version}, this is {}: chatkeep claude gateway address on starts this one.",
                env!("CARGO_PKG_VERSION")
            ),
        ));
        out.push('\n');
    }
    out.push_str(&ui::hint_line(
        theme,
        &format!("Claude Code: {}", local::claude_code_command(address)),
    ));
    out.push('\n');
    out.push_str(&ui::hint_line(
        theme,
        "Anyone who has this address can use your connectors: keep it to yourself. chatkeep claude gateway address new makes a new one.",
    ));
    out.push('\n');
    out
}

/// What the user does after the settings of the app changed.
pub const NEXT_STEP: &str =
    "Quit the Claude app and open it again: it reads its settings when it starts.";

/// Serve MCP on this process's stdin and stdout, or with `--http` at the gateway's address
/// until the process is stopped.
pub fn run_serve(rt: &Runtime, args: &ServeArgs) -> Result<()> {
    let ctx = Ctx::of(rt);
    if !args.http {
        serve::serve(
            ctx,
            std::io::stdin().lock(),
            std::io::stdout(),
            serve::Settings::default(),
        );
        return Ok(());
    }
    let settings = Address::ensure(&ctx.home)?;
    let port = args.port.unwrap_or(settings.port);
    let endpoint = Endpoint::bind(ctx, port, endpoint::Settings::default())?;
    // The key stays out of this line: it may end up in a log.
    eprintln!(
        "chatkeep: the gateway answers on {}. chatkeep claude gateway address shows the whole address.",
        address::base(endpoint.port())
    );
    endpoint.run();
    Ok(())
}

fn sign_in_words(connector: &Connector) -> &'static str {
    match (connector.auth, connector.state) {
        (Auth::None, _) => "no sign-in needed",
        (Auth::Oauth, State::Ready) => "signed in",
        (Auth::Key, State::Ready) => "key kept",
        (Auth::Oauth, State::SignedOut) => "not signed in",
        (Auth::Key, State::SignedOut) => "no key yet",
        (_, State::SignInAgain) => "sign in again",
    }
}

pub(crate) fn read_at(at: Option<&str>) -> Option<SystemTime> {
    at.and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(SystemTime::from)
}

fn render(theme: Theme, overview: &Overview) -> String {
    let mut out = String::new();
    let connectors = &overview.store.connectors;
    out.push_str(&ui::section_line(
        theme,
        &format!("Gateway connectors ({})", connectors.len()),
    ));
    out.push('\n');
    if connectors.is_empty() {
        out.push_str(&ui::hint_line(
            theme,
            "none yet: chatkeep claude gateway add --name NAME --url URL",
        ));
        out.push('\n');
    }
    for connector in connectors {
        let total = connector.tool_names().len();
        let on = connector
            .tool_names()
            .iter()
            .filter(|tool| connector.tool_enabled(tool))
            .count();
        out.push_str(&format!(
            "  {}  {}  {}\n",
            theme.bold(&connector.name),
            theme.dim(format!("[{}]", connector.key)),
            crate::claude::connectors::address::address(&connector.url).shown,
        ));
        let read = match read_at(connector.tools_read_at.as_deref()) {
            Some(at) => format!("read {}", age(at)),
            None => "not read yet".to_string(),
        };
        out.push_str(&format!(
            "    {} · {} · {on} of {total} tools on · {read} · tools as {}__...\n",
            sign_in_words(connector),
            if connector.enabled { "on" } else { "off" },
            overview.prefix(connector),
        ));
        if let Some(error) = &connector.last_error {
            out.push_str(&format!("    {}\n", theme.caution(&error.message)));
        }
        let also = overview
            .also_in
            .get(&connector.key)
            .filter(|found| !found.is_empty());
        if let Some(also) = also {
            let labels: Vec<&str> = also.iter().map(|seen| seen.label.as_str()).collect();
            out.push_str(&format!(
                "    {}\n",
                theme.dim(format!(
                    "also a connector in Claude for {}: its tools show twice there",
                    labels.join(", ")
                ))
            ));
        }
    }
    let line = match (
        &overview.app.config,
        overview.app.installed,
        overview.app.points_here,
    ) {
        (None, _, _) => "The Claude desktop app was not found.".to_string(),
        (Some(_), false, _) => {
            "The Claude app does not start the gateway yet: chatkeep claude gateway install"
                .to_string()
        }
        (Some(_), true, true) => {
            "The Claude app starts the gateway with this chatkeep.".to_string()
        }
        (Some(_), true, false) => format!(
            "The Claude app starts another chatkeep ({}): chatkeep claude gateway install points it here.",
            overview.app.command.as_deref().unwrap_or("unknown")
        ),
    };
    out.push_str(&ui::info_line(theme, &line));
    out.push('\n');
    if !overview.keychain {
        out.push_str(&ui::info_line(
            theme,
            "This system has no Keychain chatkeep uses: only connectors without a sign-in work.",
        ));
        out.push('\n');
    }
    out
}

fn tool_list(theme: Theme, connector: &Connector, prefix: &str) -> String {
    let names = names::tool_names(prefix, connector);
    let mut out = ui::section_line(
        theme,
        &format!(
            "{}: {} of {} tools on",
            connector.name,
            names
                .iter()
                .filter(|(tool, _)| connector.tool_enabled(tool))
                .count(),
            names.len()
        ),
    );
    out.push('\n');
    for (tool, exposed) in names {
        let state = if connector.tool_enabled(&tool) {
            theme.good("on ")
        } else {
            theme.dim("off")
        };
        out.push_str(&format!("  {state}  {tool}  {}\n", theme.dim(exposed)));
    }
    out
}

fn refreshed(theme: Theme, done: &[Refreshed]) -> String {
    let mut out = String::new();
    if done.is_empty() {
        out.push_str(&ui::info_line(theme, "No connector can be used yet."));
        out.push('\n');
    }
    for item in done {
        let line = match (item.tools, item.error()) {
            (Some(tools), _) => ui::ok_line(
                theme,
                &format!("{}: {}", item.name, ui::plural(tools, "tool", "tools")),
            ),
            (None, error) => ui::warn_line(theme, &error.unwrap_or_default()),
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}
