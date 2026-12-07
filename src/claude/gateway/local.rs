//! What each `gateway address` command does, for the text and the JSON output alike. A dry
//! run finds out everything a real run would, and writes and starts nothing. No report line
//! ever holds the key: only `address show` gives the whole address.

use anyhow::Result;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::address::{self, Address, DEFAULT_PORT};
use super::endpoint;
use crate::claude::Runtime;
use crate::engine::Report;
use crate::ui;

/// How long `on` waits for the started service to answer.
const START_WAIT: Duration = Duration::from_secs(5);

/// The background service as `address` shows it.
#[derive(Debug, Clone)]
pub struct ServiceState {
    /// Whether this system can run it (macOS).
    pub available: bool,
    pub agent_path: Option<PathBuf>,
    pub installed: bool,
    pub running: bool,
    /// The chatkeep version that answers on the address's port, if one does.
    pub version: Option<String>,
}

/// Everything `address show` shows.
#[derive(Debug, Clone)]
pub struct Status {
    pub settings_path: PathBuf,
    /// `None` when there is no address yet.
    pub address: Option<Address>,
    pub service: ServiceState,
}

impl Status {
    pub fn load(rt: &Runtime) -> Result<Status> {
        let home = &rt.layout.chatkeep_home;
        let service = &rt.gateway.service;
        let address = Address::load(home)?;
        Ok(Status {
            settings_path: address::path(home),
            service: ServiceState {
                available: service.available().is_ok(),
                agent_path: service.path().ok(),
                installed: service.installed()?,
                running: service.running()?,
                version: address
                    .as_ref()
                    .and_then(|address| service.version_at(address.port)),
            },
            address,
        })
    }
}

/// The command that adds the address to Claude Code.
pub fn claude_code_command(address: &Address) -> String {
    format!("claude mcp add --transport http chatkeep {}", address.url())
}

fn agent_shown(path: &std::path::Path) -> String {
    ui::home_relative(&path.display().to_string())
}

/// Wait until the started service answers on `port`. A service that does not is a warning:
/// it is installed all the same, and launchd keeps trying.
fn wait_for_answer(rt: &Runtime, port: u16, report: &mut Report) {
    let deadline = Instant::now() + START_WAIT;
    loop {
        if rt.gateway.service.version_at(port).is_some() {
            return;
        }
        if Instant::now() >= deadline {
            report.warnings.push(format!(
                "the gateway address does not answer on port {port} yet; chatkeep claude gateway address shows whether it runs"
            ));
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Start the service again when it is on, so it takes the new settings.
fn restart_if_on(rt: &Runtime, port: u16, report: &mut Report) -> Result<()> {
    let service = &rt.gateway.service;
    if !service.installed()? {
        return Ok(());
    }
    report
        .applied
        .push("start the gateway address again in the background".to_string());
    if rt.dry_run {
        return Ok(());
    }
    service.start()?;
    wait_for_answer(rt, port, report);
    Ok(())
}

/// Make the address when there is none, and keep it answering in the background.
pub fn on(rt: &Runtime) -> Result<Report> {
    let home = &rt.layout.chatkeep_home;
    let service = &rt.gateway.service;
    service.available()?;
    let existing = Address::load(home)?;
    let port = existing
        .as_ref()
        .map_or(DEFAULT_PORT, |address| address.port);
    let was_on = service.installed()? || service.running()?;
    let ours = was_on || service.version_at(port).is_some();
    if !ours && !service.port_free(port) {
        return Err(endpoint::port_taken(port));
    }
    let mut report = Report::default();
    if existing.is_none() {
        report
            .applied
            .push(format!("make the gateway address, on port {port}"));
    }
    let path = agent_shown(&service.path()?);
    report.applied.push(if was_on {
        format!("start the gateway address again in the background, with this chatkeep ({path})")
    } else {
        format!("keep the gateway address answering in the background, from login on ({path})")
    });
    if rt.dry_run {
        return Ok(report);
    }
    if existing.is_none() {
        Address::fresh(port).save(home)?;
    }
    service.start()?;
    wait_for_answer(rt, port, &mut report);
    Ok(report)
}

/// Stop the service and remove it. The address stays.
pub fn off(rt: &Runtime) -> Result<Report> {
    let service = &rt.gateway.service;
    let mut report = Report::default();
    if !service.installed()? && !service.running()? {
        report
            .skipped
            .push("the gateway address was not on in the background".to_string());
        return Ok(report);
    }
    report.applied.push(format!(
        "stop the gateway address in the background and remove {}",
        agent_shown(&service.path()?)
    ));
    if !rt.dry_run {
        service.stop()?;
    }
    Ok(report)
}

/// A new key, so the old address stops working. A file that cannot be read is replaced too:
/// this is how it is mended.
pub fn renew(rt: &Runtime) -> Result<Report> {
    let home = &rt.layout.chatkeep_home;
    let port = Address::load(home)
        .ok()
        .flatten()
        .map_or(DEFAULT_PORT, |address| address.port);
    let mut report = Report::default();
    report
        .applied
        .push("make a new gateway address; the old one stops working".to_string());
    if !rt.dry_run {
        Address::fresh(port).save(home)?;
    }
    restart_if_on(rt, port, &mut report)?;
    Ok(report)
}

/// Answer on another port. The key stays.
pub fn port(rt: &Runtime, port: u16) -> Result<Report> {
    let home = &rt.layout.chatkeep_home;
    let existing = Address::load(home)?;
    let mut report = Report::default();
    if existing
        .as_ref()
        .is_some_and(|address| address.port == port)
    {
        report
            .skipped
            .push(format!("the gateway address uses port {port} already"));
        return Ok(report);
    }
    if !rt.gateway.service.port_free(port) {
        return Err(endpoint::port_taken(port));
    }
    report.applied.push(format!(
        "answer on port {port}; the address changes with it"
    ));
    if !rt.dry_run {
        let address = match existing {
            Some(address) => Address { port, ..address },
            None => Address::fresh(port),
        };
        address.save(home)?;
    }
    restart_if_on(rt, port, &mut report)?;
    Ok(report)
}
