//! `chatkeep claude gateway` in a terminal.

use anyhow::Result;
use std::time::SystemTime;

use super::address::{self, Address};
use super::args::{AddressAction, GatewayAction, GatewayArgs, LogAction, LogArgs, ServeArgs};
use super::endpoint::{self, Endpoint};
use super::local::{self, Status};
use super::ops::{self, Overview};
use super::refresh::Refreshed;
use super::store::{Auth, Connector, State, Store};
use super::traffic::{self, Entry, Kind};
use super::{Ctx, app, names};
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
        GatewayAction::Uninstall(_) => {
            confirm(
                rt,
                "Remove the entry Chatkeep that an older version of chatkeep put in the Claude app's settings?",
            )?;
            let changed = app::uninstall(&rt.layout, &rt.layout.chatkeep_home, rt.dry_run)?;
            if !rt.dry_run && !rt.quiet && !changed.report.applied.is_empty() {
                ui::hint(NEXT_STEP);
            }
            Ok(finished(rt, "Gateway uninstall", changed.report))
        }
        GatewayAction::Address(args) => address_command(rt, args.action()),
        GatewayAction::Log(args) => log_command(rt, &args),
        GatewayAction::Serve(args) => {
            run_serve(rt, &args)?;
            Ok(Outcome::Standalone)
        }
    }
}

/// The question before `log clear`.
pub const CLEAR_QUESTION: &str = "Empty the gateway's traffic log? No copy of it is kept.";

fn log_command(rt: &Runtime, args: &LogArgs) -> Result<Outcome> {
    match &args.action {
        Some(LogAction::Clear(_)) => {
            confirm(rt, CLEAR_QUESTION)?;
            let report = traffic::clear_report(&rt.layout.chatkeep_home, rt.dry_run)?;
            Ok(finished(rt, "Gateway log clear", report))
        }
        None => Ok(text(log_text(Theme::stdout(), &LogView::load(rt, args)?))),
    }
}

/// What `log` shows: the newest entries that its flags keep, newest first.
pub struct LogView {
    pub path: std::path::PathBuf,
    /// Every line of the file, before the flags.
    pub total: usize,
    pub entries: Vec<Entry>,
    /// Whether `--connector` or `--failed` left entries out.
    pub filtered: bool,
}

impl LogView {
    pub fn load(rt: &Runtime, args: &LogArgs) -> Result<LogView> {
        let home = &rt.layout.chatkeep_home;
        let read = traffic::read(home)?;
        let filter = traffic::Filter {
            connector: args.connector.clone(),
            failed: args.failed,
        };
        let last = usize::try_from(args.last).unwrap_or(usize::MAX);
        Ok(LogView {
            path: traffic::path(home),
            total: read.total,
            entries: traffic::newest(&read.entries, &filter, last),
            filtered: args.connector.is_some() || args.failed,
        })
    }
}

fn log_text(theme: Theme, view: &LogView) -> String {
    let heading = ui::section_line(theme, "Gateway traffic log");
    if view.entries.is_empty() {
        let line = if view.filtered && view.total > 0 {
            "No entry matches."
        } else {
            "Nothing has used the gateway's address yet."
        };
        return format!("{heading}\n{}\n", ui::info_line(theme, line));
    }
    let mut sheet = ui::Sheet::new(
        theme,
        &[
            ("when", ui::Align::Left),
            ("request", ui::Align::Left),
            ("tool", ui::Align::Left),
            ("result", ui::Align::Left),
            ("took", ui::Align::Right),
            ("app", ui::Align::Left),
        ],
    )
    .flex(2)
    .min_flex(16)
    .optional(&[5, 4]);
    for entry in &view.entries {
        let when = chrono::DateTime::parse_from_rfc3339(&entry.at)
            .map(|at| {
                at.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            })
            .unwrap_or_else(|_| entry.at.clone());
        let tool = match (&entry.connector, &entry.tool) {
            (Some(connector), Some(tool)) => format!("{}: {tool}", connector.name),
            (None, Some(tool)) => tool.clone(),
            _ => String::new(),
        };
        let (result, color) = match (&entry.reason, entry.ok) {
            (_, true) => ("ok".to_string(), comfy_table::Color::Green),
            (Some(reason), false) => (
                format!("{} ({})", reason.replace('_', " "), entry.status),
                comfy_table::Color::Red,
            ),
            (None, false) => (
                format!("failed ({})", entry.status),
                comfy_table::Color::Red,
            ),
        };
        let request = match entry.kind {
            Kind::Refused => theme.cell(entry.kind.word(), Some(comfy_table::Color::Red), &[]),
            kind => theme.cell(kind.word(), None, &[]),
        };
        sheet.row(vec![
            theme.cell(when, None, &[comfy_table::Attribute::Dim]),
            request,
            theme.cell(tool, None, &[]),
            theme.cell(result, Some(color), &[]),
            theme.cell(
                ui::duration(entry.duration_ms),
                None,
                &[comfy_table::Attribute::Dim],
            ),
            theme.cell(
                entry.client.as_deref().unwrap_or("-"),
                Some(comfy_table::Color::Magenta),
                &[],
            ),
        ]);
    }
    let note = ui::hint_line(
        theme,
        &format!(
            "{} of {}, newest first. It never holds arguments, results or the key. {}",
            view.entries.len(),
            ui::plural(view.total, "entry", "entries"),
            shown_path(&view.path)
        ),
    );
    format!("{heading}\n{sheet}\n{note}\n")
}

fn shown_path(path: &std::path::Path) -> String {
    ui::home_relative(&path.to_string_lossy())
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
    out.push_str(&ui::info_line(
        theme,
        "Which app used which tool, and whether it worked: chatkeep claude gateway log.",
    ));
    out.push('\n');
    out
}

/// What the user does after the settings of the app changed.
pub const NEXT_STEP: &str =
    "Quit the Claude app and open it again: it reads its settings when it starts.";

/// Why `serve` without `--http` refuses. Only an entry an older version of chatkeep put in the
/// Claude app's settings starts it that way.
pub const SERVE_NEEDS_HTTP: &str = "The gateway is no longer started by the Claude app: use its address (chatkeep claude gateway address). chatkeep claude gateway uninstall removes the old entry from the Claude app.";

/// The refusal of `serve` without `--http`, or `None` when it may serve.
pub fn serve_refusal(args: &ServeArgs) -> Option<anyhow::Error> {
    (!args.http).then(|| ui::reasoned("serve_needs_http", SERVE_NEEDS_HTTP))
}

/// Serve MCP at the gateway's address until the process is stopped. Without `--http` it
/// refuses: see [`SERVE_NEEDS_HTTP`].
pub fn run_serve(rt: &Runtime, args: &ServeArgs) -> Result<()> {
    if let Some(refusal) = serve_refusal(args) {
        return Err(refusal);
    }
    let ctx = Ctx::of(rt);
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
                    "also a connector in Claude for {}: an app that has both shows its tools twice",
                    labels.join(", ")
                ))
            ));
        }
    }
    out.push_str(&ui::info_line(
        theme,
        "Apps that use the gateway's address get these tools: chatkeep claude gateway address shows it.",
    ));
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
