//! Two-way sync of the desktop app's chat lists between accounts, on a fake home.

mod common;

use chatkeep::claude::sync;
use chatkeep::cli::{Cli, Tools, dispatch_with, help_request};
use clap::Parser;
use common::claude_home::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const A: &str = "aaaaaaaa-1111-4111-8111-111111111111";
const B: &str = "bbbbbbbb-2222-4222-8222-222222222222";
const C: &str = "cccccccc-3333-4333-8333-333333333333";
const THIRD: &str = "33333333-3333-4333-8333-333333333333";
const DESKTOP_APP: &str = "/Applications/Claude.app/Contents/MacOS/Claude";

fn cli(home: &Home, args: &[&str]) -> anyhow::Result<()> {
    let tools = Tools::new(None, Some(home.rt.clone()));
    let argv = std::iter::once("chatkeep").chain(args.iter().copied());
    dispatch_with(Cli::parse_from(argv), &tools)
}

/// Set the title of an entry and the time it was changed, in seconds since 1970.
fn retitle(file: &Path, title: &str, at: u64) {
    let mut json: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    json["title"] = json!(title);
    fs::write(file, json.to_string()).unwrap();
    touch(file, at);
}

fn touch(file: &Path, at: u64) {
    fs::File::options()
        .write(true)
        .open(file)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at))
        .unwrap();
}

fn titles(home: &Home, account: &str, org: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = home
        .desktop_entries(account, org)
        .iter()
        .map(|entry| {
            (
                entry["cliSessionId"].as_str().unwrap().to_string(),
                entry["title"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    found.sort();
    found
}

/// Accounts A and B in profile `work`: A lists two chats, B lists one of them and one more.
fn two_accounts(home: &Home) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let app = home.folder("app");
    for id in [SESSION, OTHER, THIRD] {
        home.session(&app, id);
    }
    let a_one = home.desktop_entry(A, "org-a", "one", SESSION, &app);
    let a_two = home.desktop_entry(A, "org-a", "two", OTHER, &app);
    let b_two = home.desktop_entry(B, "org-b", "two", OTHER, &app);
    let b_three = home.desktop_entry(B, "org-b", "three", THIRD, &app);
    for (file, at) in [(&a_one, 100), (&a_two, 100), (&b_two, 100), (&b_three, 100)] {
        touch(file, at);
    }
    home.signed_in(B);
    sync::set_profile(&home.rt, "work", &["aaaa".to_string(), "bbbb".to_string()]).unwrap();
    (a_one, a_two, b_two, b_three)
}

fn run(home: &Home, remove: bool) -> chatkeep::engine::Report {
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let profile = &config.profiles["work"];
    let plan = sync::plan(&home.rt, "work", profile).unwrap();
    sync::execute(&home.rt, &plan, remove, "manual").unwrap()
}

#[test]
fn sync_gives_every_account_every_chat() {
    let home = Home::new();
    two_accounts(&home);
    let report = run(&home, false);
    assert_eq!(report.applied.len(), 2, "{:?}", report.applied);
    let all = vec![
        (SESSION.to_string(), "Chat one".to_string()),
        (OTHER.to_string(), "Chat two".to_string()),
        (THIRD.to_string(), "Chat three".to_string()),
    ];
    let mut expected = all.clone();
    expected.sort();
    assert_eq!(titles(&home, A, "org-a"), expected);
    assert_eq!(titles(&home, B, "org-b"), expected);
    // What an account owns is not handed to the other one.
    let added = home
        .desktop_entries(B, "org-b")
        .into_iter()
        .find(|entry| entry["cliSessionId"] == json!(SESSION))
        .unwrap();
    assert!(added.get("bridgeSessionIds").is_none());
    assert!(added.get("remoteMcpServersConfig").is_none());

    // In step now: a second run has nothing to do.
    let again = run(&home, false);
    assert!(again.applied.is_empty(), "{:?}", again.applied);
}

#[test]
fn the_entry_that_changed_last_decides_the_title() {
    let home = Home::new();
    let (_, a_two, b_two, _) = two_accounts(&home);
    run(&home, false);
    retitle(&a_two, "Renamed in A", 200);
    retitle(&b_two, "Renamed in B, later", 300);
    run(&home, false);
    let title = |account: &str, org: &str| {
        titles(&home, account, org)
            .into_iter()
            .find(|(chat, _)| chat == OTHER)
            .unwrap()
            .1
    };
    assert_eq!(title(A, "org-a"), "Renamed in B, later");
    assert_eq!(title(B, "org-b"), "Renamed in B, later");
    // The updated entry keeps its own name and what its account owns.
    let updated: Value = serde_json::from_str(&fs::read_to_string(&a_two).unwrap()).unwrap();
    assert_eq!(updated["sessionId"], json!("local_two"));
    assert_eq!(updated["bridgeSessionIds"], json!(["session_remote"]));
    // And the time of the entry it came from, so it does not count as a newer change.
    assert_eq!(
        fs::metadata(&a_two).unwrap().modified().unwrap(),
        SystemTime::UNIX_EPOCH + Duration::from_secs(300)
    );
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn a_deleted_chat_is_never_added_back_and_only_removed_after_a_yes() {
    let home = Home::new();
    let (a_one, ..) = two_accounts(&home);
    run(&home, false);
    fs::remove_file(&a_one).unwrap();

    // Without a yes: A does not get it back, B keeps it, and the report says it waits.
    let report = run(&home, false);
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("1 chat was deleted in one account")),
        "{:?}",
        report.warnings
    );
    assert_eq!(titles(&home, A, "org-a").len(), 2);
    assert_eq!(titles(&home, B, "org-b").len(), 3);
    // Still waiting on the next run.
    assert!(run(&home, false).applied.is_empty());

    // With a yes it leaves B too, and stays gone.
    let report = run(&home, true);
    assert_eq!(report.applied.len(), 1, "{:?}", report.applied);
    assert!(report.applied[0].starts_with("remove 1 chat"));
    assert_eq!(titles(&home, B, "org-b").len(), 2);
    assert!(run(&home, false).applied.is_empty());
    assert_eq!(titles(&home, A, "org-a").len(), 2);
    // The transcript itself is untouched.
    assert!(
        home.session_ids(&home.root.join("app"))
            .contains(&SESSION.to_string())
    );
}

#[test]
fn changes_to_the_account_the_app_is_open_with_wait() {
    let mut home = Home::new();
    let (_, a_two, b_two, _) = two_accounts(&home);
    run(&home, false);
    home.running(vec![process(7, DESKTOP_APP)]);
    retitle(&a_two, "Renamed in A", 500);

    // B is signed in and the app is open: its entry is left alone for now.
    let report = run(&home, false);
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("1 change waits"))
    );
    let waiting: Value = serde_json::from_str(&fs::read_to_string(&b_two).unwrap()).unwrap();
    assert_eq!(waiting["title"], json!("Chat two"));

    // A new chat can still be added to it: the app only has to be restarted to show it.
    let app = home.root.join("app");
    home.session(&app, "44444444-4444-4444-8444-444444444444");
    home.desktop_entry(
        A,
        "org-a",
        "four",
        "44444444-4444-4444-8444-444444444444",
        &app,
    );
    let report = run(&home, false);
    assert_eq!(report.applied.len(), 1, "{:?}", report.applied);
    assert_eq!(titles(&home, B, "org-b").len(), 4);

    // Once the app is closed, the update lands.
    home.running(Vec::new());
    run(&home, false);
    let updated: Value = serde_json::from_str(&fs::read_to_string(&b_two).unwrap()).unwrap();
    assert_eq!(updated["title"], json!("Renamed in A"));
}

#[test]
fn chats_without_a_transcript_are_not_handed_on() {
    let home = Home::new();
    two_accounts(&home);
    home.desktop_entry(
        A,
        "org-a",
        "ghost",
        "99999999-9999-4999-8999-999999999999",
        Path::new("/gone"),
    );
    let report = run(&home, false);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("skipped 1 chat: no transcript"))
    );
    assert_eq!(titles(&home, B, "org-b").len(), 3);
}

#[test]
fn a_dry_run_changes_nothing_and_remembers_nothing() {
    let mut home = Home::new();
    two_accounts(&home);
    home.rt.dry_run = true;
    let before = home.snapshot();
    let state = fs::read(sync::config_path(&home.rt.layout.chatkeep_home)).unwrap();
    let report = run(&home, false);
    assert_eq!(report.applied.len(), 2);
    assert!(home.snapshot() == before, "the dry run changed files");
    assert_eq!(
        fs::read(sync::config_path(&home.rt.layout.chatkeep_home)).unwrap(),
        state
    );
}

#[test]
fn profiles_keep_groups_of_accounts_apart() {
    let home = Home::new();
    two_accounts(&home);
    let app = home.root.join("app");
    home.desktop_entry(C, "org-c", "private", THIRD, &app);
    home.desktop_entry(C, "org-other", "x", THIRD, &app);
    let set = |name: &str, specs: &[&str]| {
        let specs: Vec<String> = specs.iter().map(|spec| spec.to_string()).collect();
        sync::set_profile(&home.rt, name, &specs).map_err(|err| format!("{err:#}"))
    };
    assert!(
        set("solo", &["aaaa"])
            .unwrap_err()
            .contains("at least two different accounts")
    );
    assert!(
        set("solo", &["aaaa", "aaaa"])
            .unwrap_err()
            .contains("at least two")
    );
    assert!(
        set("watch", &["aaaa", "bbbb"])
            .unwrap_err()
            .contains("cannot name a profile")
    );
    assert!(
        set("bad name", &["aaaa", "bbbb"])
            .unwrap_err()
            .contains("letters, digits")
    );
    assert!(
        set("x", &["aaaa", "zzzz"])
            .unwrap_err()
            .contains("has no account zzzz")
    );
    assert!(
        set("x", &["cccc", "aaaa"])
            .unwrap_err()
            .contains("several organizations")
    );
    // An account syncs in one profile only.
    assert!(
        set("private", &["aaaa", "cccc/org-c"])
            .unwrap_err()
            .contains("already syncs in profile work")
    );

    // Only the accounts of the profile are touched.
    run(&home, false);
    assert_eq!(home.desktop_entries(C, "org-c").len(), 1);

    assert!(sync::remove_profile(&home.rt, "work").unwrap());
    assert!(!sync::remove_profile(&home.rt, "work").unwrap());
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let err = sync::selected(&config, None).unwrap_err();
    assert!(format!("{err:#}").contains("no sync profile exists yet"));
}

#[test]
fn the_watcher_syncs_when_a_list_changes_and_only_then() {
    let home = Home::new();
    let (_, a_two, ..) = two_accounts(&home);
    let mut last = String::new();
    let first = sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    assert_eq!(first.applied.len(), 2);
    assert!(
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .is_none()
    );

    retitle(&a_two, "Renamed", 900);
    let after = sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    assert_eq!(after.applied.len(), 1, "{:?}", after.applied);
    assert!(
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .is_none()
    );

    // The watcher never removes: a deletion waits for a person.
    fs::remove_file(&a_two).unwrap();
    let pending = sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    assert!(pending.applied.is_empty());
    assert!(
        pending
            .warnings
            .iter()
            .any(|line| line.contains("deleted in one account"))
    );
    assert_eq!(titles(&home, B, "org-b").len(), 3);
}

#[test]
fn the_watcher_lets_a_focus_change_wait_for_the_next_real_change() {
    let home = Home::new();
    let (_, a_two, b_two, _) = two_accounts(&home);
    let mut last = String::new();
    sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    assert!(
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .is_none()
    );

    // The app only marks the chat as focused: no round.
    let focused = |file: &Path, at: u64| {
        let mut json: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
        json["lastFocusedAt"] = json!(at * 1000);
        fs::write(file, json.to_string()).unwrap();
        touch(file, at);
    };
    focused(&a_two, 900);
    assert!(
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .is_none()
    );
    let read = |file: &Path| -> Value {
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
    };
    assert_eq!(read(&b_two).get("lastFocusedAt"), None);

    // A real change: it goes, and the focus time goes with it.
    retitle(&a_two, "Renamed", 950);
    let after = sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    assert_eq!(after.applied.len(), 1, "{:?}", after.applied);
    let b = read(&b_two);
    assert_eq!(b["title"], json!("Renamed"));
    assert_eq!(b["lastFocusedAt"], json!(900_000));
}

#[test]
fn the_command_line_sets_up_and_runs_a_sync() {
    let home = Home::new();
    two_accounts(&home);
    sync::remove_profile(&home.rt, "work").unwrap();
    let err = cli(&home, &["claude", "sync"]).unwrap_err();
    assert!(format!("{err:#}").contains("no sync profile exists yet"));

    cli(&home, &["claude", "sync", "set", "work", "aaaa", "bbbb"]).unwrap();
    cli(&home, &["claude", "sync", "profiles"]).unwrap();
    cli(&home, &["claude", "sync", "-n"]).unwrap();
    assert_eq!(titles(&home, A, "org-a").len(), 2);
    cli(&home, &["claude", "sync", "work"]).unwrap();
    assert_eq!(titles(&home, A, "org-a").len(), 3);
    assert_eq!(titles(&home, B, "org-b").len(), 3);
    let err = cli(&home, &["claude", "sync", "nope"]).unwrap_err();
    assert!(format!("{err:#}").contains("no sync profile named nope"));
    cli(&home, &["claude", "sync", "rm", "work"]).unwrap();

    // `claude sync` runs on its own; only its action groups ask for an action.
    let args = |words: &[&str]| -> Vec<String> { words.iter().map(|w| w.to_string()).collect() };
    assert_eq!(help_request(&args(&["claude", "sync"])), None);
    assert_eq!(
        help_request(&args(&["claude", "sync", "auto"])),
        Some(args(&["claude", "sync", "auto"]))
    );
    assert_eq!(help_request(&args(&["claude"])), Some(args(&["claude"])));
}

#[test]
fn the_sync_log_says_which_chat_changed_how_and_folds_repeats() {
    let home = Home::new();
    let (_, a_two, ..) = two_accounts(&home);
    let state = home.rt.layout.chatkeep_home.clone();
    assert!(sync::read_log(&state).unwrap().is_empty());

    run(&home, false);
    let entries = sync::read_log(&state).unwrap();
    assert_eq!(entries.len(), 2);
    let added = entries.iter().find(|entry| entry.chat == SESSION).unwrap();
    assert_eq!(
        (
            added.action.as_str(),
            added.title.as_str(),
            added.source.as_str()
        ),
        ("add", "Chat one", "manual")
    );
    assert!(added.account.starts_with(B));
    assert_eq!(added.profile, "work");

    // The watcher renames the same chat three times in a row: one row, counted.
    let mut last = sync::fingerprint(&home.rt).unwrap();
    for (title, at) in [("First", 200), ("Second", 300), ("Third", 400)] {
        retitle(&a_two, title, at);
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
    }
    sync::log_note(&state, "waiting: something").unwrap();
    sync::log_note(&state, "waiting: something").unwrap();
    let entries = sync::read_log(&state).unwrap();
    assert_eq!(entries.len(), 4, "{entries:?}");
    let renamed = &entries[2];
    assert_eq!(renamed.times, 3);
    assert_eq!(renamed.action, "update");
    assert_eq!(renamed.title, "Third");
    assert_eq!(renamed.source, "watch");
    assert_eq!(renamed.changed, ["title"]);
    assert_eq!((entries[3].action.as_str(), entries[3].times), ("note", 2));
    // Two different chats added in a row stay two lines.
    assert_eq!((entries[0].times, entries[1].times), (1, 1));

    // A half-written line is skipped.
    let before = fs::read_to_string(sync::log_path(&state)).unwrap();
    fs::write(sync::log_path(&state), format!("{{\"cut\n{before}")).unwrap();
    assert_eq!(sync::read_log(&state).unwrap().len(), 4);
    cli(&home, &["claude", "sync", "log"]).unwrap();
    cli(&home, &["claude", "sync", "log", "--last", "2"]).unwrap();
}

fn pending(home: &Home) -> Vec<sync::Pending> {
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    sync::plan(&home.rt, "work", &config.profiles["work"])
        .unwrap()
        .pending()
}

/// Accounts in step, then A deletes chat one: it waits for a decision.
/// Returns the folder of B's list.
fn one_deleted_in_a(home: &Home) -> PathBuf {
    let (a_one, _, b_two, _) = two_accounts(home);
    run(home, false);
    fs::remove_file(&a_one).unwrap();
    run(home, false);
    b_two.parent().unwrap().to_path_buf()
}

#[test]
fn a_deleted_chat_waits_with_where_it_went_and_where_it_still_is() {
    let home = Home::new();
    one_deleted_in_a(&home);
    assert_eq!(
        pending(&home),
        vec![sync::Pending {
            kind: sync::Kind::Chat,
            chat: SESSION.to_string(),
            title: "Chat one".to_string(),
            deleted_in: vec![format!("{A}/org-a")],
            listed_in: vec![format!("{B}/org-b")],
            remove_waits: false,
            environment: None,
        }]
    );
}

#[test]
fn keeping_a_deleted_chat_stops_the_question_and_never_adds_it_back() {
    let home = Home::new();
    let b_dir = one_deleted_in_a(&home);
    let choices = [(SESSION.to_string(), sync::Choice::Keep)];
    let report = sync::decide(&home.rt, "work", &choices).unwrap();
    assert_eq!(
        report.applied,
        vec!["keep 1 chat (work) in bbbbbbbb-2222-4222-8222-222222222222"]
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);

    assert!(pending(&home).is_empty());
    let again = run(&home, false);
    assert!(again.applied.is_empty(), "{:?}", again.applied);
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    assert_eq!(titles(&home, A, "org-a").len(), 2);
    assert_eq!(titles(&home, B, "org-b").len(), 3);
    let log = sync::read_log(&home.rt.layout.chatkeep_home).unwrap();
    assert!(
        log.iter()
            .any(|entry| entry.action == "keep" && entry.chat == SESSION)
    );

    // Once B deletes it too, there is nothing left to keep.
    let b_one = fs::read_dir(&b_dir)
        .unwrap()
        .flatten()
        .map(|item| item.path())
        .find(|file| fs::read_to_string(file).is_ok_and(|raw| raw.contains(SESSION)))
        .unwrap();
    fs::remove_file(b_one).unwrap();
    run(&home, false);
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    assert!(config.profiles["work"].kept.is_empty());
    assert!(pending(&home).is_empty());
}

#[test]
fn putting_a_deleted_chat_back_lists_it_again_where_it_was_deleted() {
    let home = Home::new();
    one_deleted_in_a(&home);
    // A dry run says what would happen and changes nothing.
    let mut dry = home.rt.clone();
    dry.dry_run = true;
    let choices = [(SESSION[..8].to_string(), sync::Choice::Restore)];
    let planned = sync::decide(&dry, "work", &choices).unwrap();
    assert_eq!(planned.applied.len(), 1, "{:?}", planned.applied);
    assert!(planned.applied[0].starts_with("add 1 chat"));
    assert_eq!(pending(&home).len(), 1);
    assert_eq!(titles(&home, A, "org-a").len(), 2);

    let report = sync::decide(&home.rt, "work", &choices).unwrap();
    assert_eq!(report.applied, planned.applied);
    assert_eq!(titles(&home, A, "org-a").len(), 3);
    assert_eq!(titles(&home, B, "org-b").len(), 3);
    assert!(pending(&home).is_empty());
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn removing_a_deleted_chat_waits_while_the_app_is_open_with_that_account() {
    let mut home = Home::new();
    one_deleted_in_a(&home);
    home.running(vec![process(7, DESKTOP_APP)]);
    assert!(pending(&home)[0].remove_waits);
    let remove = [(SESSION.to_string(), sync::Choice::Remove)];
    let report = sync::decide(&home.rt, "work", &remove).unwrap();
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("1 removal waits")),
        "{:?}",
        report.warnings
    );
    assert_eq!(titles(&home, B, "org-b").len(), 3);
    assert_eq!(pending(&home).len(), 1);

    home.running(Vec::new());
    let report = sync::decide(&home.rt, "work", &remove).unwrap();
    assert_eq!(report.applied.len(), 1, "{:?}", report.applied);
    assert!(report.applied[0].starts_with("remove 1 chat"));
    assert_eq!(titles(&home, B, "org-b").len(), 2);
    assert!(pending(&home).is_empty());
}

#[test]
fn a_decision_names_a_chat_that_waits() {
    let home = Home::new();
    one_deleted_in_a(&home);
    let unknown = [(OTHER.to_string(), sync::Choice::Remove)];
    let err = sync::decide(&home.rt, "work", &unknown).unwrap_err();
    assert!(
        format!("{err:#}").contains("waits for a decision"),
        "{err:#}"
    );
    let twice = [
        (SESSION.to_string(), sync::Choice::Remove),
        (SESSION.to_string(), sync::Choice::Keep),
    ];
    let err = sync::decide(&home.rt, "work", &twice).unwrap_err();
    assert!(
        format!("{err:#}").contains("two different decisions"),
        "{err:#}"
    );
    assert_eq!(titles(&home, B, "org-b").len(), 3);
}

#[test]
fn the_command_line_shows_and_takes_decisions() {
    let home = Home::new();
    one_deleted_in_a(&home);
    cli(&home, &["claude", "sync", "pending"]).unwrap();
    cli(&home, &["claude", "sync", "pending", "work"]).unwrap();
    assert!(cli(&home, &["claude", "sync", "decide", "work"]).is_err());
    cli(
        &home,
        &["claude", "sync", "decide", "work", "--keep", SESSION, "-n"],
    )
    .unwrap();
    assert_eq!(pending(&home).len(), 1);
    cli(
        &home,
        &[
            "claude", "sync", "decide", "work", "--remove", SESSION, "-y",
        ],
    )
    .unwrap();
    assert!(pending(&home).is_empty());
    assert_eq!(titles(&home, B, "org-b").len(), 2);
}

#[test]
fn a_kept_chat_waits_again_when_another_account_deletes_it() {
    let home = Home::new();
    let b_dir = one_deleted_in_a(&home);
    let keep = [(SESSION.to_string(), sync::Choice::Keep)];
    sync::decide(&home.rt, "work", &keep).unwrap();
    assert!(pending(&home).is_empty());

    // A lists it again (copied from B), so A no longer counts as having deleted it.
    let b_one = fs::read_dir(&b_dir)
        .unwrap()
        .flatten()
        .map(|item| item.path())
        .find(|file| fs::read_to_string(file).is_ok_and(|raw| raw.contains(SESSION)))
        .unwrap();
    let a_dir = b_dir
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(A)
        .join("org-a");
    fs::copy(&b_one, a_dir.join("local_back.json")).unwrap();
    run(&home, false);
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    assert!(config.profiles["work"].kept.is_empty());

    // Now B deletes it: that is a new deletion, and it is asked about.
    fs::remove_file(&b_one).unwrap();
    run(&home, false);
    let waiting = pending(&home);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].deleted_in, vec![format!("{B}/org-b")]);
    assert_eq!(waiting[0].listed_in, vec![format!("{A}/org-a")]);
}

const TASKS: &str = "scheduled-tasks.json";

/// A scheduled task as the desktop app stores it.
fn task(id: &str, cron: &str, last_run: Option<&str>) -> Value {
    let mut task = json!({
        "id": id,
        "displayName": format!("Task {id}"),
        "cronExpression": cron,
        "enabled": true,
        "filePath": format!("/home/.claude/scheduled-tasks/{id}/SKILL.md"),
        "createdAt": 1_794_492_187_360u64,
        "cwd": "/home/app",
        "permissionMode": "default",
        "notifySessionId": format!("local_notify-{id}"),
    });
    if let Some(last_run) = last_run {
        task["lastRunAt"] = json!(last_run);
    }
    task
}

/// Write an account's task list, changed at `at` seconds since 1970.
fn write_tasks(dir: &Path, tasks: &[Value], at: u64) {
    let doc = json!({
        "scheduledTasks": tasks,
        "recordedSkips": {"kept": "as it was"},
        "sundayAliasBoundaryStamped": true,
    });
    fs::write(dir.join(TASKS), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    touch(&dir.join(TASKS), at);
}

fn read_tasks(dir: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(dir.join(TASKS)).unwrap()).unwrap()
}

fn task_ids(dir: &Path) -> Vec<String> {
    read_tasks(dir)["scheduledTasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_string())
        .collect()
}

/// Accounts A and B in step on chats, each with a task list. Returns both list folders.
fn two_task_lists(home: &Home, a: &[Value], b: &[Value]) -> (PathBuf, PathBuf) {
    let (a_one, _, b_two, _) = two_accounts(home);
    let (a_dir, b_dir) = (
        a_one.parent().unwrap().to_path_buf(),
        b_two.parent().unwrap().to_path_buf(),
    );
    write_tasks(&a_dir, a, 200);
    write_tasks(&b_dir, b, 100);
    (a_dir, b_dir)
}

#[test]
fn a_scheduled_task_is_listed_for_every_account_of_the_profile() {
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    let before_a = fs::read(a_dir.join(TASKS)).unwrap();

    let report = run(&home, false);
    assert!(
        report
            .applied
            .iter()
            .any(|line| line.starts_with("add 1 scheduled task (work)")),
        "{:?}",
        report.applied
    );
    assert_eq!(task_ids(&b_dir), ["mail"]);
    let added = &read_tasks(&b_dir)["scheduledTasks"][0];
    assert_eq!(added["cronExpression"], json!("0 12 * * *"));
    assert_eq!(added["permissionMode"], json!("default"));
    // The chat a task reports to belongs to the account that set it.
    assert!(added.get("notifySessionId").is_none());
    // Everything else in the list is left as it was, and A's list is not touched.
    assert_eq!(
        read_tasks(&b_dir)["recordedSkips"],
        json!({"kept": "as it was"})
    );
    assert_eq!(fs::read(a_dir.join(TASKS)).unwrap(), before_a);
    let log = sync::read_log(&home.rt.layout.chatkeep_home).unwrap();
    assert!(
        log.iter()
            .any(|entry| entry.kind == "task" && entry.chat == "task:mail")
    );

    // In step now: a second run has nothing to do.
    let again = run(&home, false);
    assert!(
        !again
            .applied
            .iter()
            .any(|line| line.contains("scheduled task")),
        "{:?}",
        again.applied
    );
}

#[test]
fn the_newest_copy_of_a_task_wins_and_the_newest_run_time_goes_everywhere() {
    let home = Home::new();
    // A changed the schedule last; B ran the task last.
    let (a_dir, b_dir) = two_task_lists(
        &home,
        &[task("mail", "0 9 * * *", Some("2026-11-26T11:00:00.000Z"))],
        &[task("mail", "0 12 * * *", Some("2026-11-27T11:00:00.000Z"))],
    );
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        let synced = &read_tasks(dir)["scheduledTasks"][0];
        assert_eq!(synced["cronExpression"], json!("0 9 * * *"), "{dir:?}");
        assert_eq!(
            synced["lastRunAt"],
            json!("2026-11-27T11:00:00.000Z"),
            "{dir:?}"
        );
        // Each account keeps the chat its own copy reports to.
        assert_eq!(synced["notifySessionId"], json!("local_notify-mail"));
    }
    assert!(
        !run(&home, false)
            .applied
            .iter()
            .any(|line| line.contains("scheduled task"))
    );
}

#[test]
fn a_task_change_for_the_account_the_app_is_open_with_waits() {
    let mut home = Home::new();
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    // B is signed in and the app is open: it keeps its task list in memory.
    home.running(vec![process(7, DESKTOP_APP)]);
    let report = run(&home, false);
    assert!(
        !report
            .applied
            .iter()
            .any(|line| line.contains("scheduled task")),
        "{:?}",
        report.applied
    );
    assert!(report.warnings.iter().any(|line| line.contains("waits")));
    assert!(task_ids(&b_dir).is_empty());

    home.running(Vec::new());
    run(&home, false);
    assert_eq!(task_ids(&b_dir), ["mail"]);
}

#[test]
fn a_deleted_task_waits_for_a_decision_like_a_chat() {
    let home = Home::new();
    let both = [
        task("mail", "0 12 * * *", None),
        task("backup", "0 3 * * *", None),
    ];
    let (a_dir, b_dir) = two_task_lists(&home, &both, &both);
    run(&home, false);
    // A deletes both tasks.
    write_tasks(&a_dir, &[], 300);

    let report = run(&home, false);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("2 scheduled tasks were deleted in one account")),
        "{:?}",
        report.warnings
    );
    assert!(task_ids(&a_dir).is_empty());
    assert_eq!(task_ids(&b_dir).len(), 2);
    let waiting = pending(&home);
    assert_eq!(waiting.len(), 2, "{waiting:?}");
    assert!(waiting.iter().all(|item| item.kind == sync::Kind::Task));
    assert_eq!(waiting[0].chat, "task:backup");
    assert_eq!(waiting[0].title, "Task backup");
    assert_eq!(waiting[0].deleted_in, vec![format!("{A}/org-a")]);

    // Keep one where it is, put the other back.
    let choices = [
        ("task:backup".to_string(), sync::Choice::Keep),
        ("task:mail".to_string(), sync::Choice::Restore),
    ];
    let report = sync::decide(&home.rt, "work", &choices).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(task_ids(&a_dir), ["mail"]);
    assert_eq!(task_ids(&b_dir).len(), 2);
    assert!(pending(&home).is_empty());
    let again = run(&home, false);
    assert!(again.applied.is_empty(), "{:?}", again.applied);
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    assert_eq!(task_ids(&a_dir), ["mail"]);
}

#[test]
fn removing_a_deleted_task_takes_it_from_the_other_account_only() {
    let home = Home::new();
    let both = [
        task("mail", "0 12 * * *", None),
        task("backup", "0 3 * * *", None),
    ];
    let (a_dir, b_dir) = two_task_lists(&home, &both, &both);
    run(&home, false);
    write_tasks(&a_dir, &[task("backup", "0 3 * * *", None)], 300);
    run(&home, false);

    let remove = [("task:mail".to_string(), sync::Choice::Remove)];
    let report = sync::decide(&home.rt, "work", &remove).unwrap();
    assert_eq!(
        report.applied,
        vec![format!("remove 1 scheduled task (work) -> {B}")]
    );
    assert_eq!(task_ids(&b_dir), ["backup"]);
    assert_eq!(task_ids(&a_dir), ["backup"]);
    assert_eq!(
        read_tasks(&b_dir)["recordedSkips"],
        json!({"kept": "as it was"})
    );
    assert!(pending(&home).is_empty());
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn an_account_without_a_readable_task_list_is_left_alone() {
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    run(&home, false);
    assert_eq!(task_ids(&b_dir), ["mail"]);

    // A's list is half written: nothing counts as deleted there, and B keeps its task.
    fs::write(a_dir.join(TASKS), "{ \"scheduledTasks\": [").unwrap();
    let report = run(&home, false);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("scheduled tasks of") && line.contains("left alone")),
        "{:?}",
        report.warnings
    );
    assert!(pending(&home).is_empty());
    assert_eq!(task_ids(&b_dir), ["mail"]);

    // A never had a list at all: the same.
    fs::remove_file(a_dir.join(TASKS)).unwrap();
    run(&home, false);
    assert!(pending(&home).is_empty());
    assert_eq!(task_ids(&b_dir), ["mail"]);
    assert!(!a_dir.join(TASKS).exists());
}

#[test]
fn a_dry_run_leaves_the_task_lists_alone() {
    let home = Home::new();
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    let mut dry = home.rt.clone();
    dry.dry_run = true;
    let config = sync::load(&dry.layout.chatkeep_home).unwrap();
    let plan = sync::plan(&dry, "work", &config.profiles["work"]).unwrap();
    let report = sync::execute(&dry, &plan, false, "manual").unwrap();
    assert!(
        report
            .applied
            .iter()
            .any(|line| line.contains("scheduled task"))
    );
    assert!(task_ids(&b_dir).is_empty());
}

#[test]
fn the_copy_that_changed_wins_even_when_another_list_was_written_later() {
    let home = Home::new();
    let same = [task("mail", "0 12 * * *", Some("2026-11-26T11:00:00.000Z"))];
    let (a_dir, b_dir) = two_task_lists(&home, &same, &same);
    run(&home, false);

    // The schedule is changed under A. Later the app runs the task under B and writes B's
    // whole list again, with the old schedule in it.
    write_tasks(
        &a_dir,
        &[task("mail", "0 9 * * *", Some("2026-11-26T11:00:00.000Z"))],
        300,
    );
    write_tasks(
        &b_dir,
        &[task("mail", "0 12 * * *", Some("2026-11-27T11:00:00.000Z"))],
        400,
    );
    let before = chrono::Utc::now() - chrono::Duration::milliseconds(1);
    run(&home, false);
    // The new schedule goes to B, and the newest run time to both, as the app keeps run
    // times for a new cron. B counts missed runs from now on.
    for dir in [&a_dir, &b_dir] {
        let synced = &read_tasks(dir)["scheduledTasks"][0];
        assert_eq!(synced["cronExpression"], json!("0 9 * * *"), "{dir:?}");
        assert_eq!(
            synced["lastRunAt"],
            json!("2026-11-27T11:00:00.000Z"),
            "{dir:?}"
        );
    }
    floor_at_least(&first_task(&b_dir), before);
    // A list never gets an older time than it had.
    let time = |dir: &Path| fs::metadata(dir.join(TASKS)).unwrap().modified().unwrap();
    assert!(time(&a_dir) >= SystemTime::UNIX_EPOCH + Duration::from_secs(300));
    assert!(time(&b_dir) >= SystemTime::UNIX_EPOCH + Duration::from_secs(400));
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn a_kept_task_stays_kept_while_the_deleting_account_cannot_be_read() {
    let home = Home::new();
    let one = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &one, &one);
    run(&home, false);
    write_tasks(&a_dir, &[], 300);
    run(&home, false);
    let keep = [("task:mail".to_string(), sync::Choice::Keep)];
    sync::decide(&home.rt, "work", &keep).unwrap();
    assert!(pending(&home).is_empty());

    // A's list is half written for one sync.
    fs::write(a_dir.join(TASKS), "{").unwrap();
    run(&home, false);
    write_tasks(&a_dir, &[], 500);
    let again = run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    assert!(again.applied.is_empty(), "{:?}", again.applied);
    assert!(task_ids(&a_dir).is_empty());
    assert_eq!(task_ids(&b_dir), ["mail"]);
}

#[test]
fn a_task_is_handed_to_no_one_while_an_account_that_knew_it_cannot_be_read() {
    let home = Home::new();
    let one = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &one, &one);
    run(&home, false);
    // A deleted the task, and then its list cannot be read.
    fs::write(a_dir.join(TASKS), "{").unwrap();
    let report = run(&home, false);
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert!(pending(&home).is_empty());
    assert_eq!(task_ids(&b_dir), ["mail"]);

    // Readable again and without the task: now it waits for a decision, and is not added back.
    write_tasks(&a_dir, &[], 500);
    run(&home, false);
    assert_eq!(pending(&home).len(), 1);
    assert!(task_ids(&a_dir).is_empty());
}

#[test]
fn task_records_survive_a_chatkeep_from_before_tasks_were_synced() {
    let home = Home::new();
    let one = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &one, &one);
    run(&home, false);
    write_tasks(&a_dir, &[], 300);
    run(&home, false);
    assert_eq!(pending(&home).len(), 1);

    // The file older versions read and rewrite holds nothing about tasks.
    let chatkeep = &home.rt.layout.chatkeep_home;
    let old_file = sync::config_path(chatkeep);
    let raw = fs::read_to_string(&old_file).unwrap();
    assert!(!raw.contains("task:"), "{raw}");
    assert!(sync::tasks_path(chatkeep).is_file());
    // An old version rewrites it from what it knows: only the accounts and their chats.
    let mut old: Value = serde_json::from_str(&raw).unwrap();
    old["profiles"]["work"]
        .as_object_mut()
        .unwrap()
        .remove("kept");
    fs::write(&old_file, serde_json::to_string_pretty(&old).unwrap()).unwrap();

    // The deleted task still waits and is not added back.
    run(&home, false);
    assert_eq!(pending(&home).len(), 1);
    assert!(task_ids(&a_dir).is_empty());
    assert_eq!(task_ids(&b_dir), ["mail"]);
}

fn cron(dir: &Path) -> Value {
    read_tasks(dir)["scheduledTasks"][0]["cronExpression"].clone()
}

/// What `chatkeep claude sync pending work` prints.
fn pending_text(home: &Home) -> String {
    let command = Cli::parse_from(["chatkeep", "claude", "sync", "pending", "work"])
        .command
        .unwrap();
    match chatkeep::claude_cmd::perform(&home.rt, command).unwrap() {
        chatkeep::cli::Outcome::Text { text, .. } => text,
        _ => panic!("sync pending answers with text"),
    }
}

#[test]
fn the_words_about_what_waits_cover_scheduled_tasks() {
    let home = Home::new();
    let one = [task("mail", "0 12 * * *", None)];
    let (a_dir, _) = two_task_lists(&home, &one, &one);
    run(&home, false);
    let none = pending_text(&home);
    assert!(
        none.contains("work: nothing waits for a decision"),
        "{none}"
    );

    write_tasks(&a_dir, &[], 300);
    run(&home, false);
    let waiting = pending_text(&home);
    assert!(waiting.contains("Task mail (scheduled task)"), "{waiting}");
    assert!(waiting.contains("task:mail"), "{waiting}");
    let twice = [
        ("task:mail".to_string(), sync::Choice::Keep),
        ("task:mail".to_string(), sync::Choice::Restore),
    ];
    let err = sync::decide(&home.rt, "work", &twice).unwrap_err();
    assert_eq!(format!("{err:#}"), "task:mail got two different decisions");
}

#[test]
fn an_account_that_joins_takes_the_task_as_the_profile_has_it() {
    let home = Home::new();
    let noon = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &noon, &noon);
    run(&home, false);
    // The schedule is changed under A and reaches B: the profile agrees on 09:00 now.
    write_tasks(&a_dir, &[task("mail", "0 9 * * *", None)], 300);
    run(&home, false);
    assert_eq!(cron(&b_dir), json!("0 9 * * *"));

    // C still lists the task as it was when C last synced with this profile, and joins again.
    let app = home.root.join("app");
    let c_dir = home
        .desktop_entry(C, "org-c", "own", THIRD, &app)
        .parent()
        .unwrap()
        .to_path_buf();
    write_tasks(&c_dir, &noon, 50);
    sync::add_to_profile(&home.rt, "work", &["cccc".to_string()]).unwrap();
    run(&home, false);
    for dir in [&a_dir, &b_dir, &c_dir] {
        assert_eq!(cron(dir), json!("0 9 * * *"), "{dir:?}");
    }
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn an_account_that_joins_while_the_app_is_open_with_it_still_takes_the_profiles_task() {
    let mut home = Home::new();
    let noon = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &noon, &noon);
    run(&home, false);
    write_tasks(&a_dir, &[task("mail", "0 9 * * *", None)], 300);
    run(&home, false);

    // C joins while the app is open with it, so its copy from before waits to be replaced.
    let app = home.root.join("app");
    let c_dir = home
        .desktop_entry(C, "org-c", "own", THIRD, &app)
        .parent()
        .unwrap()
        .to_path_buf();
    write_tasks(&c_dir, &noon, 50);
    home.signed_in(C);
    home.running(vec![process(7, DESKTOP_APP)]);
    sync::add_to_profile(&home.rt, "work", &["cccc".to_string()]).unwrap();
    run(&home, false);
    assert_eq!(cron(&c_dir), json!("0 12 * * *"));

    // The task runs under C, so the app writes C's list once more. Then the app is quit.
    let ran = task("mail", "0 12 * * *", Some("2026-11-28T11:00:00.000Z"));
    write_tasks(&c_dir, &[ran], 600);
    home.running(Vec::new());
    run(&home, false);
    for dir in [&a_dir, &b_dir, &c_dir] {
        assert_eq!(cron(dir), json!("0 9 * * *"), "{dir:?}");
    }
}

#[test]
fn a_change_made_while_an_account_could_not_be_read_wins_once_it_can() {
    let home = Home::new();
    let noon = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &noon, &noon);
    run(&home, false);

    // A's list cannot be read for one sync, and meanwhile the schedule is changed under B.
    fs::write(a_dir.join(TASKS), "{").unwrap();
    write_tasks(&b_dir, &[task("mail", "0 9 * * *", None)], 300);
    run(&home, false);
    assert_eq!(cron(&b_dir), json!("0 9 * * *"));

    // A's list can be read again and holds the task as A last agreed to it. The app wrote it
    // last, but only B changed the task.
    write_tasks(&a_dir, &noon, 400);
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        assert_eq!(cron(dir), json!("0 9 * * *"), "{dir:?}");
    }
}

#[test]
fn every_organization_of_the_account_the_app_is_open_with_waits() {
    let mut home = Home::new();
    let app = home.folder("app");
    home.session(&app, THIRD);
    let folder = |org: &str, name: &str| {
        home.desktop_entry(C, org, name, THIRD, &app)
            .parent()
            .unwrap()
            .to_path_buf()
    };
    let (open, other) = (folder("org-c", "one"), folder("org-other", "two"));
    write_tasks(&open, &[task("mail", "0 12 * * *", None)], 200);
    write_tasks(&other, &[], 100);
    let specs = ["cccc/org-c".to_string(), "cccc/org-other".to_string()];
    sync::set_profile(&home.rt, "orgs", &specs).unwrap();
    // The app is open with C; which of its organizations is open is not known.
    home.signed_in(C);
    home.running(vec![process(7, DESKTOP_APP)]);
    let sync_orgs = |home: &Home| {
        let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
        let plan = sync::plan(&home.rt, "orgs", &config.profiles["orgs"]).unwrap();
        sync::execute(&home.rt, &plan, false, "manual").unwrap()
    };
    let report = sync_orgs(&home);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("for the account the desktop app is open with")),
        "{:?}",
        report.warnings
    );
    assert!(task_ids(&other).is_empty());

    home.running(Vec::new());
    sync_orgs(&home);
    assert_eq!(task_ids(&other), ["mail"]);
}

#[test]
fn task_changes_wait_while_the_app_is_open_and_its_account_cannot_be_told() {
    let mut home = Home::new();
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    // The app is open, but which account it holds cannot be read from its settings right now.
    home.running(vec![process(7, DESKTOP_APP)]);
    let settings = home
        .rt
        .layout
        .desktop_dir
        .clone()
        .unwrap()
        .join("config.json");
    fs::write(&settings, "{ \"lastKnownAcc").unwrap();
    let report = run(&home, false);
    assert!(
        !report
            .applied
            .iter()
            .any(|line| line.contains("scheduled task")),
        "{:?}",
        report.applied
    );
    assert!(task_ids(&b_dir).is_empty());

    home.signed_in(A);
    run(&home, false);
    assert_eq!(task_ids(&b_dir), ["mail"]);
}

#[test]
fn a_task_change_survives_a_sync_that_found_its_list_half_written() {
    let mut home = Home::new();
    let noon = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &noon, &noon);
    run(&home, false);

    // The app is open with A, and the schedule is changed there. A sync reads A's list while
    // the app is still writing it.
    home.signed_in(A);
    home.running(vec![process(7, DESKTOP_APP)]);
    fs::write(a_dir.join(TASKS), "{ \"scheduledTasks\": [").unwrap();
    run(&home, false);
    // The app is done writing: the change reaches B.
    write_tasks(&a_dir, &[task("mail", "0 9 * * *", None)], 500);
    run(&home, false);
    assert_eq!(cron(&b_dir), json!("0 9 * * *"));

    home.running(Vec::new());
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        assert_eq!(cron(dir), json!("0 9 * * *"), "{dir:?}");
    }
}

#[test]
fn a_task_list_the_app_opened_after_the_plan_is_left_alone() {
    let mut home = Home::new();
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    // The plan is made while the app is closed. Before it is carried out (a person answers a
    // question in between), the app opens with B and reads B's list.
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let plan = sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap();
    home.running(vec![process(7, DESKTOP_APP)]);
    let report = sync::execute(&home.rt, &plan, false, "manual").unwrap();
    assert!(
        !report
            .applied
            .iter()
            .any(|line| line.contains("scheduled task")),
        "{:?}",
        report.applied
    );
    assert!(
        report.warnings.iter().any(|line| line.contains("waits")),
        "{:?}",
        report.warnings
    );
    assert!(task_ids(&b_dir).is_empty());

    home.running(Vec::new());
    run(&home, false);
    assert_eq!(task_ids(&b_dir), ["mail"]);
}

fn scan_floor(dir: &Path) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    let floor = read_tasks(dir)["scheduledTasks"][0]["missedRunScanFloor"].clone();
    let floor = floor.as_str()?;
    assert!(floor.ends_with('Z'), "{floor}");
    Some(chrono::DateTime::parse_from_rfc3339(floor).unwrap())
}

#[test]
fn a_copied_task_does_not_catch_up_old_runs_in_the_account_it_is_copied_to() {
    let home = Home::new();
    let ran = task("mail", "0 12 * * *", Some("2026-11-20T11:00:00.000Z"));
    let (a_dir, b_dir) = two_task_lists(&home, &[ran], &[]);
    let before_a = fs::read(a_dir.join(TASKS)).unwrap();
    let before = chrono::Utc::now() - chrono::Duration::milliseconds(1);
    run(&home, false);
    // The app runs one missed run when it opens a list, counted from this floor on.
    let floor = scan_floor(&b_dir).expect("the copy has a floor");
    assert!(floor >= before, "{floor} is before {before}");
    assert!(floor <= chrono::Utc::now());
    // The account the task came from keeps its own list as it was.
    assert_eq!(fs::read(a_dir.join(TASKS)).unwrap(), before_a);
    assert!(run(&home, false).applied.is_empty());

    // A floor of its own is no change of the task: the schedule changed under A still wins.
    // B gets the new schedule and keeps its own floor, as it is later than now.
    write_tasks(
        &a_dir,
        &[task("mail", "0 9 * * *", Some("2026-11-20T11:00:00.000Z"))],
        900,
    );
    let mut later = read_tasks(&b_dir)["scheduledTasks"][0].clone();
    later["missedRunScanFloor"] = json!("2099-01-01T00:00:00.000Z");
    write_tasks(&b_dir, &[later], 1000);
    run(&home, false);
    assert_eq!(cron(&a_dir), json!("0 9 * * *"));
    assert_eq!(cron(&b_dir), json!("0 9 * * *"));
    assert_eq!(
        read_tasks(&b_dir)["scheduledTasks"][0]["missedRunScanFloor"],
        json!("2099-01-01T00:00:00.000Z")
    );
    assert_eq!(scan_floor(&a_dir), None);
}

#[test]
fn a_task_the_app_would_not_take_is_never_written_to_a_list() {
    let home = Home::new();
    let good = task("mail", "0 12 * * *", None);
    let mut mode = task("mode", "0 1 * * *", None);
    mode["permissionMode"] = json!("everything");
    let mut carried = task("carried", "0 2 * * *", None);
    carried["permissionModeCarried"] = json!(false);
    let mut run_time = task("runtime", "0 3 * * *", None);
    run_time["lastRunAt"] = json!("yesterday");
    let mut created = task("created", "0 4 * * *", None);
    created["createdAt"] = json!("1794492187360");
    let named = task("Mail Copy", "0 5 * * *", None);
    let (_, b_dir) = two_task_lists(&home, &[good, mode, carried, run_time, created, named], &[]);
    let report = run(&home, false);
    // The app takes any text as a run time, and sets a carried permission mode that is not
    // `true` aside without failing: those two are copied.
    let mut ids = task_ids(&b_dir);
    ids.sort();
    assert_eq!(ids, ["carried", "mail", "runtime"]);
    for (id, field) in [
        ("mode", "permissionMode"),
        ("created", "createdAt"),
        ("Mail Copy", "id"),
    ] {
        assert!(
            report.warnings.iter().any(|line| line
                == &format!(
                    "scheduled task Task {id} is not copied: the desktop app would not take its {field}"
                )),
            "{id}: {:?}",
            report.warnings
        );
    }
}

#[test]
fn a_run_time_the_app_would_not_read_never_spreads_to_other_accounts() {
    let home = Home::new();
    let read_well = task("mail", "0 12 * * *", Some("2026-11-27T11:00:00.000Z"));
    let mut garbled = task("mail", "0 12 * * *", None);
    garbled["lastRunAt"] = json!("never");
    let (a_dir, b_dir) = two_task_lists(&home, &[read_well], &[garbled]);
    run(&home, false);
    // The app reads any text there, so B's list is one it can read. The time that is a time
    // goes to both; the other goes nowhere.
    for dir in [&a_dir, &b_dir] {
        assert_eq!(
            read_tasks(dir)["scheduledTasks"][0]["lastRunAt"],
            json!("2026-11-27T11:00:00.000Z"),
            "{dir:?}"
        );
    }
}

/// A task whose permission mode the app does not take: one such task empties the whole list.
fn unreadable_task(id: &str) -> Value {
    let mut task = task(id, "0 4 * * *", None);
    task["permissionMode"] = json!("everything");
    task
}

fn unreadable_lists(home: &Home) -> BTreeSet<String> {
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    config.profiles["work"].task_unreadable.clone()
}

#[test]
fn a_task_list_the_app_cannot_read_is_left_alone_and_gets_its_tasks_back_once_it_can() {
    let home = Home::new();
    let both = [
        task("mail", "0 12 * * *", None),
        task("backup", "0 3 * * *", None),
    ];
    let (a_dir, b_dir) = two_task_lists(&home, &both, &both);
    run(&home, false);

    // A's list gets a task the app rejects, and "backup" is gone from it. B gets a new task.
    let a_now = [task("mail", "0 12 * * *", None), unreadable_task("broken")];
    write_tasks(&a_dir, &a_now, 300);
    let b_now = [
        task("mail", "0 12 * * *", None),
        task("backup", "0 3 * * *", None),
        task("news", "0 7 * * *", None),
    ];
    write_tasks(&b_dir, &b_now, 300);
    let held = fs::read(a_dir.join(TASKS)).unwrap();
    let report = run(&home, false);
    // Nothing is added to A's list or changed in it, and the sync says why.
    assert_eq!(fs::read(a_dir.join(TASKS)).unwrap(), held);
    let note = format!(
        "scheduled tasks of {A} left alone: the desktop app cannot read its task list (permissionMode of Task broken)"
    );
    assert!(report.warnings.contains(&note), "{:?}", report.warnings);
    // What A's list misses is not taken for deleted there.
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    assert_eq!(task_ids(&b_dir), ["mail", "backup", "news"]);
    assert_eq!(
        unreadable_lists(&home),
        BTreeSet::from([format!("{A}/org-a")])
    );

    // The app shows A an empty list, and its next write saves only what it has: a new task.
    write_tasks(&a_dir, &[task("fresh", "0 8 * * *", None)], 600);
    run(&home, false);
    // The app dropped the old tasks: they come back without a question, like to an account
    // that never had them, so they do not catch up on old runs either.
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    let mut ids = task_ids(&a_dir);
    ids.sort();
    assert_eq!(ids, ["backup", "fresh", "mail", "news"]);
    for given_back in read_tasks(&a_dir)["scheduledTasks"].as_array().unwrap() {
        if given_back["id"] != json!("fresh") {
            assert!(given_back["missedRunScanFloor"].is_string(), "{given_back}");
        }
    }
    assert!(task_ids(&b_dir).contains(&"fresh".to_string()));
    assert!(unreadable_lists(&home).is_empty());

    // From now on a task deleted in A is a deletion again.
    let without_mail: Vec<Value> = read_tasks(&a_dir)["scheduledTasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|task| task["id"] != json!("mail"))
        .cloned()
        .collect();
    write_tasks(&a_dir, &without_mail, 900);
    run(&home, false);
    let waiting = pending(&home);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].chat, "task:mail");
    assert_eq!(waiting[0].deleted_in, vec![format!("{A}/org-a")]);
}

#[test]
fn tasks_the_app_dropped_come_back_once_the_app_lets_go_of_the_list() {
    let mut home = Home::new();
    let one = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &one, &one);
    run(&home, false);
    write_tasks(
        &a_dir,
        &[task("mail", "0 12 * * *", None), unreadable_task("broken")],
        300,
    );
    run(&home, false);

    // The app opens A: it shows an empty list, saves only a new task, and holds the list.
    home.signed_in(A);
    home.running(vec![process(7, DESKTOP_APP)]);
    write_tasks(&a_dir, &[task("fresh", "0 8 * * *", None)], 600);
    run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    assert_eq!(task_ids(&a_dir), ["fresh"]);
    assert!(task_ids(&b_dir).contains(&"fresh".to_string()));
    run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));

    // Deleting the new task in A is a deletion like any other.
    write_tasks(&a_dir, &[], 700);
    run(&home, false);
    let waiting = pending(&home);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].chat, "task:fresh");

    // Once the app is quit, the task it dropped comes back to A.
    home.running(Vec::new());
    run(&home, false);
    assert_eq!(task_ids(&a_dir), ["mail"]);
}

#[test]
fn an_account_with_tasks_on_record_whose_list_cannot_be_read_is_named() {
    let home = Home::new();
    let one = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &one, &one);
    run(&home, false);
    // B deletes its task and A's list cannot be read: no account lists a task now.
    write_tasks(&b_dir, &[], 300);
    fs::write(a_dir.join(TASKS), "{").unwrap();
    let report = run(&home, false);
    let note = format!(
        "scheduled tasks of {A} left alone: the account has a scheduled task list that cannot be read right now"
    );
    assert!(report.warnings.contains(&note), "{:?}", report.warnings);
}

#[test]
fn the_watcher_runs_when_the_app_switches_accounts() {
    let mut home = Home::new();
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    // The app is open with B, so the task waits for B.
    home.running(vec![process(7, DESKTOP_APP)]);
    let mut last = String::new();
    sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    assert!(task_ids(&b_dir).is_empty());

    // The app switches to A: no list changes, but B's list is free now.
    home.signed_in(A);
    let round = sync::watch_round(&home.rt, None, &mut last).unwrap();
    assert!(round.is_some());
    assert_eq!(task_ids(&b_dir), ["mail"]);
}

fn help_texts(command: &clap::Command, out: &mut Vec<String>) {
    for text in [command.get_about(), command.get_long_about()]
        .into_iter()
        .flatten()
    {
        out.push(text.to_string());
    }
    for arg in command.get_arguments() {
        for text in [arg.get_help(), arg.get_long_help()].into_iter().flatten() {
            out.push(text.to_string());
        }
    }
    for sub in command.get_subcommands() {
        help_texts(sub, out);
    }
}

#[test]
fn the_words_of_the_sync_commands_cover_scheduled_tasks() {
    use clap::CommandFactory;
    let root = Cli::command();
    let claude = root.find_subcommand("claude").unwrap();
    let mut texts = Vec::new();
    help_texts(claude.find_subcommand("sync").unwrap(), &mut texts);
    let about_chats: Vec<&String> = texts.iter().filter(|text| text.contains("chat")).collect();
    assert!(!about_chats.is_empty());
    for text in about_chats {
        assert!(text.contains("task"), "{text}");
    }
    let overview = chatkeep::ui::help_text(chatkeep::ui::Theme::plain(), 200);
    assert!(!overview.contains("chat lists"), "{overview}");
    assert!(
        chatkeep::claude_cmd::WATCH_START.contains("task lists"),
        "{}",
        chatkeep::claude_cmd::WATCH_START
    );
}

#[test]
fn a_task_whose_only_copy_the_app_would_not_take_is_not_put_back() {
    let home = Home::new();
    // An id the app does not take: it leaves out that one task and reads the rest of the list.
    let one = [task("Mail Copy", "0 12 * * *", None)];
    let (a_dir, _) = two_task_lists(&home, &one, &one);
    run(&home, false);
    write_tasks(&a_dir, &[], 300);
    assert_eq!(pending(&home).len(), 1);

    let restore = [("task:Mail Copy".to_string(), sync::Choice::Restore)];
    let report = sync::decide(&home.rt, "work", &restore).unwrap();
    assert!(report.applied.is_empty(), "{:?}", report.applied);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("the desktop app would not take its id")),
        "{:?}",
        report.warnings
    );
    assert!(
        !report.warnings.iter().any(|line| line.contains("is open")),
        "{:?}",
        report.warnings
    );
    assert!(task_ids(&a_dir).is_empty());
    assert_eq!(pending(&home).len(), 1);
}

/// What the desktop app writes into a task after a run, besides the run times.
fn observed(runs: u64) -> Value {
    json!({
        "promptHash": "h", "promptSalt": "s", "observedToolsVersion": 2,
        "runsObserved": runs, "localMcpRuns": 0, "chromeRuns": 0, "computerUseRuns": 0,
        "requestFolderAccessRuns": 0, "firstRunAt": 1, "lastRunAt": 2
    })
}

fn first_task(dir: &Path) -> Value {
    read_tasks(dir)["scheduledTasks"][0].clone()
}

fn floor_at_least(task: &Value, at: chrono::DateTime<chrono::Utc>) {
    let floor = task["missedRunScanFloor"]
        .as_str()
        .unwrap_or_else(|| panic!("no scan floor: {task}"));
    let floor = chrono::DateTime::parse_from_rfc3339(floor).unwrap();
    assert!(floor >= at, "scan floor {floor} is before {at}: {task}");
}

#[test]
fn what_a_run_writes_into_a_task_is_no_change_and_stays_with_its_account() {
    let home = Home::new();
    let mut noon = task("mail", "0 12 * * *", None);
    noon["watcher"] =
        json!({"scriptPath": "/home/w.js", "mcpTools": ["mail"], "lastCursors": {"inbox": "1"}});
    let (a_dir, b_dir) = two_task_lists(&home, &[noon.clone()], &[noon.clone()]);
    run(&home, false);

    // The schedule is changed under B. Later the task runs under A, and the app writes the
    // run time, what the run used, and how far the watcher got.
    let mut edited = noon.clone();
    edited["cronExpression"] = json!("0 9 * * *");
    write_tasks(&b_dir, &[edited], 300);
    let mut ran = noon.clone();
    ran["lastRunAt"] = json!("2026-11-28T11:00:00.000Z");
    ran["lastScheduledFor"] = json!("2026-11-28T11:00:00.000Z");
    ran["observedToolUse"] = observed(1);
    ran["watcher"]["lastCursors"] = json!({"inbox": "2"});
    write_tasks(&a_dir, &[ran], 400);
    let before = chrono::Utc::now() - chrono::Duration::milliseconds(1);
    run(&home, false);

    let (a, b) = (first_task(&a_dir), first_task(&b_dir));
    assert_eq!(a["cronExpression"], json!("0 9 * * *"), "{a}");
    assert_eq!(b["cronExpression"], json!("0 9 * * *"), "{b}");
    // What a run leaves behind stays with the account it ran under.
    assert_eq!(a["observedToolUse"], observed(1));
    assert!(b.get("observedToolUse").is_none(), "{b}");
    assert_eq!(a["watcher"]["lastCursors"], json!({"inbox": "2"}));
    assert_eq!(b["watcher"]["lastCursors"], json!({"inbox": "1"}));
    // A new cron keeps the run times, as the app keeps them: the run under A counts for
    // both. A counts missed runs from now on.
    assert_eq!(a["lastRunAt"], json!("2026-11-28T11:00:00.000Z"), "{a}");
    assert_eq!(b["lastRunAt"], json!("2026-11-28T11:00:00.000Z"), "{b}");
    floor_at_least(&a, before);
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn a_one_time_task_set_to_a_new_time_gets_no_old_run_time_back() {
    let home = Home::new();
    let mut ran = task("remind", "unused", Some("2026-11-20T09:00:00.000Z"));
    ran.as_object_mut().unwrap().remove("cronExpression");
    ran["fireAt"] = json!(1_795_165_200_000u64);
    ran["lastScheduledFor"] = json!("2026-11-20T09:00:00.000Z");
    ran["enabled"] = json!(false);
    let (a_dir, b_dir) = two_task_lists(&home, &[ran.clone()], &[ran.clone()]);
    run(&home, false);
    // A new time under A: the app clears the run times, or the task would never fire.
    let mut rearmed = ran.clone();
    let object = rearmed.as_object_mut().unwrap();
    object.remove("lastRunAt");
    object.remove("lastScheduledFor");
    rearmed["fireAt"] = json!(1_796_000_000_000u64);
    rearmed["enabled"] = json!(true);
    write_tasks(&a_dir, &[rearmed], 300);
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        let now = first_task(dir);
        assert_eq!(now["fireAt"], json!(1_796_000_000_000u64), "{dir:?}");
        assert_eq!(now["enabled"], json!(true), "{dir:?}");
        assert!(now.get("lastRunAt").is_none(), "{now}");
        assert!(now.get("lastScheduledFor").is_none(), "{now}");
    }
}

#[test]
fn a_recurring_task_made_one_time_gets_no_old_run_time_back() {
    let home = Home::new();
    let mut daily = task("remind", "0 9 * * *", Some("2026-11-27T08:00:00.000Z"));
    daily["lastScheduledFor"] = json!("2026-11-27T08:00:00.000Z");
    let (a_dir, b_dir) = two_task_lists(&home, &[daily.clone()], &[daily.clone()]);
    run(&home, false);
    let mut once = daily.clone();
    let object = once.as_object_mut().unwrap();
    object.remove("cronExpression");
    object.remove("lastRunAt");
    object.remove("lastScheduledFor");
    once["fireAt"] = json!(1_796_000_000_000u64);
    write_tasks(&a_dir, &[once], 300);
    run(&home, false);
    let b = first_task(&b_dir);
    assert_eq!(b["fireAt"], json!(1_796_000_000_000u64), "{b}");
    assert!(b.get("cronExpression").is_none(), "{b}");
    assert!(b.get("lastRunAt").is_none(), "{b}");
    assert!(b.get("lastScheduledFor").is_none(), "{b}");
}

#[test]
fn a_run_started_by_hand_is_not_followed_by_an_older_scheduled_run_time() {
    let home = Home::new();
    let mut daily = task("mail", "0 12 * * *", Some("2026-11-26T11:00:00.000Z"));
    daily["lastScheduledFor"] = json!("2026-11-26T11:00:00.000Z");
    let (a_dir, b_dir) = two_task_lists(&home, &[daily.clone()], &[daily.clone()]);
    run(&home, false);
    // A run by hand under A: the app sets the run time and clears the scheduled one, so it
    // counts missed runs from that run on.
    let mut by_hand = daily.clone();
    by_hand["lastRunAt"] = json!("2026-11-27T13:00:00.000Z");
    by_hand.as_object_mut().unwrap().remove("lastScheduledFor");
    write_tasks(&a_dir, &[by_hand], 300);
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        let now = first_task(dir);
        assert_eq!(now["lastRunAt"], json!("2026-11-27T13:00:00.000Z"), "{now}");
        assert!(now.get("lastScheduledFor").is_none(), "{now}");
    }
}

#[test]
fn a_task_switched_on_elsewhere_counts_missed_runs_from_when_it_reaches_an_account() {
    let home = Home::new();
    let mut off = task("mail", "0 9 * * *", Some("2026-11-24T08:00:00.000Z"));
    off["lastScheduledFor"] = json!("2026-11-24T08:00:00.000Z");
    off["enabled"] = json!(false);
    let (a_dir, b_dir) = two_task_lists(&home, &[off.clone()], &[off.clone()]);
    run(&home, false);
    let mut on = off.clone();
    on["enabled"] = json!(true);
    on["missedRunScanFloor"] = json!("2026-11-30T15:00:00.000Z");
    write_tasks(&a_dir, &[on], 300);
    let before = chrono::Utc::now() - chrono::Duration::milliseconds(1);
    run(&home, false);
    let b = first_task(&b_dir);
    assert_eq!(b["enabled"], json!(true));
    floor_at_least(&b, before);
}

#[test]
fn a_task_list_the_app_schema_rejects_is_read_as_the_app_reads_it() {
    let home = Home::new();
    let both = [
        task("mail", "0 12 * * *", None),
        task("backup", "0 3 * * *", None),
    ];
    let (a_dir, b_dir) = two_task_lists(&home, &both, &both);
    run(&home, false);
    // An id that is not text empties the whole list for the app: nothing is deleted there.
    let mut numbered = task("x", "0 5 * * *", None);
    numbered["id"] = json!(5);
    write_tasks(&a_dir, &[task("mail", "0 12 * * *", None), numbered], 300);
    let report = run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    assert!(
        report.warnings.iter().any(|line| line.starts_with(&format!(
            "scheduled tasks of {A} left alone: the desktop app cannot read its task list"
        ))),
        "{:?}",
        report.warnings
    );

    // Each of these fails the app's own reading of a task: none of them is copied.
    let bad = |id: &str, field: &str, value: Value| {
        let mut task = task(id, "0 4 * * *", None);
        task[field] = value;
        task
    };
    let odd = [
        bad("cron", "cronExpression", json!(5)),
        bad("fire", "fireAt", json!("tomorrow")),
        bad("named", "displayName", Value::Null),
        bad("folders", "userSelectedFolders", json!(["/home", 3])),
        bad("chrome", "chromePermissionMode", json!("always")),
        bad("watch", "watcher", json!({"scriptPath": "/home/w.js"})),
        bad("worktree", "useWorktree", json!("yes")),
        // A wrong approval empties A's list for the app, but approvals stay with their
        // account: the copy goes without it.
        bad(
            "granted",
            "approvedPermissions",
            json!([{"ruleContent": "x"}]),
        ),
    ];
    let mut a_list = vec![
        task("mail", "0 12 * * *", None),
        task("backup", "0 3 * * *", None),
    ];
    a_list.extend(odd.iter().cloned());
    write_tasks(&a_dir, &a_list, 500);
    let report = run(&home, false);
    let mut ids = task_ids(&b_dir);
    ids.sort();
    assert_eq!(ids, ["backup", "granted", "mail"], "{:?}", report.warnings);
    let granted = read_tasks(&b_dir)["scheduledTasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == json!("granted"))
        .cloned()
        .unwrap();
    assert!(granted.get("approvedPermissions").is_none(), "{granted}");
    for (id, field) in [
        ("cron", "cronExpression"),
        ("fire", "fireAt"),
        ("named", "displayName"),
        ("folders", "userSelectedFolders"),
        ("chrome", "chromePermissionMode"),
        ("watch", "watcher"),
        ("worktree", "useWorktree"),
    ] {
        let title = if id == "named" {
            id.to_string()
        } else {
            format!("Task {id}")
        };
        let note = format!(
            "scheduled task {title} is not copied: the desktop app would not take its {field}"
        );
        assert!(
            report.warnings.contains(&note),
            "{note}: {:?}",
            report.warnings
        );
    }
}

#[test]
fn where_a_task_belongs_in_its_organization_is_not_copied_to_another() {
    let home = Home::new();
    let mut mail = task("mail", "0 12 * * *", None);
    mail["spaceId"] = json!("space-a");
    mail["userSelectedProjectUuids"] = json!(["project-a"]);
    mail["approvedPermissions"] = json!([{"toolName": "mcp__mail__send"}]);
    let (a_dir, b_dir) = two_task_lists(&home, &[mail.clone()], &[]);
    run(&home, false);
    let b = first_task(&b_dir);
    for field in ["spaceId", "userSelectedProjectUuids", "approvedPermissions"] {
        assert!(b.get(field).is_none(), "{field}: {b}");
    }
    // B's own space is no change, and stays B's.
    let mut own = b.clone();
    own["spaceId"] = json!("space-b");
    write_tasks(&b_dir, &[own], 900);
    run(&home, false);
    assert_eq!(first_task(&a_dir)["spaceId"], json!("space-a"));
    assert_eq!(first_task(&b_dir)["spaceId"], json!("space-b"));
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn chats_are_synced_even_when_a_task_list_cannot_be_written() {
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let plan = sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap();
    // B's task list turns unreadable before the plan is carried out.
    fs::write(b_dir.join(TASKS), "{").unwrap();
    let report = sync::execute(&home.rt, &plan, false, "manual").unwrap();
    assert!(
        report.warnings.iter().any(|line| line
            .starts_with(&format!("scheduled tasks of {B} were not changed"))
            && line.contains("is not valid JSON")
            && line.contains("All changes were rolled back")),
        "{:?}",
        report.warnings
    );
    // The chats of this round are written all the same.
    assert_eq!(chat_count(&a_dir), 3);
    assert_eq!(chat_count(&b_dir), 3);
    assert_eq!(fs::read_to_string(b_dir.join(TASKS)).unwrap(), "{");
    assert_eq!(task_ids(&a_dir), ["mail"]);
}

#[test]
fn chats_are_synced_when_the_task_records_cannot_be_read() {
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    let records = sync::tasks_path(&home.rt.layout.chatkeep_home);
    fs::write(&records, "{ broken").unwrap();
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let plan = sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap();
    let report = sync::execute(&home.rt, &plan, false, "manual").unwrap();
    // Chats sync; tasks are left alone, the sync says why, and the file stays as it was.
    assert_eq!(chat_count(&a_dir), 3);
    assert_eq!(chat_count(&b_dir), 3);
    assert!(task_ids(&b_dir).is_empty());
    assert_eq!(task_ids(&a_dir), ["mail"]);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.starts_with("scheduled tasks left alone:")
                && line.contains("sync-tasks.json")),
        "{:?}",
        report.warnings
    );
    assert_eq!(fs::read_to_string(&records).unwrap(), "{ broken");
    // Profile changes keep it as it is too.
    sync::remove_profile(&home.rt, "work").unwrap();
    assert_eq!(fs::read_to_string(&records).unwrap(), "{ broken");
}

/// The chat entries in an account's folder, next to its task list.
fn chat_count(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("local_"))
        .count()
}

fn log_text(home: &Home) -> String {
    let command = Cli::parse_from(["chatkeep", "claude", "sync", "log", "--last", "50"])
        .command
        .unwrap();
    match chatkeep::claude_cmd::perform(&home.rt, command).unwrap() {
        chatkeep::cli::Outcome::Text { text, .. } => text,
        _ => panic!("sync log answers with text"),
    }
}

#[test]
fn the_tables_of_the_sync_say_which_rows_are_scheduled_tasks() {
    let home = Home::new();
    let (a_dir, _) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    run(&home, false);
    let log = log_text(&home);
    assert!(log.contains("Task mail (scheduled task)"), "{log}");
    assert!(log.contains("chat, task or environment"), "{log}");
    write_tasks(&a_dir, &[], 300);
    run(&home, false);
    let waiting = pending_text(&home);
    assert!(waiting.contains("chat, task or environment"), "{waiting}");
    assert!(
        chatkeep::claude_cmd::AUTO_ON_HINT.contains("scheduled tasks"),
        "{}",
        chatkeep::claude_cmd::AUTO_ON_HINT
    );
}

/// A one-time task as the app stores it: set for `fire_at`, and run at `last_run` if it ran.
fn one_time(last_run: Option<&str>, fire_at: u64) -> Value {
    let mut task = task("remind", "unused", last_run);
    task.as_object_mut().unwrap().remove("cronExpression");
    task["fireAt"] = json!(fire_at);
    if let Some(at) = last_run {
        task["lastScheduledFor"] = json!(at);
        task["enabled"] = json!(false);
    }
    task
}

#[test]
fn a_one_time_task_keeps_the_run_times_of_its_own_time_only() {
    // First sync: no agreement on record. A holds the task set to a new time, B the copy that
    // ran at the old one.
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(
        &home,
        &[one_time(None, 1_796_000_000_000)],
        &[one_time(
            Some("2026-11-20T09:00:00.000Z"),
            1_795_165_200_000,
        )],
    );
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        let now = first_task(dir);
        assert_eq!(now["fireAt"], json!(1_796_000_000_000u64), "{now}");
        assert!(now.get("lastRunAt").is_none(), "{now}");
        assert!(now.get("lastScheduledFor").is_none(), "{now}");
    }

    // An account joins with the copy that ran at the old time: its run times stay out.
    let app = home.root.join("app");
    let c_dir = home
        .desktop_entry(C, "org-c", "own", THIRD, &app)
        .parent()
        .unwrap()
        .to_path_buf();
    write_tasks(
        &c_dir,
        &[one_time(
            Some("2026-11-20T09:00:00.000Z"),
            1_795_165_200_000,
        )],
        50,
    );
    sync::add_to_profile(&home.rt, "work", &["cccc".to_string()]).unwrap();
    run(&home, false);
    for dir in [&a_dir, &b_dir, &c_dir] {
        let now = first_task(dir);
        assert!(now.get("lastRunAt").is_none(), "{now}");
    }
}

#[test]
fn a_one_time_task_that_fired_does_not_fire_again_after_an_edit_elsewhere() {
    let home = Home::new();
    let set = one_time(None, 1_795_165_200_000);
    let both = std::slice::from_ref(&set);
    let (a_dir, b_dir) = two_task_lists(&home, both, both);
    run(&home, false);
    // It fires under A; meanwhile it gets a new name under B, written later.
    write_tasks(
        &a_dir,
        &[one_time(
            Some("2026-11-20T09:00:00.000Z"),
            1_795_165_200_000,
        )],
        300,
    );
    let mut renamed = set.clone();
    renamed["displayName"] = json!("Call the bank");
    write_tasks(&b_dir, &[renamed], 400);
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        let now = first_task(dir);
        assert_eq!(now["lastRunAt"], json!("2026-11-20T09:00:00.000Z"), "{now}");
    }
}

#[test]
fn a_task_switched_off_under_one_account_can_be_switched_on_under_another() {
    let home = Home::new();
    let on = task("mail", "0 12 * * *", None);
    let both = std::slice::from_ref(&on);
    let (a_dir, b_dir) = two_task_lists(&home, both, both);
    run(&home, false);
    let mut off = on.clone();
    off["enabled"] = json!(false);
    write_tasks(&a_dir, &[off], 300);
    run(&home, false);
    assert_eq!(first_task(&b_dir)["enabled"], json!(false));
    // Switched on again under B: a change like any other, though it brings back the copy
    // the accounts agreed on before.
    write_tasks(&b_dir, &[on], 400);
    run(&home, false);
    for dir in [&a_dir, &b_dir] {
        assert_eq!(first_task(dir)["enabled"], json!(true), "{dir:?}");
    }
}

#[test]
fn a_task_that_moved_to_the_cloud_is_not_switched_on_from_elsewhere() {
    let home = Home::new();
    let on = [task("mail", "0 12 * * *", None)];
    let (a_dir, b_dir) = two_task_lists(&home, &on, &on);
    run(&home, false);
    // The app moves the task to the cloud in A's organization and switches A's copy off.
    let mut moved = task("mail", "0 12 * * *", None);
    moved["enabled"] = json!(false);
    moved["migratedToRemoteAt"] = json!("2026-11-29T10:00:00.000Z");
    moved["migratedToRemote"] = json!({"triggerId": "trig_1", "via": "sweep"});
    write_tasks(&a_dir, &[moved], 300);
    run(&home, false);
    let b = first_task(&b_dir);
    assert_eq!(b["enabled"], json!(false), "the switch-off travels: {b}");
    // B switches it on again: A keeps it off while it is linked to the cloud.
    let mut b_on = b.clone();
    b_on["enabled"] = json!(true);
    b_on["displayName"] = json!("Mail round");
    write_tasks(&b_dir, &[b_on], 400);
    run(&home, false);
    let a = first_task(&a_dir);
    assert_eq!(a["enabled"], json!(false), "{a}");
    assert_eq!(a["displayName"], json!("Mail round"), "{a}");
    assert_eq!(first_task(&b_dir)["enabled"], json!(true));
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn a_task_listed_twice_is_read_and_written_as_the_app_uses_it() {
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(
        &home,
        &[
            task("mail", "0 12 * * *", None),
            task("mail", "0 9 * * *", None),
        ],
        &[],
    );
    run(&home, false);
    // The app keeps the last of the two.
    assert_eq!(cron(&b_dir), json!("0 9 * * *"));
    // Removing it takes out every copy, or the first would stand again.
    write_tasks(&b_dir, &[], 300);
    run(&home, false);
    sync::decide(
        &home.rt,
        "work",
        &[("task:mail".to_string(), sync::Choice::Remove)],
    )
    .unwrap();
    assert!(task_ids(&a_dir).is_empty(), "{:?}", task_ids(&a_dir));
}

#[test]
fn a_task_whose_list_changed_after_the_plan_is_left_for_the_next_sync() {
    let home = Home::new();
    let (a_dir, b_dir) = two_task_lists(
        &home,
        &[
            task("mail", "0 12 * * *", None),
            task("news", "0 7 * * *", None),
        ],
        &[task("mail", "0 12 * * *", None)],
    );
    run(&home, false);
    // A changes both; the plan is made; then, before it is carried out, the app runs "mail"
    // under B (its copy there changes) and "news" is changed under A once more.
    write_tasks(
        &a_dir,
        &[
            task("mail", "0 9 * * *", None),
            task("news", "0 8 * * *", None),
        ],
        300,
    );
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let plan = sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap();
    let b_news = read_tasks(&b_dir)["scheduledTasks"][1].clone();
    write_tasks(
        &b_dir,
        &[
            task("mail", "0 12 * * *", Some("2026-11-28T11:00:00.000Z")),
            b_news,
        ],
        400,
    );
    write_tasks(
        &a_dir,
        &[
            task("mail", "0 9 * * *", None),
            task("news", "0 6 * * *", None),
        ],
        500,
    );
    let report = sync::execute(&home.rt, &plan, false, "manual").unwrap();
    let b = read_tasks(&b_dir)["scheduledTasks"].clone();
    assert_eq!(b[0]["cronExpression"], json!("0 12 * * *"), "{b}");
    assert_eq!(b[1]["cronExpression"], json!("0 7 * * *"), "{b}");
    for name in ["Task mail", "Task news"] {
        assert!(
            report
                .warnings
                .iter()
                .any(|line| line.starts_with(&format!("scheduled task {name} was not changed"))),
            "{name}: {:?}",
            report.warnings
        );
    }
    // The next sync takes both up.
    run(&home, false);
    let b = read_tasks(&b_dir)["scheduledTasks"].clone();
    assert_eq!(b[0]["cronExpression"], json!("0 9 * * *"), "{b}");
    assert_eq!(b[1]["cronExpression"], json!("0 6 * * *"), "{b}");
}

#[test]
fn approvals_go_when_a_task_moves_to_another_host() {
    let home = Home::new();
    let mut on_host = task("mail", "0 12 * * *", None);
    on_host.as_object_mut().unwrap().remove("cwd");
    on_host["place"] =
        json!({"remoteTarget": {"kind": "ssh", "sshHost": "old-host"}, "cwd": "/srv"});
    on_host["approvedPermissions"] =
        json!([{"toolName": "Bash", "ruleContent": "rm -rf /srv/tmp/*"}]);
    let (a_dir, b_dir) = two_task_lists(&home, &[on_host.clone()], &[on_host.clone()]);
    run(&home, false);
    // Under A the task moves to another host; the app clears A's approvals then.
    let mut moved = on_host.clone();
    moved["place"] = json!({"remoteTarget": {"kind": "ssh", "sshHost": "new-host"}, "cwd": "/srv"});
    moved.as_object_mut().unwrap().remove("approvedPermissions");
    write_tasks(&a_dir, &[moved], 300);
    run(&home, false);
    let b = first_task(&b_dir);
    assert_eq!(
        b["place"]["remoteTarget"]["sshHost"],
        json!("new-host"),
        "{b}"
    );
    assert!(b.get("approvedPermissions").is_none(), "{b}");
    // A new folder on the same host keeps them.
    let mut b_own = b.clone();
    b_own["approvedPermissions"] = json!([{"toolName": "Bash", "ruleContent": "ls"}]);
    write_tasks(&b_dir, &[b_own], 400);
    let mut a_folder = first_task(&a_dir);
    a_folder["place"]["cwd"] = json!("/srv/app");
    write_tasks(&a_dir, &[a_folder], 500);
    run(&home, false);
    assert_eq!(
        first_task(&b_dir)["approvedPermissions"],
        json!([{"toolName": "Bash", "ruleContent": "ls"}])
    );
}

#[test]
fn chat_records_are_saved_when_the_task_records_cannot_be() {
    let home = Home::new();
    let (a_dir, _) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    run(&home, false);
    let records = sync::tasks_path(&home.rt.layout.chatkeep_home);
    fs::remove_file(&records).unwrap();
    fs::create_dir(&records).unwrap();
    // A new chat under B reaches A: what A lists now has to be on record.
    let fresh = "44444444-4444-4444-8444-444444444444";
    let app = home.root.join("app");
    home.session(&app, fresh);
    home.desktop_entry(B, "org-b", "four", fresh, &app);
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let plan = sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap();
    let outcome = sync::execute(&home.rt, &plan, false, "manual");
    assert!(outcome.is_err(), "the task records could not be written");
    assert_eq!(chat_count(&a_dir), 4);
    let saved = fs::read_to_string(sync::config_path(&home.rt.layout.chatkeep_home)).unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    let a_known = &saved["profiles"]["work"]["known"][format!("{A}/org-a")];
    assert!(
        a_known.as_array().unwrap().contains(&json!(fresh)),
        "the chat A lists now is not on record: {a_known}"
    );
}

#[test]
fn the_watcher_puts_its_task_warnings_in_the_sync_log() {
    let home = Home::new();
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    fs::remove_file(b_dir.join(TASKS)).unwrap();
    let mut last = String::new();
    sync::watch_round(&home.rt, None, &mut last)
        .unwrap()
        .unwrap();
    let log = sync::read_log(&home.rt.layout.chatkeep_home).unwrap();
    let note =
        format!("scheduled tasks of {B} left alone: the account has no scheduled task list yet");
    assert!(
        log.iter()
            .any(|entry| entry.action == "note" && entry.title == note && entry.source == "watch"),
        "{log:?}"
    );
}

#[test]
fn a_task_the_app_imported_from_another_account_is_left_where_it_is() {
    let home = Home::new();
    let mut twin = task("mail-imported", "0 12 * * *", None);
    twin["importedFrom"] = json!(format!("code:{A}/org-a:mail"));
    let (a_dir, b_dir) =
        two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[twin.clone()]);
    run(&home, false);
    // B runs the task as its import already: neither copy goes to the other account.
    assert_eq!(task_ids(&a_dir), ["mail"]);
    assert_eq!(task_ids(&b_dir), ["mail-imported"]);
    assert!(run(&home, false).applied.is_empty());

    // When B lists both, the sync says the task runs twice there.
    write_tasks(
        &b_dir,
        &[task("mail", "0 12 * * *", None), twin.clone()],
        300,
    );
    let report = run(&home, false);
    assert!(
        report.warnings.iter().any(|line| line.contains("Task mail")
            && line.contains("mail-imported")
            && line.contains("twice")),
        "{:?}",
        report.warnings
    );
    assert_eq!(task_ids(&a_dir), ["mail"]);
    // B deletes the one it does not need: B still runs the task as its import, so that is no
    // deletion of the task to ask about, and A keeps it.
    write_tasks(&b_dir, &[twin], 400);
    run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    assert_eq!(task_ids(&a_dir), ["mail"]);
    assert_eq!(task_ids(&b_dir), ["mail-imported"]);
}

#[test]
fn what_the_sync_leaves_alone_is_listed_as_left_alone() {
    let home = Home::new();
    let (a_one, _, b_two, _) = two_accounts(&home);
    let (a_dir, b_dir) = (
        a_one.parent().unwrap().to_path_buf(),
        b_two.parent().unwrap().to_path_buf(),
    );
    // A lists a chat whose transcript is not on this machine, and a task B's list, which
    // cannot be read right now, may or may not hold.
    let lost = "44444444-4444-4444-8444-444444444444";
    home.desktop_entry(A, "org-a", "lost", lost, &home.folder("gone"));
    write_tasks(&a_dir, &[task("mail", "0 12 * * *", None)], 200);
    fs::write(b_dir.join(TASKS), "{ half written").unwrap();
    run(&home, false);

    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let items = sync::plan(&home.rt, "work", &config.profiles["work"])
        .unwrap()
        .items();
    let of = |key: &str| items.iter().find(|item| item.key == key).unwrap();
    let holdings = |key: &str| {
        of(key)
            .accounts
            .iter()
            .map(|account| account.holding)
            .collect::<Vec<_>>()
    };
    assert_eq!(of(lost).status, sync::ItemStatus::LeftAlone);
    assert_eq!(
        holdings(lost),
        [sync::Holding::Listed, sync::Holding::Missing]
    );
    assert_eq!(of("task:mail").status, sync::ItemStatus::LeftAlone);
    assert_eq!(
        holdings("task:mail"),
        [sync::Holding::Listed, sync::Holding::Unknown]
    );
    // The chats with a transcript are in step after the sync.
    for chat in [SESSION, OTHER, THIRD] {
        assert_eq!(of(chat).status, sync::ItemStatus::InSync, "{chat}");
    }
    // `items` is an action of `claude sync`, so no profile can be named so.
    let message = sync::set_profile(&home.rt, "items", &["aaaa".to_string(), "bbbb".to_string()])
        .unwrap_err()
        .to_string();
    assert!(message.contains("is an action"), "{message}");
}

/// The task `key` as `claude sync items` lists it for profile `work`, with the state of A
/// and of B.
fn task_item(home: &Home, key: &str) -> (sync::ItemStatus, Vec<sync::Holding>) {
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let item = sync::plan(&home.rt, "work", &config.profiles["work"])
        .unwrap()
        .items()
        .into_iter()
        .find(|item| item.key == key)
        .unwrap();
    let holdings = item
        .accounts
        .iter()
        .map(|account| account.holding)
        .collect();
    (item.status, holdings)
}

#[test]
fn a_task_the_app_would_not_take_with_differing_copies_is_listed_as_left_alone() {
    let home = Home::new();
    // An id the app does not take: the sync never copies it, so A and B keep their own.
    let (_, _) = two_task_lists(
        &home,
        &[task("Mail", "0 12 * * *", None)],
        &[task("Mail", "0 9 * * *", None)],
    );
    let report = run(&home, false);
    assert!(
        report
            .warnings
            .iter()
            .any(|line| line.contains("would not take its id")),
        "{:?}",
        report.warnings
    );
    assert_eq!(
        task_item(&home, "task:Mail"),
        (
            sync::ItemStatus::LeftAlone,
            vec![sync::Holding::Listed, sync::Holding::Differs]
        )
    );
}

#[test]
fn a_differing_task_in_a_list_the_app_cannot_read_is_listed_as_left_alone() {
    let home = Home::new();
    let mut broken = task("other", "0 1 * * *", None);
    broken["cronExpression"] = json!(5);
    let (_, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
    run(&home, false);
    write_tasks(&b_dir, &[task("mail", "0 9 * * *", None), broken], 300);
    run(&home, false);
    // The app reads B's list as empty, so what B holds is not known.
    assert_eq!(
        task_item(&home, "task:mail"),
        (
            sync::ItemStatus::LeftAlone,
            vec![sync::Holding::Listed, sync::Holding::Unknown]
        )
    );
}

#[test]
fn every_task_in_a_list_the_app_cannot_read_is_unknown_and_the_sync_leaves_it() {
    let home = Home::new();
    let mut broken = task("other", "0 1 * * *", None);
    broken["cronExpression"] = json!(5);
    let (a_dir, b_dir) = two_task_lists(
        &home,
        &[
            task("mail", "0 12 * * *", None),
            task("only-a", "0 3 * * *", None),
        ],
        &[],
    );
    run(&home, false);
    let mail = read_tasks(&b_dir)["scheduledTasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == "mail")
        .cloned()
        .unwrap();
    write_tasks(&b_dir, &[mail, broken], 300);
    let a_before = fs::read(a_dir.join(TASKS)).unwrap();
    let b_before = fs::read(b_dir.join(TASKS)).unwrap();
    // A copy B holds alike, and a task B does not hold: B's list says nothing the app sees.
    for key in ["task:mail", "task:only-a"] {
        assert_eq!(
            task_item(&home, key),
            (
                sync::ItemStatus::LeftAlone,
                vec![sync::Holding::Listed, sync::Holding::Unknown]
            ),
            "{key}"
        );
    }
    // Only the read changed: the sync still leaves both lists as they are.
    run(&home, false);
    assert_eq!(fs::read(a_dir.join(TASKS)).unwrap(), a_before);
    assert_eq!(fs::read(b_dir.join(TASKS)).unwrap(), b_before);
}

#[test]
fn a_task_copy_that_only_ran_at_another_time_is_in_sync_only_where_the_app_reads_the_list() {
    // B's list cannot be read, and B's copy only has an older last run.
    let home = Home::new();
    let mut broken = task("other", "0 1 * * *", None);
    broken["cronExpression"] = json!(5);
    let (_, b_dir) = two_task_lists(
        &home,
        &[task("mail", "0 12 * * *", Some("2026-11-27T11:09:30.230Z"))],
        &[],
    );
    run(&home, false);
    let mut older = first_task(&b_dir);
    older["lastRunAt"] = json!("2026-11-20T11:09:30.230Z");
    write_tasks(&b_dir, &[older, broken], 300);
    // The app reads B's list as empty, so B's copy is not known, whatever its run times.
    assert_eq!(
        task_item(&home, "task:mail"),
        (
            sync::ItemStatus::LeftAlone,
            vec![sync::Holding::Listed, sync::Holding::Unknown]
        )
    );

    // The app would not take the id, and the copy shown (A's, in the newer list) only has
    // an older last run than B's.
    let home = Home::new();
    two_task_lists(
        &home,
        &[task("Mail", "0 12 * * *", Some("2026-11-20T11:09:30.230Z"))],
        &[task("Mail", "0 12 * * *", Some("2026-11-27T11:09:30.230Z"))],
    );
    assert_eq!(
        task_item(&home, "task:Mail"),
        (
            sync::ItemStatus::InSync,
            vec![sync::Holding::Listed, sync::Holding::Listed]
        )
    );
}

#[test]
fn differing_tasks_are_listed_as_left_alone_while_the_task_records_cannot_be_read() {
    let home = Home::new();
    two_task_lists(
        &home,
        &[
            task("mail", "0 12 * * *", None),
            task("same", "0 1 * * *", None),
        ],
        &[
            task("mail", "0 9 * * *", None),
            task("same", "0 1 * * *", None),
        ],
    );
    fs::write(sync::tasks_path(&home.rt.layout.chatkeep_home), "{ half").unwrap();
    assert_eq!(
        task_item(&home, "task:mail"),
        (
            sync::ItemStatus::LeftAlone,
            vec![sync::Holding::Listed, sync::Holding::Differs]
        )
    );
    // Copies that agree are in step all the same.
    assert_eq!(task_item(&home, "task:same").0, sync::ItemStatus::InSync);
}

/// Saved environments of the desktop app. They live in the app's page storage, which
/// chatkeep only writes on Unix.
#[cfg(unix)]
mod environments {
    use super::common::page_store as page;
    use super::*;
    use chatkeep::engine::Report;
    use std::os::unix::fs::PermissionsExt;

    const A_ORG: &str = "aaaaaaaa-1111-4111-8111-111111111111/org-a";
    const B_ORG: &str = "bbbbbbbb-2222-4222-8222-222222222222/org-b";

    /// Accounts A and B in profile `work`, in step on chats, with these environments.
    fn setup(home: &Home, a: Vec<Value>, b: Vec<Value>) {
        two_accounts(home);
        page::create(home, &[(A, a), (B, b)]);
    }

    fn api(id: &str, cwd: &str, last_used: u64) -> Value {
        page::local(id, "Api", cwd, last_used)
    }

    /// Both accounts hold the same environment, and a sync has seen that.
    fn in_step(home: &Home) {
        setup(
            home,
            vec![api("a1", "/work/api", 2000)],
            vec![api("b1", "/work/api", 3000)],
        );
        run(home, false);
    }

    /// The accounts hold an environment of one name that starts in different folders, and
    /// never agreed on it.
    fn differing(home: &Home) {
        setup(
            home,
            vec![api("a1", "/work/a", 3000)],
            vec![api("b1", "/work/b", 2000)],
        );
    }

    fn planned(home: &Home) -> sync::Plan {
        let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
        sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap()
    }

    /// [`planned`], with what each choice about a conflict does worked out, as `claude sync
    /// pending` shows it.
    fn examined(home: &Home) -> sync::Plan {
        let mut plan = planned(home);
        plan.examine(None);
        plan
    }

    fn about(lines: &[String]) -> Vec<&str> {
        lines
            .iter()
            .map(String::as_str)
            .filter(|line| line.contains("environment"))
            .collect()
    }

    fn records(home: &Home) -> Value {
        let path = sync::environments_path(&home.rt.layout.chatkeep_home);
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    fn decide(
        home: &Home,
        choices: &[(&str, sync::Choice)],
        resolutions: &[(&str, sync::Resolution)],
    ) -> Report {
        let choices: Vec<(String, sync::Choice)> = choices
            .iter()
            .map(|(key, choice)| (key.to_string(), *choice))
            .collect();
        let resolutions: Vec<(String, sync::Resolution)> = resolutions
            .iter()
            .map(|(key, resolution)| (key.to_string(), resolution.clone()))
            .collect();
        sync::decide_with(&home.rt, "work", &choices, &resolutions).unwrap()
    }

    fn cwd(home: &Home, account: &str, name: &str) -> Value {
        page::preset(home, account, name).unwrap()["target"]["cwd"].clone()
    }

    fn environment_log(home: &Home) -> Vec<sync::LogEntry> {
        sync::read_log(&home.rt.layout.chatkeep_home)
            .unwrap()
            .into_iter()
            .filter(|entry| entry.kind == "environment")
            .collect()
    }

    #[test]
    fn environments_in_step_are_left_as_they_are_and_put_on_record() {
        let home = Home::new();
        in_step(&home);
        let before = (page::state(&home, A), page::state(&home, B));
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
        assert_eq!((page::state(&home, A), page::state(&home, B)), before);
        assert!(!page::mirror(&home).exists());
        // What the accounts agree on is on record in its own file, by account.
        let records = records(&home);
        let work = &records["work"];
        assert_eq!(work["known"][A]["env:api"], json!("a1"));
        assert_eq!(work["known"][B]["env:api"], json!("b1"));
        assert_eq!(work["agreed"]["env:api"], json!([A, B]));
        assert_eq!(work["base"]["env:api"]["name"], json!("Api"));
        assert!(work["base"]["env:api"].get("id").is_none());
        let profiles = fs::read_to_string(sync::config_path(&home.rt.layout.chatkeep_home));
        assert!(!profiles.unwrap().contains("env:"));
    }

    #[test]
    fn an_environment_goes_to_the_account_that_misses_it_with_its_model() {
        let home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        page::set_model(&home, A, "/work/api", "opus");
        let started = chrono::Utc::now().timestamp_millis();
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);

        // A new id and new times, the same place, and the model set for that place too.
        let added = page::preset(&home, B, "Api").unwrap();
        let id = added["id"].as_str().unwrap();
        assert_ne!(id, "a1");
        assert!(uuid::Uuid::parse_str(id).is_ok(), "{id}");
        assert_eq!(added["createdAt"], added["lastUsedAt"]);
        assert!(added["createdAt"].as_i64().unwrap() >= started);
        assert_eq!(
            added["target"],
            json!({"kind": "local", "cwd": "/work/api"})
        );
        assert_eq!(added["settings"]["modelId"], json!("opus"));
        assert_eq!(
            page::state(&home, B)["placeDefaults"]["local::/work/api"]["modelId"],
            json!("opus")
        );
        assert_eq!(page::preset(&home, A, "Api").unwrap()["id"], json!("a1"));
        // The file the app mirrors them into follows, and the store was backed up first.
        let mirror: Value =
            serde_json::from_str(&fs::read_to_string(page::mirror(&home)).unwrap()).unwrap();
        assert_eq!(mirror["byAccount"][B]["presets"][0]["name"], json!("Api"));
        let backups = home.rt.layout.backup_root().join("environments");
        assert_eq!(fs::read_dir(backups).unwrap().count(), 1);

        let log = environment_log(&home);
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!(
            (
                log[0].action.as_str(),
                log[0].chat.as_str(),
                log[0].account.as_str()
            ),
            ("add", "env:api", B_ORG)
        );
        assert_eq!(log[0].title, "Api");

        // In step now: nothing more to do, and no second backup.
        let again = run(&home, false);
        assert!(about(&again.applied).is_empty(), "{:?}", again.applied);
        assert_eq!(page::preset(&home, B, "Api").unwrap()["id"], json!(id));
    }

    #[test]
    fn the_copy_that_changed_since_the_last_sync_goes_to_the_other_account() {
        let home = Home::new();
        in_step(&home);
        page::move_to(&home, A, "Api", "/work/api-two");
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("update 1 environment (work) -> {B}")]
        );
        // B's preset keeps its own id and times.
        let updated = page::preset(&home, B, "Api").unwrap();
        assert_eq!(updated["target"]["cwd"], json!("/work/api-two"));
        assert_eq!(
            (
                &updated["id"],
                &updated["createdAt"],
                &updated["lastUsedAt"]
            ),
            (&json!("b1"), &json!(1000), &json!(3000))
        );
        let log = environment_log(&home);
        assert_eq!(log.last().unwrap().action, "update");
        assert_eq!(log.last().unwrap().changed, ["target"]);

        // A model belongs to the folder: picked in B, it reaches the folder in A.
        page::set_model(&home, B, "/work/api-two", "sonnet");
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("update 1 environment (work) -> {A}")]
        );
        assert_eq!(
            page::state(&home, A)["placeDefaults"]["local::/work/api-two"]["modelId"],
            json!("sonnet")
        );
        assert_eq!(
            page::preset(&home, A, "Api").unwrap()["settings"]["modelId"],
            json!("sonnet")
        );
        assert!(about(&run(&home, false).applied).is_empty());
    }

    #[test]
    fn copies_that_never_agreed_wait_for_a_choice_and_no_sync_makes_it() {
        let home = Home::new();
        differing(&home);
        let report = run(&home, true);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line
                == "1 environment differs between the accounts; choose a version with chatkeep claude sync decide work, or in the Chatkeep app"),
            "{:?}",
            report.warnings
        );
        let plan = planned(&home);
        assert!(plan.pending().is_empty());
        let [conflict] = plan.conflicts.as_slice() else {
            panic!("one conflict, got {:?}", plan.conflicts);
        };
        assert_eq!(conflict.key, "env:api");
        assert_eq!(conflict.title, "Api");
        assert!(!conflict.agreed_before);
        assert!(!conflict.waits);
        assert_eq!(conflict.differs, ["cwd"]);
        // The version used last comes first.
        let accounts: Vec<&Vec<String>> = conflict
            .versions
            .iter()
            .map(|version| &version.accounts)
            .collect();
        assert_eq!(
            accounts,
            [&vec![A_ORG.to_string()], &vec![B_ORG.to_string()]]
        );
        assert_eq!(conflict.versions[0].summary.cwd.as_deref(), Some("/work/a"));
        assert_eq!(conflict.versions[0].summary.last_used, Some(3000));

        // Not the watcher either.
        let mut last = String::new();
        sync::watch_round(&home.rt, None, &mut last).unwrap();
        assert_eq!(cwd(&home, A, "Api"), json!("/work/a"));
        assert_eq!(cwd(&home, B, "Api"), json!("/work/b"));
        assert_eq!(planned(&home).conflicts.len(), 1);
    }

    #[test]
    fn copies_both_changed_since_they_agreed_wait_for_a_choice() {
        let home = Home::new();
        in_step(&home);
        page::move_to(&home, A, "Api", "/work/a");
        page::move_to(&home, B, "Api", "/work/b");
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        let plan = planned(&home);
        assert_eq!(plan.conflicts.len(), 1);
        assert!(plan.conflicts[0].agreed_before);
        assert_eq!(cwd(&home, A, "Api"), json!("/work/a"));
        assert_eq!(cwd(&home, B, "Api"), json!("/work/b"));

        // When both made the same change, there is nothing to choose.
        page::move_to(&home, B, "Api", "/work/a");
        assert!(planned(&home).conflicts.is_empty());
        assert!(about(&run(&home, false).applied).is_empty());
    }

    #[test]
    fn the_version_of_the_chosen_account_goes_to_the_others_and_later_syncs_follow() {
        let home = Home::new();
        differing(&home);
        run(&home, false);
        let report = decide(
            &home,
            &[],
            &[("env:a", sync::Resolution::Use("bbbb".to_string()))],
        );
        assert_eq!(
            about(&report.applied),
            [format!("update 1 environment (work) -> {A}")]
        );
        assert_eq!(cwd(&home, A, "Api"), json!("/work/b"));
        assert_eq!(page::preset(&home, A, "Api").unwrap()["id"], json!("a1"));
        assert!(planned(&home).conflicts.is_empty());
        let log = environment_log(&home);
        assert_eq!(
            (
                log[0].action.as_str(),
                log[0].account.as_str(),
                log[0].source.as_str()
            ),
            ("update", A_ORG, "manual")
        );

        // The accounts agree now, so a change in one of them is followed again.
        page::move_to(&home, A, "Api", "/work/c");
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("update 1 environment (work) -> {B}")]
        );
        assert_eq!(cwd(&home, B, "Api"), json!("/work/c"));

        // An account is named as the versions name it, and has to hold a version.
        page::move_to(&home, A, "Api", "/work/d");
        page::move_to(&home, B, "Api", "/work/e");
        let none = sync::decide_with(
            &home.rt,
            "work",
            &[],
            &[(
                "env:api".to_string(),
                sync::Resolution::Use("cccc".to_string()),
            )],
        )
        .unwrap_err();
        assert!(
            format!("{none:#}").contains("no account cccc holds a version"),
            "{none:#}"
        );
        decide(
            &home,
            &[],
            &[("env:api", sync::Resolution::Use(A_ORG.to_string()))],
        );
        assert_eq!(cwd(&home, B, "Api"), json!("/work/d"));
    }

    #[test]
    fn versions_kept_apart_stay_quiet_until_one_of_them_changes() {
        let home = Home::new();
        differing(&home);
        run(&home, false);
        let report = decide(&home, &[], &[("env:api", sync::Resolution::KeepApart)]);
        assert_eq!(
            report.applied,
            ["keep 1 environment apart (work): every account keeps its own version"]
        );
        let keeps: Vec<(String, String)> = environment_log(&home)
            .into_iter()
            .map(|entry| (entry.action, entry.account))
            .collect();
        assert_eq!(
            keeps,
            [
                ("keep".to_string(), A_ORG.to_string()),
                ("keep".to_string(), B_ORG.to_string())
            ]
        );

        // Nothing is asked and nothing changes, sync after sync.
        for _ in 0..2 {
            let report = run(&home, false);
            assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
            assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
            assert!(planned(&home).conflicts.is_empty());
        }
        assert_eq!(cwd(&home, A, "Api"), json!("/work/a"));
        assert_eq!(cwd(&home, B, "Api"), json!("/work/b"));

        // One of the versions changes: it is asked again.
        page::move_to(&home, B, "Api", "/work/b-two");
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert_eq!(planned(&home).conflicts.len(), 1);
        assert_eq!(cwd(&home, A, "Api"), json!("/work/a"));
    }

    /// In step, and then A deletes the environment.
    fn deleted_in_a(home: &Home) {
        in_step(home);
        page::delete(home, A, "Api");
    }

    #[test]
    fn an_environment_deleted_in_one_account_waits_for_a_decision() {
        let home = Home::new();
        deleted_in_a(&home);
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line.starts_with(
                "1 environment was deleted in one account and still listed in another; decide with chatkeep claude sync decide work"
            )),
            "{:?}",
            report.warnings
        );
        let pending = planned(&home).pending();
        let [waits] = pending.as_slice() else {
            panic!("one waits, got {pending:?}");
        };
        assert_eq!(waits.kind, sync::Kind::Environment);
        assert_eq!(
            (waits.chat.as_str(), waits.title.as_str()),
            ("env:api", "Api")
        );
        assert_eq!(waits.deleted_in, [A_ORG]);
        assert_eq!(waits.listed_in, [B_ORG]);
        assert!(!waits.remove_waits);
        let still = waits.environment.as_ref().unwrap();
        assert_eq!(still.cwd.as_deref(), Some("/work/api"));
        assert_eq!(still.last_used, Some(3000));
        // Never added back, never removed without a yes.
        run(&home, false);
        assert!(page::names(&home, A).is_empty());
        assert_eq!(page::names(&home, B), ["Api"]);
    }

    #[test]
    fn a_deleted_environment_is_removed_from_the_others_after_a_yes() {
        let home = Home::new();
        deleted_in_a(&home);
        run(&home, false);
        let report = decide(&home, &[("env:api", sync::Choice::Remove)], &[]);
        assert_eq!(
            report.applied,
            [format!("remove 1 environment (work) -> {B}")]
        );
        assert!(page::names(&home, B).is_empty());
        assert!(planned(&home).pending().is_empty());
        assert!(about(&run(&home, false).applied).is_empty());
        assert_eq!(environment_log(&home).last().unwrap().action, "remove");
    }

    #[test]
    fn a_deleted_environment_that_is_kept_stays_where_it_is_and_is_not_asked_again() {
        let home = Home::new();
        deleted_in_a(&home);
        run(&home, false);
        let report = decide(&home, &[("env:api", sync::Choice::Keep)], &[]);
        assert_eq!(
            report.applied,
            [format!("keep 1 environment (work) in {B}")]
        );
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
        assert!(planned(&home).pending().is_empty());
        assert!(page::names(&home, A).is_empty());
        assert_eq!(page::names(&home, B), ["Api"]);
    }

    #[test]
    fn a_deleted_environment_is_put_back_where_it_was_deleted() {
        let home = Home::new();
        deleted_in_a(&home);
        run(&home, false);
        let report = decide(&home, &[("env:api", sync::Choice::Restore)], &[]);
        assert_eq!(report.applied, [format!("add 1 environment (work) -> {A}")]);
        assert_eq!(cwd(&home, A, "Api"), json!("/work/api"));
        assert!(planned(&home).pending().is_empty());
        assert!(about(&run(&home, false).applied).is_empty());
    }

    #[test]
    fn a_rename_in_one_account_renames_the_unchanged_copy_in_the_other() {
        let home = Home::new();
        in_step(&home);
        page::rename(&home, A, "Api", "Backend");
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("update 1 environment (work) -> {B}")]
        );
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
        assert_eq!(page::names(&home, B), ["Backend"]);
        assert_eq!(
            page::preset(&home, B, "Backend").unwrap()["id"],
            json!("b1")
        );
        let log = environment_log(&home);
        let renamed = log.last().unwrap();
        assert_eq!(
            (
                renamed.action.as_str(),
                renamed.chat.as_str(),
                renamed.title.as_str()
            ),
            ("update", "env:backend", "Backend")
        );
        assert_eq!(renamed.changed, ["name"]);
        assert!(planned(&home).pending().is_empty());
        assert!(about(&run(&home, false).applied).is_empty());
    }

    #[test]
    fn a_rename_of_a_copy_the_other_account_changed_is_a_new_and_a_deleted_one() {
        let home = Home::new();
        in_step(&home);
        page::move_to(&home, B, "Api", "/work/elsewhere");
        page::rename(&home, A, "Api", "Backend");
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert_eq!(page::names(&home, B), ["Api", "Backend"]);
        assert_eq!(page::names(&home, A), ["Backend"]);
        let pending = planned(&home).pending();
        assert_eq!(pending.len(), 1, "{pending:?}");
        assert_eq!(pending[0].chat, "env:api");
        assert_eq!(pending[0].deleted_in, [A_ORG]);
    }

    #[test]
    fn a_name_in_another_case_is_the_same_environment_and_its_spelling_has_to_agree() {
        let home = Home::new();
        setup(
            &home,
            vec![page::local("a1", "Api", "/work/api", 3000)],
            vec![page::local("b1", " api", "/work/api", 2000)],
        );
        run(&home, false);
        let plan = planned(&home);
        let [conflict] = plan.conflicts.as_slice() else {
            panic!("one conflict, got {:?}", plan.conflicts);
        };
        assert_eq!(conflict.key, "env:api");
        assert_eq!(conflict.differs, ["name"]);
        decide(
            &home,
            &[],
            &[("env:api", sync::Resolution::Use(A.to_string()))],
        );
        assert_eq!(page::names(&home, B), ["Api"]);
        assert_eq!(page::preset(&home, B, "Api").unwrap()["id"], json!("b1"));
        assert!(planned(&home).conflicts.is_empty());
    }

    #[test]
    fn every_environment_write_waits_while_the_app_runs() {
        let mut home = Home::new();
        setup(
            &home,
            vec![
                api("a1", "/work/a", 3000),
                page::local("a2", "Site", "/work/site", 1000),
            ],
            vec![api("b1", "/work/b", 2000)],
        );
        home.running(vec![process(7, DESKTOP_APP)]);
        // Whichever account the app is open with: here it is B, and A's list waits too.
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line
                == "1 environment change waits until the Claude app is quit; sync again then"),
            "{:?}",
            report.warnings
        );
        assert_eq!(page::names(&home, B), ["Api"]);
        let plan = planned(&home);
        assert!(plan.conflicts[0].waits);
        assert!(plan.steps.iter().all(|step| step.waits));

        // Choosing a version has to wait as well.
        let report = decide(
            &home,
            &[],
            &[("env:api", sync::Resolution::Use(A.to_string()))],
        );
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line
                == "1 chosen environment version waits until the Claude app is quit; quit the app and decide again"),
            "{:?}",
            report.warnings
        );
        assert_eq!(cwd(&home, B, "Api"), json!("/work/b"));
        assert_eq!(planned(&home).conflicts.len(), 1);

        // Keeping the versions apart only touches chatkeep's own records: it works at once.
        let report = decide(&home, &[], &[("env:api", sync::Resolution::KeepApart)]);
        assert_eq!(report.applied.len(), 1, "{:?}", report.applied);
        assert!(planned(&home).conflicts.is_empty());

        // Once the app is quit, what waited is written.
        home.running(Vec::new());
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert_eq!(page::names(&home, B), ["Api", "Site"]);
    }

    #[test]
    fn decisions_about_a_deleted_environment_wait_for_the_app_except_keeping_it() {
        let mut home = Home::new();
        deleted_in_a(&home);
        run(&home, false);
        home.running(vec![process(7, DESKTOP_APP)]);
        assert!(planned(&home).pending()[0].remove_waits);

        let report = decide(&home, &[("env:api", sync::Choice::Remove)], &[]);
        assert!(report.applied.is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line
                == "1 environment removal waits until the Claude app is quit; quit the app and decide again"),
            "{:?}",
            report.warnings
        );
        let report = decide(&home, &[("env:api", sync::Choice::Restore)], &[]);
        assert!(report.applied.is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line
                == "1 environment cannot be put back while the Claude app is open; quit the app and decide again"),
            "{:?}",
            report.warnings
        );
        assert_eq!(page::names(&home, B), ["Api"]);
        assert!(page::names(&home, A).is_empty());
        assert_eq!(planned(&home).pending().len(), 1);

        let report = decide(&home, &[("env:api", sync::Choice::Keep)], &[]);
        assert_eq!(
            report.applied,
            [format!("keep 1 environment (work) in {B}")]
        );
        assert!(planned(&home).pending().is_empty());
    }

    #[test]
    fn an_account_the_app_never_showed_environments_is_left_alone() {
        let home = Home::new();
        let app = home.folder("app");
        two_accounts(&home);
        home.desktop_entry(C, "org-c", "one", SESSION, &app);
        sync::set_profile(
            &home.rt,
            "work",
            &["aaaa".to_string(), "bbbb".to_string(), "cccc".to_string()],
        )
        .unwrap();
        // The store has a key for A and B only.
        page::create(
            &home,
            &[(A, vec![api("a1", "/work/api", 2000)]), (B, Vec::new())],
        );
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert_eq!(
            about(&report.warnings),
            [format!(
                "environments of {C}/org-c left alone: the account has no environments in the Claude app yet; open the app with that account once"
            )]
        );
        assert_eq!(page::names(&home, B), ["Api"]);
        // Once the app made its key, it gets them like any other account.
        page::put_state(&home, C, json!({"presets": []}));
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {C}")]
        );
    }

    #[test]
    fn an_account_whose_environments_cannot_be_understood_never_counts_as_deleting_them() {
        let home = Home::new();
        in_step(&home);
        page::put_text(&home, B, r#"{"state": {"presets": []}, "version": 5}"#);
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert_eq!(
            about(&report.warnings),
            [format!(
                "environments of {B_ORG} left alone: the account has environments in a form chatkeep does not know (its value is not version 4 of the format)"
            )]
        );
        let plan = planned(&home);
        assert!(plan.pending().is_empty());
        assert!(plan.steps.is_empty());
        // A change in A is handed to no one while B cannot be read, and B's record stays.
        page::move_to(&home, A, "Api", "/work/other");
        run(&home, false);
        assert_eq!(records(&home)["work"]["known"][B]["env:api"], json!("b1"));
        assert_eq!(cwd(&home, A, "Api"), json!("/work/other"));
    }

    #[test]
    fn a_store_in_a_form_chatkeep_does_not_know_is_left_alone_with_a_note() {
        let home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        page::make_unknown(&home);
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        let notes = about(&report.warnings);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with(
                "environments left alone: the Claude app keeps them in a form this chatkeep does not know"
            ),
            "{notes:?}"
        );
        assert!(page::names(&home, B).is_empty());
        assert!(planned(&home).conflicts.is_empty());
    }

    #[test]
    fn a_profile_without_environments_says_nothing_about_them() {
        let home = Home::new();
        // No store at all.
        two_accounts(&home);
        let report = run(&home, false);
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
        assert!(!sync::environments_path(&home.rt.layout.chatkeep_home).exists());
        // A store in which only A has a key, and no environment anywhere.
        page::create(&home, &[(A, Vec::new())]);
        let report = run(&home, false);
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn chats_and_tasks_stay_written_when_the_environments_cannot_be() {
        let home = Home::new();
        let (a_dir, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
        page::create(
            &home,
            &[(A, vec![api("a1", "/work/api", 2000)]), (B, Vec::new())],
        );
        // The file beside the store cannot be replaced, so the write fails after the store
        // changed and puts its backup back.
        let desktop = home.rt.layout.desktop_dir.clone().unwrap();
        let before = fs::metadata(&desktop).unwrap().permissions();
        fs::set_permissions(&desktop, fs::Permissions::from_mode(0o555)).unwrap();
        let report = run(&home, false);
        fs::set_permissions(&desktop, before).unwrap();

        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        let failed = about(&report.warnings);
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(
            failed[0].starts_with(
                "environments were not changed: writing the saved environments failed"
            ),
            "{failed:?}"
        );
        assert!(
            failed[0].contains("the saved environments were put back from the backup in"),
            "{failed:?}"
        );
        assert!(page::names(&home, B).is_empty());
        assert!(environment_log(&home).is_empty());
        // The chats and the task of this round are written all the same.
        assert_eq!(chat_count(&a_dir), 3);
        assert_eq!(chat_count(&b_dir), 3);
        assert_eq!(task_ids(&b_dir), ["mail"]);
        // The next sync, with the folder writable again, makes the change.
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
    }

    #[test]
    fn a_dry_run_leaves_the_environments_alone() {
        let mut home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        home.rt.dry_run = true;
        let before = home.snapshot();
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert!(home.snapshot() == before, "the dry run changed files");
        assert!(!sync::environments_path(&home.rt.layout.chatkeep_home).exists());
        assert!(!home.rt.layout.backup_root().join("environments").exists());
        assert!(environment_log(&home).is_empty());
    }

    fn notes(home: &Home) -> Vec<sync::LogEntry> {
        environment_log(home)
            .into_iter()
            .filter(|entry| entry.action == "note")
            .collect()
    }

    #[test]
    fn the_watcher_notes_a_conflict_once_for_as_long_as_it_stays_the_same() {
        let home = Home::new();
        let (a_one, ..) = two_accounts(&home);
        page::create(
            &home,
            &[
                (A, vec![api("a1", "/work/a", 3000)]),
                (B, vec![api("b1", "/work/b", 2000)]),
            ],
        );
        let mut last = String::new();
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        let noted = notes(&home);
        assert_eq!(noted.len(), 1, "{noted:?}");
        assert_eq!(
            noted[0].title,
            "environment Api differs between the accounts; choose a version with chatkeep claude sync decide work, or in the Chatkeep app"
        );
        assert_eq!(
            (
                noted[0].chat.as_str(),
                noted[0].profile.as_str(),
                noted[0].source.as_str()
            ),
            ("env:api", "work", "watch")
        );
        assert_eq!(noted[0].times, 1);
        // Nothing changed: no round. A chat changed: a round, and no second note.
        assert!(
            sync::watch_round(&home.rt, None, &mut last)
                .unwrap()
                .is_none()
        );
        retitle(&a_one, "Another title", 900);
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        assert_eq!(notes(&home).len(), 1);
        // The conflict itself changes: the store's files changed, so a round runs, and says so.
        page::move_to(&home, B, "Api", "/work/b-two");
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        assert_eq!(notes(&home).len(), 2);
        assert_eq!(cwd(&home, A, "Api"), json!("/work/a"));
        assert_eq!(cwd(&home, B, "Api"), json!("/work/b-two"));
    }

    #[test]
    fn the_watcher_adds_and_updates_environments_but_never_removes_one() {
        let home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        let mut last = String::new();
        let report = sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        assert_eq!(about(&report.applied).len(), 1, "{:?}", report.applied);
        assert_eq!(page::names(&home, B), ["Api"]);
        assert_eq!(environment_log(&home)[0].source, "watch");

        page::delete(&home, A, "Api");
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        assert_eq!(page::names(&home, B), ["Api"]);
        let noted = notes(&home);
        assert_eq!(noted.len(), 1, "{noted:?}");
        assert!(
            noted[0]
                .title
                .starts_with("environment Api was deleted in one account")
        );
    }

    /// Api in A and Other in B start in one folder with another model: picking either
    /// changes the other along.
    fn api_and_other_share_a_folder(home: &Home) {
        setup(
            home,
            vec![api("a1", "/work", 3000)],
            vec![page::local("b1", "Other", "/work", 2000)],
        );
        page::set_model(home, A, "/work", "opus");
        page::set_model(home, B, "/work", "sonnet");
        run(home, false);
    }

    /// The row of the environment with key `key` in a table of conflicts, as one line.
    fn row_of<'a>(table: &'a str, key: &str) -> &'a str {
        table
            .lines()
            .find(|line| line.contains(key))
            .unwrap_or_else(|| panic!("no row for {key}: {table}"))
    }

    #[test]
    fn the_terminal_names_what_a_pick_changes_along_when_it_shows_what_waits() {
        let home = Home::new();
        api_and_other_share_a_folder(&home);
        let text = pending_text(&home);
        assert!(row_of(&text, "env:api").contains("Other"), "{text}");
        assert!(row_of(&text, "env:other").contains("Api"), "{text}");
    }

    #[test]
    fn the_terminal_names_what_a_pick_changes_along_when_a_sync_asks_about_it() {
        let home = Home::new();
        api_and_other_share_a_folder(&home);
        let mut plan = planned(&home);
        let tables = chatkeep::claude_cmd::conflict_questions(&mut plan, "work");
        assert_eq!(tables.len(), 2);
        assert!(
            row_of(&tables[0], "env:api").contains("Other"),
            "{}",
            tables[0]
        );
        assert!(
            row_of(&tables[1], "env:other").contains("Api"),
            "{}",
            tables[1]
        );
    }

    #[test]
    fn a_copy_that_would_change_another_environment_in_the_same_folder_waits_for_a_choice() {
        let home = Home::new();
        setup(
            &home,
            vec![api("a1", "/work", 3000)],
            vec![page::local("b1", "Other", "/work", 2000)],
        );
        page::set_model(&home, A, "/work", "opus");
        page::set_model(&home, B, "/work", "sonnet");
        // Each would bring its model to the folder in the other account, and change the
        // environment that is there already.
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert!(
            report.warnings.iter().any(|line| line
                == &format!(
                    "environment Api cannot be added to {B_ORG}: environment Other there starts in the same folder with another model, and the Claude app keeps one of those per folder; choose a version with chatkeep claude sync decide work, or in the Chatkeep app"
                )),
            "{:?}",
            report.warnings
        );
        let plan = examined(&home);
        let keys: Vec<&str> = plan
            .conflicts
            .iter()
            .map(|conflict| conflict.key.as_str())
            .collect();
        assert_eq!(keys, ["env:api", "env:other"]);
        assert_eq!(plan.conflicts[0].differs, ["model"]);
        assert_eq!(plan.conflicts[0].versions.len(), 1);
        // Each conflict names the environment a pick would change along with it.
        assert_eq!(plan.conflicts[0].also_changes, ["Other"]);
        assert_eq!(plan.conflicts[1].also_changes, ["Api"]);
        assert_eq!(page::names(&home, B), ["Other"]);

        // Choosing the version says: make it so. The folder in B takes the model with it,
        // and the report and the log name the other environment that changes with it.
        let report = decide(
            &home,
            &[],
            &[("env:api", sync::Resolution::Use(A.to_string()))],
        );
        assert_eq!(
            about(&report.applied),
            [
                format!("add 1 environment (work) -> {B}"),
                format!("update 1 environment (work) -> {B}")
            ]
        );
        assert_eq!(
            about(&report.warnings),
            [format!(
                "choosing Api also changes the model of environment Other in {B_ORG}: both start in the same folder, and the Claude app keeps one of those per folder"
            )]
        );
        let logged: Vec<(String, String, String, Vec<String>)> = environment_log(&home)
            .into_iter()
            .map(|entry| (entry.action, entry.chat, entry.account, entry.changed))
            .collect();
        assert_eq!(
            logged,
            [
                (
                    "add".to_string(),
                    "env:api".to_string(),
                    B_ORG.to_string(),
                    vec![]
                ),
                (
                    "update".to_string(),
                    "env:other".to_string(),
                    B_ORG.to_string(),
                    vec!["model".to_string()]
                ),
            ]
        );
        assert_eq!(page::names(&home, B), ["Api", "Other"]);
        let state = page::state(&home, B);
        assert_eq!(
            state["placeDefaults"]["local::/work"]["modelId"],
            json!("opus")
        );
        for preset in state["presets"].as_array().unwrap() {
            assert_eq!(preset["settings"]["modelId"], json!("opus"), "{preset}");
        }
        // Nobody chose that change for the other one, so no sync carries it on to A as if it
        // were an edit: it still waits, and the sync says why.
        assert_eq!(
            records(&home)["work"]["touched"]["env:other"],
            json!(["model"])
        );
        for _ in 0..2 {
            let report = run(&home, false);
            assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
            assert!(
                report.warnings.iter().any(|line| line
                    == "environment Other waits for a choice: its model changed when another environment in the same folder was chosen, so it is not copied on its own; choose a version with chatkeep claude sync decide work, or in the Chatkeep app"),
                "{:?}",
                report.warnings
            );
        }
        assert_eq!(page::names(&home, A), ["Api"]);
        let plan = examined(&home);
        let [waits] = plan.conflicts.as_slice() else {
            panic!("one conflict, got {:?}", plan.conflicts);
        };
        assert_eq!((waits.key.as_str(), waits.versions.len()), ("env:other", 1));
        assert_eq!(waits.differs, ["model"]);
        assert!(waits.also_changes.is_empty());

        // Chosen, it goes, and with every account holding it nothing waits anymore.
        let report = decide(
            &home,
            &[],
            &[("env:other", sync::Resolution::Use(B.to_string()))],
        );
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {A}")]
        );
        assert!(about(&report.warnings).is_empty(), "{:?}", report.warnings);
        assert!(planned(&home).conflicts.is_empty());
        assert!(records(&home)["work"].get("touched").is_none());
        assert!(about(&run(&home, false).applied).is_empty());
    }

    #[test]
    fn an_environment_that_changed_along_does_not_travel_to_an_account_that_was_left_out() {
        let home = Home::new();
        let app = home.folder("app");
        two_accounts(&home);
        home.desktop_entry(C, "org-c", "one", SESSION, &app);
        sync::set_profile(
            &home.rt,
            "work",
            &["aaaa".to_string(), "bbbb".to_string(), "cccc".to_string()],
        )
        .unwrap();
        // B and C agree on Site. All three hold Api; C deletes it later and keeps that.
        let site = |id: &str| page::local(id, "Site", "/work", 1000);
        page::create(
            &home,
            &[
                (A, vec![api("a1", "/work", 3000)]),
                (B, vec![api("b1", "/work", 2000), site("b2")]),
                (C, vec![api("c1", "/work", 2000), site("c2")]),
            ],
        );
        page::set_model(&home, A, "/work", "opus");
        page::set_model(&home, B, "/work", "sonnet");
        page::set_model(&home, C, "/work", "sonnet");
        run(&home, false);
        // Site is kept apart from A for now, so only Api is in question.
        page::delete(&home, C, "Api");
        run(&home, false);
        decide(&home, &[("env:api", sync::Choice::Keep)], &[]);
        let plan = examined(&home);
        let api_conflict = plan
            .conflicts
            .iter()
            .find(|conflict| conflict.key == "env:api")
            .unwrap();
        // C deleted Api, so a pick does not reach it: only B's Site would change along.
        assert_eq!(api_conflict.also_changes, ["Site"]);

        let report = decide(
            &home,
            &[],
            &[("env:api", sync::Resolution::Use(A.to_string()))],
        );
        assert!(
            report.warnings.iter().any(|line| line
                == &format!(
                    "choosing Api also changes the model of environment Site in {B_ORG}: both start in the same folder, and the Claude app keeps one of those per folder"
                )),
            "{:?}",
            report.warnings
        );
        let model = |account: &str| {
            page::preset(&home, account, "Site").unwrap()["settings"]["modelId"].clone()
        };
        assert_eq!(model(B), json!("opus"));
        assert_eq!(model(C), json!("sonnet"));

        // B's Site differs from the one it agreed on with C, but nobody edited it: C keeps
        // its own until the user chooses.
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert_eq!(model(C), json!("sonnet"));
        let plan = planned(&home);
        let site_conflict = plan
            .conflicts
            .iter()
            .find(|conflict| conflict.key == "env:site")
            .unwrap();
        assert_eq!(site_conflict.versions.len(), 2);
        assert_eq!(site_conflict.differs, ["model"]);
    }

    #[test]
    fn a_rename_the_sync_cannot_carry_out_is_not_listed_as_a_rename() {
        let home = Home::new();
        in_step(&home);
        // B has a cloud environment named Backend, so A's rename cannot reach B.
        let cloud = json!({"id": "c1", "name": "Backend", "createdAt": 1, "lastUsedAt": 2,
            "target": {"kind": "cloud", "worker": {"type": "pool", "id": "w"}, "repos": []}});
        page::put_organisation(
            &home,
            B,
            "dddddddd-4444-4444-8444-444444444444",
            vec![cloud],
        );
        page::rename(&home, A, "Api", "Backend");
        let items = planned(&home).items();
        let keys: Vec<(&str, Option<&str>)> = items
            .iter()
            .filter(|item| item.kind == sync::Kind::Environment)
            .map(|item| (item.key.as_str(), item.renamed_from.as_deref()))
            .collect();
        assert_eq!(keys, [("env:api", None), ("env:backend", None)]);
    }

    #[test]
    fn a_name_a_cloud_environment_has_in_the_other_account_is_not_copied_there() {
        let home = Home::new();
        setup(
            &home,
            vec![
                api("a1", "/work/api", 2000),
                page::local("a2", "Site", "/work/site", 1000),
            ],
            Vec::new(),
        );
        let cloud = json!({"id": "c1", "name": "API", "createdAt": 1, "lastUsedAt": 2,
            "target": {"kind": "cloud", "worker": {"type": "pool", "id": "w"}, "repos": []}});
        page::put_organisation(
            &home,
            B,
            "dddddddd-4444-4444-8444-444444444444",
            vec![cloud],
        );
        let report = run(&home, false);
        // The other environment still goes: one name that is taken holds nothing else back.
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert_eq!(
            about(&report.warnings),
            [format!(
                "environment Api is not copied to {B_ORG}: a cloud environment there has that name"
            )]
        );
        assert_eq!(page::names(&home, B), ["Site"]);
    }

    #[test]
    fn an_account_with_an_environment_the_app_would_drop_is_left_alone() {
        let home = Home::new();
        setup(
            &home,
            vec![api("a1", "/work/api", 2000)],
            vec![
                json!({"id": "b9", "name": "Broken", "createdAt": 1, "lastUsedAt": 2,
                "target": {"kind": "local"}}),
            ],
        );
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert_eq!(
            about(&report.warnings),
            [format!(
                "environments of {B_ORG} left alone: the account has an environment the Claude app would drop (its local target has no folder)"
            )]
        );
        assert_eq!(page::names(&home, B), ["Broken"]);
    }

    #[test]
    fn members_of_one_account_share_its_environments_and_are_all_named() {
        let home = Home::new();
        let app = home.folder("app");
        two_accounts(&home);
        home.desktop_entry(A, "org-x", "one", SESSION, &app);
        sync::set_profile(
            &home.rt,
            "work",
            &[
                format!("{A}/org-a"),
                format!("{A}/org-x"),
                format!("{B}/org-b"),
            ],
        )
        .unwrap();
        page::create(
            &home,
            &[
                (A, vec![api("a1", "/work/a", 3000)]),
                (B, vec![api("b1", "/work/b", 2000)]),
            ],
        );
        run(&home, false);
        let plan = planned(&home);
        assert_eq!(
            plan.conflicts[0].versions[0].accounts,
            [format!("{A}/org-a"), format!("{A}/org-x")]
        );
        // One change for the account, whichever member names it.
        let report = decide(
            &home,
            &[],
            &[("env:api", sync::Resolution::Use(B_ORG.to_string()))],
        );
        assert_eq!(
            about(&report.applied),
            [format!("update 1 environment (work) -> {A}")]
        );
        page::delete(&home, A, "Api");
        let pending = planned(&home).pending();
        assert_eq!(
            pending[0].deleted_in,
            [format!("{A}/org-a"), format!("{A}/org-x")]
        );
    }

    #[test]
    fn environment_records_that_cannot_be_read_stop_nothing_else_and_are_left_as_they_are() {
        let home = Home::new();
        let (a_one, _, b_two, _) = two_accounts(&home);
        page::create(
            &home,
            &[(A, vec![api("a1", "/work/api", 2000)]), (B, Vec::new())],
        );
        let records = sync::environments_path(&home.rt.layout.chatkeep_home);
        fs::write(&records, "{ broken").unwrap();
        let report = run(&home, false);
        assert_eq!(chat_count(a_one.parent().unwrap()), 3);
        assert_eq!(chat_count(b_two.parent().unwrap()), 3);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        let notes = about(&report.warnings);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with("environments left alone:")
                && notes[0].contains("sync-environments.json is not valid JSON"),
            "{notes:?}"
        );
        assert!(page::names(&home, B).is_empty());
        assert_eq!(fs::read_to_string(&records).unwrap(), "{ broken");
        let mut last = String::new();
        sync::watch_round(&home.rt, None, &mut last).unwrap();
        sync::remove_profile(&home.rt, "work").unwrap();
        assert_eq!(fs::read_to_string(&records).unwrap(), "{ broken");
    }

    #[test]
    fn the_newest_backup_is_put_back_and_nothing_is_settled_on_its_own_after_that() {
        let home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        run(&home, false);
        assert_eq!(page::names(&home, B), ["Api"]);

        cli(&home, &["claude", "sync", "restore-environments", "-y"]).unwrap();
        assert!(page::names(&home, B).is_empty());
        assert_eq!(page::names(&home, A), ["Api"]);
        assert!(records(&home)["work"].get("base").is_none());
        let note = notes(&home);
        assert!(
            note.last().unwrap().title.starts_with(
                "put all page storage of the Claude app, of every account, back to how it was on"
            ),
            "{note:?}"
        );
        // What was there before the restore is a backup too.
        let backups = home.rt.layout.backup_root().join("environments");
        assert_eq!(fs::read_dir(backups).unwrap().count(), 2);
        // B held it at the last sync and no longer does: that waits for a decision.
        let report = run(&home, false);
        assert!(about(&report.applied).is_empty(), "{:?}", report.applied);
        assert_eq!(planned(&home).pending().len(), 1);
        assert!(page::names(&home, B).is_empty());
    }

    /// The reason a refused command carries for an app, if any.
    fn reason_of(err: &anyhow::Error) -> Option<&'static str> {
        err.chain()
            .find_map(|cause| cause.downcast_ref::<chatkeep::ui::Reasoned>())
            .map(|reasoned| reasoned.reason)
    }

    #[test]
    fn the_question_puts_back_only_the_backup_it_named() {
        let home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        run(&home, false);
        assert_eq!(page::names(&home, B), ["Api"]);
        let mut asked = home.rt.clone();
        asked.yes = false;

        // No: nothing is put back.
        let Err(err) =
            chatkeep::claude_cmd::restore_environments_asking(&asked, None, |_| Ok(false))
        else {
            panic!("a no put a backup back");
        };
        assert_eq!(format!("{err:#}"), "aborted");
        assert_eq!(page::names(&home, B), ["Api"]);

        // A sync makes a newer backup while the question waits: the yes changes nothing.
        let backups = home.rt.layout.backup_root().join("environments");
        let refused = chatkeep::claude_cmd::restore_environments_asking(&asked, None, |question| {
            assert!(
                question.starts_with("Put all page storage of the Claude app back to"),
                "{question}"
            );
            page::move_to(&home, A, "Api", "/work/moved");
            run(&home, false);
            Ok(true)
        });
        let Err(err) = refused else {
            panic!("a backup the question did not name was put back");
        };
        assert_eq!(reason_of(&err), Some("backup_changed"), "{err:#}");
        assert_eq!(cwd(&home, B, "Api"), json!("/work/moved"));
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 2);

        // Asked again, the yes puts back the backup the question named.
        assert!(
            chatkeep::claude_cmd::restore_environments_asking(&asked, None, |_| Ok(true)).is_ok()
        );
        assert_eq!(cwd(&home, B, "Api"), json!("/work/api"));
    }

    #[test]
    fn the_command_line_shows_and_takes_decisions_about_environments() {
        let home = Home::new();
        setup(
            &home,
            vec![
                api("a1", "/work/a", 3000),
                page::local("a2", "Site", "/work/site", 1000),
            ],
            vec![
                api("b1", "/work/b", 2000),
                page::local("b2", "Site", "/work/site", 1000),
            ],
        );
        run(&home, false);
        page::delete(&home, A, "Site");
        let waiting = pending_text(&home);
        assert!(waiting.contains("Site (environment)"), "{waiting}");
        assert!(waiting.contains("env:site"), "{waiting}");
        assert!(
            waiting.contains("Environments that differ between the accounts of work"),
            "{waiting}"
        );
        assert!(waiting.contains("env:api"), "{waiting}");
        assert!(waiting.contains("cwd"), "{waiting}");
        assert!(waiting.contains("--use ID=ACCOUNT"), "{waiting}");

        cli(
            &home,
            &[
                "claude",
                "sync",
                "decide",
                "work",
                "--use",
                "env:api=aaaa",
                "--keep",
                "env:site",
                "-y",
            ],
        )
        .unwrap();
        assert_eq!(cwd(&home, B, "Api"), json!("/work/a"));
        assert_eq!(page::names(&home, B), ["Api", "Site"]);
        let none = pending_text(&home);
        assert!(
            none.contains("work: nothing waits for a decision"),
            "{none}"
        );
        let log = log_text(&home);
        assert!(log.contains("Api (environment)"), "{log}");

        // A decision that names no account, or no environment that waits, says so.
        let err = cli(
            &home,
            &["claude", "sync", "decide", "work", "--use", "env:api", "-y"],
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("names no account"), "{err:#}");
        let err = cli(
            &home,
            &[
                "claude",
                "sync",
                "decide",
                "work",
                "--keep-apart",
                "env:api",
                "-y",
            ],
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("no environment \"env:api\" differs"),
            "{err:#}"
        );
    }

    /// A and B hold `Api` alike, and `Api tests` too unless the two folders differ.
    fn api_and_api_tests(home: &Home, tests_a: &str, tests_b: &str) {
        setup(
            home,
            vec![
                api("a1", "/work/api", 2000),
                page::local("a2", "Api tests", tests_a, 3000),
            ],
            vec![
                api("b1", "/work/api", 2000),
                page::local("b2", "Api tests", tests_b, 2000),
            ],
        );
        run(home, false);
    }

    /// `Api tests` was deleted in A and waits for a decision; `env:api` waits for none, as a
    /// key that went stale would.
    fn api_tests_deleted_in_a(home: &Home) {
        api_and_api_tests(home, "/work/tests", "/work/tests");
        page::delete(home, A, "Api tests");
        let waiting: Vec<String> = planned(home)
            .pending()
            .iter()
            .map(|chat| chat.chat.clone())
            .collect();
        assert_eq!(waiting, ["env:api tests"]);
    }

    #[test]
    fn a_stale_key_to_remove_matches_the_start_of_another_without_exact() {
        let home = Home::new();
        api_tests_deleted_in_a(&home);
        cli(
            &home,
            &[
                "claude", "sync", "decide", "work", "--remove", "env:api", "-y",
            ],
        )
        .unwrap();
        assert_eq!(page::names(&home, B), ["Api"]);
    }

    #[test]
    fn with_exact_a_stale_key_to_remove_is_an_error_that_changes_nothing() {
        let home = Home::new();
        api_tests_deleted_in_a(&home);
        let before = (records(&home), log_text(&home));
        let err = cli(
            &home,
            &[
                "claude", "sync", "decide", "work", "--exact", "--remove", "env:api", "-y",
            ],
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains(
                "no chat, scheduled task or environment \"env:api\" waits for a decision"
            ),
            "{err:#}"
        );
        assert_eq!(page::names(&home, B), ["Api", "Api tests"]);
        assert_eq!((records(&home), log_text(&home)), before);
        assert_eq!(planned(&home).pending().len(), 1);

        // Its full key matches.
        cli(
            &home,
            &[
                "claude",
                "sync",
                "decide",
                "work",
                "--exact",
                "--remove",
                "env:api tests",
                "-y",
            ],
        )
        .unwrap();
        assert_eq!(page::names(&home, B), ["Api"]);
    }

    #[test]
    fn a_stale_key_to_use_matches_the_start_of_another_without_exact() {
        let home = Home::new();
        api_and_api_tests(&home, "/work/a", "/work/b");
        let keys: Vec<String> = planned(&home)
            .conflicts
            .iter()
            .map(|conflict| conflict.key.clone())
            .collect();
        assert_eq!(keys, ["env:api tests"]);
        cli(
            &home,
            &[
                "claude",
                "sync",
                "decide",
                "work",
                "--use",
                "env:api=aaaa",
                "-y",
            ],
        )
        .unwrap();
        assert_eq!(cwd(&home, B, "Api tests"), json!("/work/a"));
    }

    #[test]
    fn with_exact_a_stale_key_or_the_start_of_an_account_to_use_is_an_error_that_changes_nothing() {
        let home = Home::new();
        api_and_api_tests(&home, "/work/a", "/work/b");
        let before = (records(&home), log_text(&home));
        for pick in [
            format!("env:api={A_ORG}"),
            // The key is exact, the account only the start of an id.
            "env:api tests=aaaa".to_string(),
        ] {
            let err = cli(
                &home,
                &[
                    "claude", "sync", "decide", "work", "--exact", "--use", &pick, "-y",
                ],
            )
            .unwrap_err();
            let said = format!("{err:#}");
            assert!(
                said.contains("no environment \"env:api\" differs")
                    || said.contains("no account aaaa holds a version of environment Api tests"),
                "{pick}: {said}"
            );
            assert_eq!(cwd(&home, B, "Api tests"), json!("/work/b"), "{pick}");
            assert_eq!((records(&home), log_text(&home)), before, "{pick}");
        }

        // Under --exact an account is not trimmed either, as no ID or KEY is.
        let err = cli(
            &home,
            &[
                "claude",
                "sync",
                "decide",
                "work",
                "--exact",
                "--use",
                &format!("env:api tests= {A}"),
                "-y",
            ],
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains(&format!("no account  {A} holds a version")),
            "{err:#}"
        );
        assert_eq!(cwd(&home, B, "Api tests"), json!("/work/b"));

        // The full key with a full account/organization, or a full account id, matches.
        cli(
            &home,
            &[
                "claude",
                "sync",
                "decide",
                "work",
                "--exact",
                "--use",
                &format!("env:api tests={A}"),
                "-y",
            ],
        )
        .unwrap();
        assert_eq!(cwd(&home, B, "Api tests"), json!("/work/a"));
    }

    #[test]
    fn the_words_of_the_sync_commands_cover_environments() {
        use clap::CommandFactory;
        let root = Cli::command();
        let claude = root.find_subcommand("claude").unwrap();
        let mut texts = Vec::new();
        help_texts(claude.find_subcommand("sync").unwrap(), &mut texts);
        let about_tasks: Vec<&String> = texts
            .iter()
            .filter(|text| text.contains("scheduled task"))
            .collect();
        assert!(!about_tasks.is_empty());
        for text in about_tasks {
            assert!(text.contains("environment"), "{text}");
        }
        for words in [
            chatkeep::claude_cmd::WATCH_START,
            chatkeep::claude_cmd::AUTO_ON_HINT,
        ] {
            assert!(words.contains("environments"), "{words}");
        }
        let overview = chatkeep::ui::help_text(chatkeep::ui::Theme::plain(), 200);
        assert!(overview.contains("environments"), "{overview}");
        // No profile can carry the name of the command that puts a backup back.
        let named = sync::set_profile(
            &Home::new().rt,
            "restore-environments",
            &["a".to_string(), "b".to_string()],
        )
        .unwrap_err();
        assert!(format!("{named:#}").contains("is an action"), "{named:#}");
    }

    #[test]
    fn a_half_copied_store_never_ends_a_sync() {
        let home = Home::new();
        let (a_dir, b_dir) = two_task_lists(&home, &[task("mail", "0 12 * * *", None)], &[]);
        page::create(
            &home,
            &[
                (A, vec![api("a1", "/work/api", 2000)]),
                (B, vec![api("b1", "/work/api", 2000)]),
            ],
        );
        // The environments are on record, so the sync has something to say about them.
        let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
        let plan = sync::plan(&home.rt, "work", &config.profiles["work"]).unwrap();
        let mut dry = home.rt.clone();
        dry.dry_run = true;
        sync::execute(&dry, &plan, false, "manual").unwrap();
        fs::write(
            sync::environments_path(&home.rt.layout.chatkeep_home),
            json!({"work": {"known": {A: {"env:api": "a1"}, B: {"env:api": "b1"}}}}).to_string(),
        )
        .unwrap();
        page::damage_table(&home);

        let report = run(&home, false);
        let notes = about(&report.warnings);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].starts_with(
                "environments left alone: the Claude app's storage cannot be read right now"
            ),
            "{notes:?}"
        );
        // Chats and tasks go on.
        assert_eq!(chat_count(&a_dir), 3);
        assert_eq!(chat_count(&b_dir), 3);
        assert_eq!(task_ids(&b_dir), ["mail"]);
        // So does the watcher, and what is asked about what waits.
        let mut last = String::new();
        sync::watch_round(&home.rt, None, &mut last).unwrap();
        assert!(planned(&home).pending().is_empty());
    }

    /// The desktop app shows up as soon as the file beside the store is written: after
    /// chatkeep's last look before the write, and before its look after it.
    struct StartsDuringTheWrite(PathBuf);

    impl chatkeep::cursor::process::ProcessSource for StartsDuringTheWrite {
        fn processes(&self) -> anyhow::Result<Vec<chatkeep::cursor::process::ProcessInfo>> {
            Ok(if self.0.exists() {
                vec![process(7, DESKTOP_APP)]
            } else {
                Vec::new()
            })
        }
    }

    #[test]
    fn an_app_started_during_the_write_is_told_with_the_backup_and_how_to_put_it_back() {
        let mut home = Home::new();
        setup(&home, vec![api("a1", "/work/api", 2000)], Vec::new());
        home.rt.processes = std::sync::Arc::new(StartsDuringTheWrite(page::mirror(&home)));
        let report = run(&home, false);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        let backups = home.rt.layout.backup_root().join("environments");
        let backup = fs::read_dir(backups)
            .unwrap()
            .flatten()
            .next()
            .unwrap()
            .path();
        let warned: Vec<&String> = report
            .warnings
            .iter()
            .filter(|line| line.starts_with("the Claude app was started while chatkeep wrote"))
            .collect();
        assert_eq!(warned.len(), 1, "{:?}", report.warnings);
        assert!(
            warned[0].contains(&backup.file_name().unwrap().to_string_lossy().to_string()),
            "{warned:?}"
        );
        assert!(
            warned[0].contains("chatkeep claude sync restore-environments puts it back"),
            "{warned:?}"
        );
    }

    #[test]
    fn environment_records_that_cannot_be_written_are_a_warning_and_no_failure() {
        let home = Home::new();
        let (a_one, _, b_two, _) = two_accounts(&home);
        page::create(
            &home,
            &[(A, vec![api("a1", "/work/api", 2000)]), (B, Vec::new())],
        );
        // A folder where the records file belongs: nothing can be written there.
        let records = sync::environments_path(&home.rt.layout.chatkeep_home);
        fs::create_dir_all(&records).unwrap();
        let report = run(&home, false);
        assert_eq!(chat_count(a_one.parent().unwrap()), 3);
        assert_eq!(chat_count(b_two.parent().unwrap()), 3);
        assert_eq!(
            about(&report.applied),
            [format!("add 1 environment (work) -> {B}")]
        );
        assert_eq!(page::names(&home, B), ["Api"]);
        let warned = about(&report.warnings);
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(
            warned[0].starts_with("what chatkeep records about environments could not be saved in"),
            "{warned:?}"
        );
        // The chat records of that run are saved.
        let saved = fs::read_to_string(sync::config_path(&home.rt.layout.chatkeep_home)).unwrap();
        assert!(saved.contains(THIRD), "{saved}");
    }
}

/// The desktop app holds one organization of an account at a time. Its log says which, and
/// only that organization's lists wait.
mod organizations {
    use super::*;

    /// What the fake home holds: account C with its organizations `org-c` and `org-other`,
    /// and account A, all three in profile `orgs` and in step on one chat.
    struct Orgs {
        open: PathBuf,
        other: PathBuf,
        elsewhere: PathBuf,
    }

    impl Orgs {
        fn chat(dir: &Path) -> PathBuf {
            dir.join("local_one.json")
        }

        fn title(dir: &Path) -> String {
            let json: Value =
                serde_json::from_str(&fs::read_to_string(Self::chat(dir)).unwrap()).unwrap();
            json["title"].as_str().unwrap().to_string()
        }

        /// Account A renames the chat: the newest entry, so both organizations of C follow.
        fn rename_elsewhere(&self, title: &str, at: u64) {
            retitle(&Self::chat(&self.elsewhere), title, at);
        }
    }

    fn orgs(home: &Home) -> Orgs {
        let app = home.folder("app");
        home.session(&app, THIRD);
        let folder = |account: &str, org: &str| {
            let file = home.desktop_entry(account, org, "one", THIRD, &app);
            touch(&file, 100);
            file.parent().unwrap().to_path_buf()
        };
        let found = Orgs {
            open: folder(C, "org-c"),
            other: folder(C, "org-other"),
            elsewhere: folder(A, "org-a"),
        };
        let specs = [
            "cccc/org-c".to_string(),
            "cccc/org-other".to_string(),
            "aaaa".to_string(),
        ];
        sync::set_profile(&home.rt, "orgs", &specs).unwrap();
        sync_orgs(home, false);
        found
    }

    fn planned(home: &Home) -> sync::Plan {
        let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
        sync::plan(&home.rt, "orgs", &config.profiles["orgs"]).unwrap()
    }

    fn sync_orgs(home: &Home, remove: bool) -> chatkeep::engine::Report {
        sync::execute(&home.rt, &planned(home), remove, "manual").unwrap()
    }

    /// The chat of these tests as `claude sync items` lists it.
    fn the_chat(home: &Home) -> sync::Item {
        planned(home)
            .items()
            .into_iter()
            .find(|item| item.key == THIRD)
            .unwrap()
    }

    fn says(report: &chatkeep::engine::Report, words: &str) -> bool {
        report.warnings.iter().any(|line| line.contains(words))
    }

    /// The app is open with C, and its log does not say beyond doubt which organization it
    /// holds: both of them wait, as before chatkeep read the log.
    fn the_whole_account_waits(home: &Home, lists: &Orgs) {
        lists.rename_elsewhere("Renamed in A", 500);
        let report = sync_orgs(home, false);
        assert!(
            says(
                &report,
                "2 changes wait for the account the desktop app is open with"
            ),
            "{:?}",
            report.warnings
        );
        assert_eq!(Orgs::title(&lists.open), "Chat one");
        assert_eq!(Orgs::title(&lists.other), "Chat one");
    }

    #[test]
    fn the_other_organization_is_updated_while_the_app_is_open_with_one() {
        let mut home = Home::new();
        let lists = orgs(&home);
        write_tasks(&lists.elsewhere, &[task("mail", "0 12 * * *", None)], 200);
        write_tasks(&lists.open, &[], 100);
        write_tasks(&lists.other, &[], 100);
        home.app_open_with(C, "org-c");
        lists.rename_elsewhere("Renamed in A", 500);

        let report = sync_orgs(&home, false);
        // The organization the app does not hold gets the title and the task now.
        assert_eq!(Orgs::title(&lists.other), "Renamed in A");
        assert_eq!(task_ids(&lists.other), ["mail"]);
        // The one it holds waits: the app would write its own copy back.
        assert_eq!(Orgs::title(&lists.open), "Chat one");
        assert!(task_ids(&lists.open).is_empty());
        assert!(
            says(
                &report,
                "2 changes wait for the organization the desktop app is open with"
            ),
            "{:?}",
            report.warnings
        );
        assert_eq!(
            planned(&home).waiting(),
            [sync::Waiting {
                account: format!("{C}/org-c"),
                changes: 2,
                reason: sync::WaitReason::AppOpen,
            }]
        );

        // Once the app is quit, the open organization follows.
        home.running(Vec::new());
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.open), "Renamed in A");
        assert_eq!(task_ids(&lists.open), ["mail"]);
        assert!(planned(&home).waiting().is_empty());
    }

    #[test]
    fn a_removal_reaches_the_other_organization_and_waits_for_the_open_one() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        fs::remove_file(Orgs::chat(&lists.elsewhere)).unwrap();

        let waiting = planned(&home).pending();
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].remove_waits);
        sync_orgs(&home, true);
        assert!(!Orgs::chat(&lists.other).exists());
        assert!(Orgs::chat(&lists.open).exists());

        home.running(Vec::new());
        sync_orgs(&home, true);
        assert!(!Orgs::chat(&lists.open).exists());
    }

    #[test]
    fn a_log_from_before_the_app_started_is_not_believed() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        // Every line is of an earlier run of the app.
        let old: Vec<(i64, String)> = home
            .load_lines(C, "org-c")
            .into_iter()
            .map(|line| (APP_START - 60, line))
            .collect();
        home.app_log("main.log", &old);
        the_whole_account_waits(&home, &lists);
    }

    #[test]
    fn a_log_about_another_account_is_not_believed() {
        let mut home = Home::new();
        let lists = orgs(&home);
        // The log says the app loaded A; its settings say it is signed in with C.
        home.app_open_with(A, "org-c");
        home.app_started(7, C, APP_START);
        the_whole_account_waits(&home, &lists);
    }

    #[test]
    fn a_switch_that_has_not_finished_is_not_believed() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        let mut lines: Vec<(i64, String)> = home
            .load_lines(C, "org-c")
            .into_iter()
            .map(|line| (APP_START + 1, line))
            .collect();
        // The app said it leaves org-c, and has not said yet that it read the next list.
        lines.extend(
            Home::switch_lines("org-c", "org-other")
                .into_iter()
                .map(|line| (APP_START + 90, line)),
        );
        home.app_log("main.log", &lines);
        the_whole_account_waits(&home, &lists);
    }

    #[test]
    fn a_load_that_has_not_finished_is_not_believed() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        // Only the first line of a load: the app still saves what it held before.
        let first = home.load_lines(C, "org-other").remove(0);
        home.app_log("main.log", &[(APP_START + 1, first)]);
        the_whole_account_waits(&home, &lists);
    }

    #[test]
    fn without_a_log_the_whole_account_waits() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        fs::remove_dir_all(home.rt.layout.desktop_logs_dir.clone().unwrap()).unwrap();
        the_whole_account_waits(&home, &lists);
    }

    #[test]
    fn a_start_note_of_another_process_is_not_believed() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        // The app that runs is not the one whose start its settings note: that note is left
        // over, and so the lines after it may be of an earlier run.
        home.running(vec![process(8, DESKTOP_APP)]);
        the_whole_account_waits(&home, &lists);
    }

    #[test]
    fn the_open_organization_is_found_in_an_older_part_of_the_log() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        // The app has run for days: the load is in the part of the log that was set aside.
        let load: Vec<(i64, String)> = home
            .load_lines(C, "org-c")
            .into_iter()
            .map(|line| (APP_START + 1, line))
            .collect();
        home.app_log("main1.log", &load);
        home.app_log(
            "main.log",
            &[(
                APP_START + 5000,
                "LocalSessions.getPrChecks: cwd=".to_string(),
            )],
        );
        lists.rename_elsewhere("Renamed in A", 500);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Renamed in A");
        assert_eq!(Orgs::title(&lists.open), "Chat one");
    }

    /// What the app's log holds when the app was in `from` and switched to `to` (each an
    /// account and an organization) at `SWITCH`.
    fn switch_lines(home: &Home, from: (&str, &str), to: (&str, &str)) -> Vec<(i64, String)> {
        let mut lines = vec![Home::earlier_run()];
        lines.extend(
            home.load_lines(from.0, from.1)
                .into_iter()
                .map(|line| (APP_START + 1, line)),
        );
        lines.extend(
            Home::switch_lines(from.1, to.1)
                .into_iter()
                .chain(home.load_lines(to.0, to.1))
                .map(|line| (SWITCH, line)),
        );
        lines
    }

    /// The app was in `from` and switched to `to`: its settings and its log say so in full.
    fn switched(home: &mut Home, from: (&str, &str), to: (&str, &str)) {
        home.app_started(7, to.0, APP_START);
        home.app_log("main.log", &switch_lines(home, from, to));
    }

    /// When the app switches in these tests, in seconds since 1970.
    const SWITCH: i64 = APP_START + 90;

    /// The app switches to `organization` of C.
    fn switch_to(home: &mut Home, from: &str, organization: &str) {
        switched(home, (C, from), (C, organization));
    }

    /// The chat of these tests has a running process that started before the app switched,
    /// or not anymore. The app runs either way.
    fn chat_runs(home: &mut Home, runs: bool) {
        chat_runs_since(home, runs, Some(SWITCH - 60));
    }

    /// The same, with the second the chat's process started, if it says.
    fn chat_runs_since(home: &mut Home, runs: bool, started: Option<i64>) {
        let live = home.rt.layout.live_dir();
        fs::create_dir_all(&live).unwrap();
        let mut session = json!({"pid": 42, "sessionId": THIRD, "cwd": home.root, "name": "Busy"});
        if let Some(started) = started {
            session["startedAt"] = json!(started * 1000 + 520);
        }
        fs::write(live.join("42.json"), session.to_string()).unwrap();
        let mut processes = vec![process(7, DESKTOP_APP)];
        if runs {
            processes.push(process(42, "/x/versions/2.1.0"));
        }
        home.running(processes);
    }

    fn held_chats(home: &Home, account: &str) -> usize {
        planned(home)
            .waiting()
            .iter()
            .filter(|waiting| {
                waiting.account == account && waiting.reason == sync::WaitReason::ChatHeld
            })
            .map(|waiting| waiting.changes)
            .sum()
    }

    #[test]
    fn a_chat_that_ran_when_the_app_left_its_organization_waits_until_the_app_quits() {
        let mut home = Home::new();
        let lists = orgs(&home);
        // The app left org-other for org-c while the chat was at work: it keeps that chat in
        // memory and goes on writing its entry in org-other.
        switch_to(&mut home, "org-other", "org-c");
        chat_runs(&mut home, true);
        lists.rename_elsewhere("Renamed in A", 500);

        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert!(
            says(
                &report,
                "1 change waits: the desktop app still holds that chat from an organization it left, and would write its own copy back; quit the app, or switch it back to that organization and away again, and sync again"
            ),
            "{:?}",
            report.warnings
        );
        assert_eq!(held_chats(&home, &format!("{C}/org-other")), 1);
        // The list of every chat says the same: it waits, and why.
        let item = the_chat(&home);
        assert_eq!(item.status, sync::ItemStatus::Waits);
        assert!(
            item.waits.contains(&sync::WaitReason::ChatHeld),
            "{:?}",
            item.waits
        );
        assert_eq!(
            item.accounts
                .iter()
                .map(|account| (account.account.as_str(), account.holding))
                .collect::<Vec<_>>(),
            [
                (format!("{C}/org-c").as_str(), sync::Holding::Listed),
                (format!("{C}/org-other").as_str(), sync::Holding::Listed),
                (format!("{A}/org-a").as_str(), sync::Holding::Listed),
            ]
        );

        // The chat's process stops. The app still holds the chat and saves it a few seconds
        // later, so the entry is not free: chatkeep remembers that the chat ran.
        chat_runs(&mut home, false);
        let mut last = String::new();
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert_eq!(held_chats(&home, &format!("{C}/org-other")), 1);

        // The app saves its own copy, with the title it had in memory. That is the newest
        // entry now, and it must not have been written over.
        retitle(
            &Orgs::chat(&lists.other),
            "Kept by the app",
            (SWITCH + 60) as u64,
        );
        lists.rename_elsewhere("Renamed again in A", (SWITCH + 120) as u64);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Kept by the app");

        // Once the app is quit, nothing holds the chat.
        home.running(Vec::new());
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Renamed again in A");
        assert!(!sync_held(&home).exists());
    }

    fn sync_held(home: &Home) -> PathBuf {
        home.rt.layout.chatkeep_home.join("sync-held.json")
    }

    #[test]
    fn a_chat_seen_running_is_remembered_by_the_next_chatkeep() {
        let mut home = Home::new();
        let lists = orgs(&home);
        switch_to(&mut home, "org-other", "org-c");
        chat_runs(&mut home, true);
        sync_orgs(&home, false);
        assert!(sync_held(&home).is_file());

        // Another chatkeep, later: the process is gone and the app has not saved yet. Only
        // the record says the app holds this chat.
        chat_runs(&mut home, false);
        lists.rename_elsewhere("Renamed in A", 500);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Chat one");

        // The app comes back to that organization and leaves it again: a chat that is not at
        // work then is saved and let go, so what was remembered no longer counts.
        let mut lines = switch_lines(&home, (C, "org-other"), (C, "org-c"));
        for (at, organization) in [(200, "org-other"), (300, "org-c")] {
            lines.extend(
                home.load_lines(C, organization)
                    .into_iter()
                    .map(|line| (APP_START + at, line)),
            );
        }
        home.app_log("main.log", &lines);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Renamed in A");
    }

    #[test]
    fn an_entry_the_app_saved_after_it_left_waits_and_one_chatkeep_wrote_does_not() {
        let mut home = Home::new();
        let lists = orgs(&home);
        switch_to(&mut home, "org-other", "org-c");

        // A rename made after the switch reaches the organization that was left. The copy
        // gets the time of the rename, which is after the switch too.
        lists.rename_elsewhere("First", (SWITCH + 100) as u64);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "First");
        // That write was chatkeep's own, so the next rename goes through as well.
        lists.rename_elsewhere("Second", (SWITCH + 200) as u64);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Second");

        // Now the app saves the entry itself: it still holds the chat. No process was ever
        // seen; the time of the file alone says so.
        touch(&Orgs::chat(&lists.other), (SWITCH + 300) as u64);
        lists.rename_elsewhere("Third", (SWITCH + 400) as u64);
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Second");
        assert!(
            says(&report, "the desktop app still holds that chat"),
            "{:?}",
            report.warnings
        );
        // A removal of that chat waits the same way.
        fs::remove_file(Orgs::chat(&lists.elsewhere)).unwrap();
        sync_orgs(&home, true);
        assert!(Orgs::chat(&lists.other).exists());
    }

    #[test]
    fn a_chat_the_app_kept_from_another_account_waits_too() {
        let mut home = Home::new();
        let lists = orgs(&home);
        // Two accounts are signed in. The app was in A and switched to C while the chat was
        // at work: it holds that chat for A, and writes its entry in A's list.
        switched(&mut home, (A, "org-a"), (C, "org-c"));
        chat_runs(&mut home, true);
        retitle(&Orgs::chat(&lists.other), "Renamed in org-other", 500);

        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), "Chat one");
        assert!(
            says(&report, "the desktop app still holds that chat"),
            "{:?}",
            report.warnings
        );
        assert_eq!(held_chats(&home, &format!("{A}/org-a")), 1);
    }

    #[test]
    fn a_running_chat_still_reaches_a_list_the_app_never_opened() {
        let mut home = Home::new();
        let lists = orgs(&home);
        // The app has only ever been in org-c since it started, and the chat runs there.
        home.app_open_with(C, "org-c");
        chat_runs(&mut home, true);
        retitle(&Orgs::chat(&lists.open), "Renamed while it runs", 500);

        sync_orgs(&home, false);
        // No list was left, so the app holds no chat anywhere else: both follow at once.
        assert_eq!(Orgs::title(&lists.other), "Renamed while it runs");
        assert_eq!(Orgs::title(&lists.elsewhere), "Renamed while it runs");
        assert!(!sync_held(&home).exists());
    }

    #[test]
    fn a_chat_worked_on_after_the_switch_still_reaches_the_list_that_was_left() {
        let mut home = Home::new();
        let lists = orgs(&home);
        // The app was in A; the user switched to C and works on the chat there. Its process
        // started after the switch, so it is not one the app kept for A.
        switched(&mut home, (A, "org-a"), (C, "org-c"));
        chat_runs_since(&mut home, true, Some(SWITCH + 50));
        retitle(
            &Orgs::chat(&lists.open),
            "Worked on in C",
            (SWITCH + 100) as u64,
        );
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), "Worked on in C");
        assert_eq!(Orgs::title(&lists.other), "Worked on in C");
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        // The turn ends, the process stops, the chat changes once more: nothing was put on
        // record about it, so that reaches A as well.
        chat_runs_since(&mut home, false, None);
        retitle(
            &Orgs::chat(&lists.open),
            "Later in C",
            (SWITCH + 200) as u64,
        );
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), "Later in C");

        // A process that does not say when it started may be one from before the switch.
        chat_runs_since(&mut home, true, None);
        retitle(&Orgs::chat(&lists.open), "Unsure", (SWITCH + 300) as u64);
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), "Later in C");
        assert!(
            says(&report, "the desktop app still holds that chat"),
            "{:?}",
            report.warnings
        );
    }

    /// The log of an app that started at `start` in org-other and left it for org-c at `leave`.
    fn left_other_at(home: &mut Home, start: i64, leave: i64) {
        home.app_started(7, C, start);
        let mut lines = vec![(start - 3600, "App is quitting".to_string())];
        lines.extend(
            home.load_lines(C, "org-other")
                .into_iter()
                .map(|line| (start + 1, line)),
        );
        lines.extend(
            Home::switch_lines("org-other", "org-c")
                .into_iter()
                .chain(home.load_lines(C, "org-c"))
                .map(|line| (leave, line)),
        );
        home.app_log("main.log", &lines);
    }

    #[test]
    fn a_chat_kept_when_the_app_left_in_the_hour_that_occurs_twice_waits() {
        use chrono::TimeZone;
        // 02:20 on the night the clock goes back, the second time it is 02:20.
        let leave = chrono::Utc
            .with_ymd_and_hms(2026, 10, 25, 1, 20, 0)
            .unwrap()
            .timestamp();
        let wall = chrono::Local.timestamp_opt(leave, 0).unwrap().naive_local();
        if !matches!(
            chrono::Local.from_local_datetime(&wall),
            chrono::LocalResult::Ambiguous(..)
        ) {
            // Where this runs no clock is set back that night; the rule itself is tested in
            // the sync module.
            return;
        }
        let mut home = Home::new();
        let lists = orgs(&home);
        left_other_at(&mut home, leave - 3 * 3600 - 1200, leave);
        // The chat was at work for half an hour when the app left: it is kept. Its process
        // started after the first 02:20 and before the second.
        chat_runs_since(&mut home, true, Some(leave - 1800));
        lists.rename_elsewhere("Renamed in A", 500);
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert!(
            says(&report, "the desktop app still holds that chat"),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn a_process_the_app_is_still_ending_when_it_leaves_is_not_remembered_as_kept() {
        let mut home = Home::new();
        let lists = orgs(&home);
        // The app left org-other a second ago. With one account signed in it keeps nothing
        // and ends every process, which takes a moment: this one still runs.
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        left_other_at(&mut home, now - 5000, now - 1);
        chat_runs_since(&mut home, true, Some(now - 600));
        lists.rename_elsewhere("Renamed in A", 500);
        // While it runs it may be a kept one: the change waits.
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert!(!sync_held(&home).exists());

        // The process is ended. Nothing was put on record, so the change goes through.
        chat_runs_since(&mut home, false, None);
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Renamed in A");
        assert!(!says(&report, "still holds"), "{:?}", report.warnings);
    }

    fn waiting_for(home: &Home, reason: sync::WaitReason) -> Vec<(String, usize)> {
        planned(home)
            .waiting()
            .into_iter()
            .filter(|waiting| waiting.reason == reason)
            .map(|waiting| (waiting.account, waiting.changes))
            .collect()
    }

    /// The app saved the chat in a list it does not hold now, and its log cannot say whether
    /// it left that list: the change waits, and chatkeep says why.
    fn the_app_may_hold_what_it_saved(home: &Home, lists: &Orgs, at: i64) {
        touch(&Orgs::chat(&lists.elsewhere), at as u64);
        let before = Orgs::title(&lists.elsewhere);
        retitle(&Orgs::chat(&lists.open), "Changed again", (at + 100) as u64);
        let report = sync_orgs(home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), before);
        assert!(
            says(
                &report,
                "1 change waits: the log of the desktop app does not go back to when the app started, so chatkeep cannot tell which chats the app still holds from lists it left; quit the app once and sync again"
            ),
            "{:?}",
            report.warnings
        );
        assert_eq!(
            waiting_for(home, sync::WaitReason::LogIncomplete),
            [(format!("{A}/org-a"), 1)]
        );
        assert_eq!(sync::WaitReason::LogIncomplete.word(), "log_incomplete");
        let item = the_chat(home);
        assert_eq!(item.status, sync::ItemStatus::Waits);
        assert!(
            item.waits.contains(&sync::WaitReason::LogIncomplete),
            "{:?}",
            item.waits
        );
    }

    #[test]
    fn a_log_whose_start_is_gone_holds_back_only_what_the_app_saved_and_says_so() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        retitle(&Orgs::chat(&lists.open), "First", (APP_START + 100) as u64);
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), "First");

        // Weeks later the first part of the log has been set aside and removed: which lists
        // the app opened and left is not known, so any entry written since it started may be
        // the app's. The copy chatkeep wrote itself is not, and the next change follows.
        let lines: Vec<(i64, String)> = home
            .load_lines(C, "org-c")
            .into_iter()
            .map(|line| (APP_START + 5000, line))
            .collect();
        home.app_log("main.log", &lines);
        retitle(
            &Orgs::chat(&lists.open),
            "Second",
            (APP_START + 6000) as u64,
        );
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.elsewhere), "Second");
        assert!(!says(&report, "does not go back"), "{:?}", report.warnings);
        assert!(waiting_for(&home, sync::WaitReason::LogIncomplete).is_empty());

        the_app_may_hold_what_it_saved(&home, &lists, APP_START + 7000);
    }

    #[cfg(unix)]
    #[test]
    fn a_log_file_that_cannot_be_read_holds_back_what_the_app_saved_and_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        // The newest part does not reach back to the start, and the part before it cannot be
        // read: it may hold a switch.
        let lines: Vec<(i64, String)> = home
            .load_lines(C, "org-c")
            .into_iter()
            .map(|line| (APP_START + 5000, line))
            .collect();
        home.app_log("main.log", &lines);
        home.app_log("main1.log", &[Home::earlier_run()]);
        let older = home
            .rt
            .layout
            .desktop_logs_dir
            .clone()
            .unwrap()
            .join("main1.log");
        fs::set_permissions(&older, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&older).is_ok() {
            // Whoever runs this may read every file: there is nothing to test then.
            return;
        }

        // No organization is believed to be open: both of C wait. A change still reaches A.
        retitle(&Orgs::chat(&lists.open), "First", (APP_START + 6000) as u64);
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert_eq!(Orgs::title(&lists.elsewhere), "First");
        assert!(
            says(&report, "for the account the desktop app is open with"),
            "{:?}",
            report.warnings
        );
        the_app_may_hold_what_it_saved(&home, &lists, APP_START + 7000);
    }

    #[test]
    fn while_the_settings_of_the_app_cannot_be_read_every_chat_waits_and_nothing_is_forgotten() {
        let mut home = Home::new();
        let lists = orgs(&home);
        switch_to(&mut home, "org-other", "org-c");
        chat_runs(&mut home, true);
        sync_orgs(&home, false);
        let record = fs::read_to_string(sync_held(&home)).unwrap();

        // The app is writing its settings: for one look there is no telling which account it
        // is signed in with, or when it started.
        let settings = home
            .rt
            .layout
            .desktop_dir
            .clone()
            .unwrap()
            .join("config.json");
        fs::write(&settings, "{ \"lastKnownAcc").unwrap();
        chat_runs(&mut home, false);
        lists.rename_elsewhere("Renamed in A", 500);
        let report = sync_orgs(&home, false);
        // Every list may be the one the app holds, so no chat is updated anywhere.
        assert_eq!(Orgs::title(&lists.open), "Chat one");
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert!(
            says(
                &report,
                "2 changes wait: the desktop app is open and its settings do not say which account it is signed in with"
            ),
            "{:?}",
            report.warnings
        );
        // What chatkeep remembered about the chat that ran is still there.
        assert_eq!(fs::read_to_string(sync_held(&home)).unwrap(), record);

        // The settings are whole again. The chat's process is gone, and only the record says
        // the app still holds it in the organization it left.
        home.app_started(7, C, APP_START);
        let report = sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert!(
            says(&report, "the desktop app still holds that chat"),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn a_list_the_app_opened_after_the_plan_is_left_alone() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        lists.rename_elsewhere("Renamed in A", 500);
        let plan = planned(&home);

        // Between the plan and the write, the app switches to the other organization.
        switch_to(&mut home, "org-c", "org-other");
        let report = sync::execute(&home.rt, &plan, false, "manual").unwrap();
        assert!(report.applied.is_empty(), "{:?}", report.applied);
        assert_eq!(Orgs::title(&lists.other), "Chat one");
        assert_eq!(Orgs::title(&lists.open), "Chat one");

        // The next sync sees the switch: the organization that was left is free now.
        sync_orgs(&home, false);
        assert_eq!(Orgs::title(&lists.open), "Renamed in A");
        assert_eq!(Orgs::title(&lists.other), "Chat one");
    }

    #[test]
    fn the_watcher_runs_when_the_app_switches_organizations() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        lists.rename_elsewhere("Renamed in A", 500);
        let mut last = String::new();
        sync::watch_round(&home.rt, None, &mut last)
            .unwrap()
            .unwrap();
        assert_eq!(Orgs::title(&lists.open), "Chat one");
        assert!(
            sync::watch_round(&home.rt, None, &mut last)
                .unwrap()
                .is_none()
        );

        // No list changes, the account stays the same: only the open organization differs.
        let before = sync::fingerprint(&home.rt).unwrap();
        switch_to(&mut home, "org-c", "org-other");
        assert_ne!(sync::fingerprint(&home.rt).unwrap(), before);
        assert!(
            sync::watch_round(&home.rt, None, &mut last)
                .unwrap()
                .is_some()
        );
        assert_eq!(Orgs::title(&lists.open), "Renamed in A");
    }

    /// A process table that counts how often it is read whole, and how often it is asked
    /// about one process.
    struct Counted {
        processes: std::sync::Mutex<Vec<chatkeep::cursor::process::ProcessInfo>>,
        whole: std::sync::atomic::AtomicUsize,
        single: std::sync::atomic::AtomicUsize,
    }

    impl chatkeep::cursor::process::ProcessSource for Counted {
        fn processes(&self) -> anyhow::Result<Vec<chatkeep::cursor::process::ProcessInfo>> {
            self.whole.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(self.processes.lock().unwrap().clone())
        }

        fn alive(&self, pid: u32) -> anyhow::Result<bool> {
            self.single
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(self
                .processes
                .lock()
                .unwrap()
                .iter()
                .any(|process| process.pid == pid))
        }
    }

    #[test]
    fn while_changes_wait_the_watcher_looks_at_the_app_alone_every_second() {
        use std::sync::atomic::Ordering;
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        let table = std::sync::Arc::new(Counted {
            processes: std::sync::Mutex::new(vec![process(7, DESKTOP_APP)]),
            whole: Default::default(),
            single: Default::default(),
        });
        home.rt.processes = table.clone();
        let usual = Duration::from_secs(5);
        let mut watcher = sync::Watcher::default();

        // Nothing waits: one sleep of the whole pause, and no look at anything.
        watcher.round(&home.rt, None).unwrap();
        assert!(!watcher.waiting());
        let mut naps = Vec::new();
        watcher.idle(&home.rt, usual, |nap| naps.push(nap));
        assert_eq!(naps, [usual]);
        assert_eq!(table.single.load(Ordering::SeqCst), 0);

        // A change waits for the open organization.
        lists.rename_elsewhere("Renamed in A", 500);
        watcher.round(&home.rt, None).unwrap().unwrap();
        assert_eq!(Orgs::title(&lists.open), "Chat one");
        assert!(watcher.waiting());

        // The pause is as long as ever, in sleeps of a second, with a look at the app after
        // each: one question about one process. The process table is not read, and no chat
        // list is: the entry files are not even opened.
        let whole = table.whole.load(Ordering::SeqCst);
        let lists_dir = home.rt.layout.desktop_sessions_dir().unwrap();
        let hidden = home.root.join("hidden");
        fs::rename(&lists_dir, &hidden).unwrap();
        let mut naps = Vec::new();
        watcher.idle(&home.rt, usual, |nap| naps.push(nap));
        fs::rename(&hidden, &lists_dir).unwrap();
        assert_eq!(naps, [Duration::from_secs(1); 5]);
        assert_eq!(table.single.load(Ordering::SeqCst), 5);
        assert_eq!(table.whole.load(Ordering::SeqCst), whole);
        // A round that finds nothing new changes none of that.
        assert!(watcher.round(&home.rt, None).unwrap().is_none());
        assert!(watcher.waiting());

        // The app switches organization during the pause: the pause ends after that second.
        let mut naps = Vec::new();
        watcher.idle(&home.rt, usual, |nap| {
            naps.push(nap);
            if naps.len() == 2 {
                let mut lines = vec![Home::earlier_run()];
                for (at, organization) in [(1, "org-c"), (90, "org-other")] {
                    lines.extend(
                        home.load_lines(C, organization)
                            .into_iter()
                            .map(|line| (APP_START + at, line)),
                    );
                }
                home.app_log("main.log", &lines);
            }
        });
        assert_eq!(naps.len(), 2);
        watcher.round(&home.rt, None).unwrap().unwrap();
        assert_eq!(Orgs::title(&lists.open), "Renamed in A");

        // A change waits again, now for org-other, and the app quits: the pause ends at once.
        lists.rename_elsewhere("Renamed again", 600);
        watcher.round(&home.rt, None).unwrap().unwrap();
        assert!(watcher.waiting());
        table.processes.lock().unwrap().clear();
        let mut naps = Vec::new();
        watcher.idle(&home.rt, usual, |nap| naps.push(nap));
        assert_eq!(naps, [Duration::from_secs(1)]);
        watcher.round(&home.rt, None).unwrap().unwrap();
        assert_eq!(Orgs::title(&lists.other), "Renamed again");
        assert!(!watcher.waiting());
    }

    #[test]
    fn a_decision_says_what_a_removal_really_waits_for() {
        let mut home = Home::new();
        let lists = orgs(&home);
        switch_to(&mut home, "org-other", "org-c");
        // The app saved the chat's entry in the organization it left: it still holds it.
        touch(&Orgs::chat(&lists.other), (SWITCH + 300) as u64);
        fs::remove_file(Orgs::chat(&lists.elsewhere)).unwrap();
        let report = sync::decide(
            &home.rt,
            "orgs",
            &[(THIRD.to_string(), sync::Choice::Remove)],
        )
        .unwrap();
        assert!(Orgs::chat(&lists.open).exists());
        assert!(Orgs::chat(&lists.other).exists());
        // One chat, two reasons: the open organization, and the chat the app kept.
        assert!(
            says(
                &report,
                "1 removal waits for the organization the desktop app is open with; quit the app or switch it to another organization and decide again"
            ),
            "{:?}",
            report.warnings
        );
        assert!(
            says(
                &report,
                "1 removal waits: the desktop app still holds that chat from an organization it left, and would write its own copy back; quit the app, or switch it back to that organization and away again, and decide again"
            ),
            "{:?}",
            report.warnings
        );
        assert!(
            !says(&report, "for the account the desktop app is open with"),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn a_decision_about_a_task_names_the_organization_when_it_is_known() {
        let mut home = Home::new();
        let lists = orgs(&home);
        let one = [task("mail", "0 12 * * *", None)];
        for dir in [&lists.open, &lists.other, &lists.elsewhere] {
            write_tasks(dir, &one, 100);
        }
        sync_orgs(&home, false);
        home.app_open_with(C, "org-c");
        write_tasks(&lists.elsewhere, &[], 200);
        let report = sync::decide(
            &home.rt,
            "orgs",
            &[("task:mail".to_string(), sync::Choice::Remove)],
        )
        .unwrap();
        // The organization that is not open lets go of the task; the open one waits.
        assert!(task_ids(&lists.other).is_empty());
        assert_eq!(task_ids(&lists.open), ["mail"]);
        assert!(
            says(
                &report,
                "1 removal of a scheduled task waits for the organization the desktop app is open with; quit the app or switch it to another organization and decide again"
            ),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn what_waits_for_the_app_is_said_next_to_what_waits_for_a_decision() {
        let mut home = Home::new();
        let lists = orgs(&home);
        home.app_open_with(C, "org-c");
        lists.rename_elsewhere("Renamed in A", 500);
        sync_orgs(&home, false);
        let command = Cli::parse_from(["chatkeep", "claude", "sync", "pending", "orgs"])
            .command
            .unwrap();
        let text = match chatkeep::claude_cmd::perform(&home.rt, command).unwrap() {
            chatkeep::cli::Outcome::Text { text, .. } => text,
            _ => panic!("sync pending answers with text"),
        };
        assert!(
            text.contains(&format!(
                "orgs: 1 change waits until the Claude app is quit or switched to another organization ({C}/org-c)."
            )),
            "{text}"
        );
        assert!(text.contains("nothing waits for a decision"), "{text}");
    }
}

const MOVED_ON: &str = "dddddddd-4444-4444-8444-444444444444";

/// Move chat one in `file` on to Claude Code session MOVED_ON, the way the app does when a
/// resumed chat starts a new session: the old one goes to `priorCliSessionIds`.
fn move_on(home: &Home, file: &Path, at: u64) {
    home.session(&home.root.join("app"), MOVED_ON);
    let mut json: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
    json["cliSessionId"] = json!(MOVED_ON);
    json["priorCliSessionIds"] = json!([SESSION]);
    json["isArchived"] = json!(true);
    fs::write(file, json.to_string()).unwrap();
    touch(file, at);
}

#[test]
fn a_chat_that_moved_on_to_a_new_session_is_the_same_chat_not_a_deleted_one() {
    let home = Home::new();
    let (a_one, ..) = two_accounts(&home);
    run(&home, false);
    let b_one = home
        .rt
        .layout
        .desktop_sessions_dir()
        .unwrap()
        .join(B)
        .join("org-b")
        .join("local_one.json");
    assert!(b_one.exists());
    move_on(&home, &a_one, 200);

    let report = run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    assert!(
        !report
            .warnings
            .iter()
            .any(|line| line.contains("deleted in one account")),
        "{:?}",
        report.warnings
    );
    // B's own entry follows: the new session and the archive, and no second copy.
    let entries = home.desktop_entries(B, "org-b");
    let ones: Vec<&Value> = entries
        .iter()
        .filter(|entry| entry["title"] == json!("Chat one"))
        .collect();
    assert_eq!(ones.len(), 1, "{entries:?}");
    assert_eq!(ones[0]["cliSessionId"], json!(MOVED_ON));
    assert_eq!(ones[0]["isArchived"], json!(true));
    assert!(b_one.exists());
    assert!(run(&home, false).applied.is_empty());
}

#[test]
fn an_entry_left_on_the_old_session_next_to_the_new_one_goes_without_a_question() {
    let home = Home::new();
    let (a_one, ..) = two_accounts(&home);
    run(&home, false);
    move_on(&home, &a_one, 200);
    // What an older chatkeep did: B got the new session as a second entry, and kept the old
    // one, not archived, under the old id.
    let copy = home.desktop_entry(B, "org-b", "copy", MOVED_ON, &home.root.join("app"));
    let mut json: Value = serde_json::from_str(&fs::read_to_string(&a_one).unwrap()).unwrap();
    json["sessionId"] = json!("local_copy");
    fs::write(&copy, json.to_string()).unwrap();
    touch(&copy, 200);

    let report = run(&home, false);
    assert!(pending(&home).is_empty(), "{:?}", pending(&home));
    let entries = home.desktop_entries(B, "org-b");
    let ones: Vec<&Value> = entries
        .iter()
        .filter(|entry| entry["title"] == json!("Chat one"))
        .collect();
    assert_eq!(ones.len(), 1, "{entries:?} {:?}", report.applied);
    assert_eq!(ones[0]["cliSessionId"], json!(MOVED_ON));
    assert_eq!(ones[0]["isArchived"], json!(true));
    // A still lists it once, untouched, and the old transcript stays.
    assert_eq!(
        titles(&home, A, "org-a")
            .iter()
            .filter(|(_, title)| title == "Chat one")
            .count(),
        1
    );
    assert!(
        home.session_ids(&home.root.join("app"))
            .contains(&SESSION.to_string())
    );
    assert!(run(&home, false).applied.is_empty());
}
