//! The gateway is gone from chatkeep: it is a program of its own now, hando. Every
//! `claude gateway` command says so, and removes the launch agent older versions kept. The
//! commands that touch a launch agent run as the real binary with a HOME in a temp folder:
//! launchd is only asked about an agent that was loaded from that home's file, so the
//! gateway of the person who runs the tests is never stopped.

use chatkeep::cli::Tools;
use chatkeep::json;
use serde_json::Value;
use std::path::Path;

fn in_json(args: &[&str]) -> (Value, i32) {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    // No tools are built: the command is refused before anything is read.
    let response = json::respond(&args, || -> anyhow::Result<Tools> {
        panic!("a gateway command reads nothing")
    });
    (response.body, response.code)
}

fn binary(home: &Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_chatkeep"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", "/usr/bin:/bin")
        .env("CHATKEEP_NO_UPDATE_CHECK", "1")
        .env("CHATKEEP_NO_INDEX", "1")
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn every_gateway_command_says_in_json_that_it_moved() {
    for args in [
        ["claude", "gateway", "--json"].as_slice(),
        &["claude", "gateway", "ls", "--json"],
        &[
            "claude",
            "gateway",
            "add",
            "-y",
            "--json",
            "--name",
            "Docs",
            "--url",
            "https://x.test/mcp",
        ],
        &["claude", "gateway", "address", "on", "-y", "--json"],
        &["claude", "gateway", "serve", "--http", "--json"],
    ] {
        let (body, code) = in_json(args);
        assert_eq!(code, 1, "{args:?}: {body}");
        assert_eq!(body["command"], "claude gateway", "{args:?}");
        assert_eq!(body["error"]["kind"], "moved", "{args:?}");
        let message = body["error"]["message"].as_str().unwrap();
        assert!(message.contains("hando"), "{message}");
        let hint = body["error"]["hint"].as_str().unwrap();
        assert!(
            hint.contains("github.com/SherinBloemendaal/hando"),
            "{hint}"
        );
    }
}

#[test]
fn the_help_no_longer_lists_the_gateway() {
    let home = tempfile::tempdir().unwrap();
    for args in [["--help"].as_slice(), &["claude", "--help"]] {
        let output = binary(home.path(), args);
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(!text.to_lowercase().contains("gateway"), "{args:?}: {text}");
    }
}

#[test]
fn a_gateway_command_fails_plainly_and_writes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    for args in [
        ["claude", "gateway"].as_slice(),
        &["claude", "gateway", "ls"],
        &["claude", "gateway", "serve", "--http"],
        &["claude", "gateway", "serve", "--http", "--port", "48000"],
    ] {
        let output = binary(home, args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("no longer part of chatkeep"), "{stderr}");
        assert!(
            stderr.contains("github.com/SherinBloemendaal/hando"),
            "{stderr}"
        );
    }
    assert!(!home.join(".chatkeep").exists());
}

#[cfg(target_os = "macos")]
#[test]
fn the_launch_agent_of_an_older_version_is_removed() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let agents = home.join("Library").join("LaunchAgents");
    std::fs::create_dir_all(&agents).unwrap();
    let agent = agents.join("dev.chatkeep.gateway.plist");
    let other = agents.join("dev.chatkeep.sync.plist");
    std::fs::write(&agent, "<plist/>").unwrap();
    std::fs::write(&other, "<plist/>").unwrap();
    // In JSON nothing changes: a program that asks is only told.
    let output = binary(home, &["claude", "gateway", "serve", "--http", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(agent.is_file());
    // As launchd starts it: the agent goes, so it is not started again and again.
    let output = binary(home, &["claude", "gateway", "serve", "--http"]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("Stopped and removed the old gateway address"),
        "{stdout}"
    );
    assert!(!agent.exists());
    assert!(other.is_file(), "another agent was touched");
    // Nothing left: the same answer, and nothing to remove.
    let output = binary(home, &["claude", "gateway", "ls"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
}
