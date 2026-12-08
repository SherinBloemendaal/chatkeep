//! Names for desktop app accounts, changing sync profiles one account at a time, the account
//! doctor, and pruning the caches of accounts not in use, on a fake home.

mod common;

use chatkeep::claude::identity::{self, Seen};
use chatkeep::claude::{accounts, doctor, sync};
use chatkeep::cli::{Cli, Tools, dispatch_with};
use chatkeep::ui::Theme;
use clap::Parser;
use common::claude_home::*;
use serde_json::json;
use std::fs;

const A: &str = "aaaaaaaa-1111-4111-8111-111111111111";
const B: &str = "bbbbbbbb-2222-4222-8222-222222222222";
const C: &str = "cccccccc-3333-4333-8333-333333333333";

fn cli(home: &Home, args: &[&str]) -> anyhow::Result<()> {
    let tools = Tools::new(None, Some(home.rt.clone()));
    let argv = std::iter::once("chatkeep").chain(args.iter().copied());
    dispatch_with(Cli::parse_from(argv), &tools)
}

fn error(result: anyhow::Result<()>) -> String {
    format!("{:#}", result.unwrap_err())
}

/// Accounts A, B and C, one organization each, each listing one chat.
fn three_accounts(home: &Home) {
    let app = home.folder("app");
    home.session(&app, SESSION);
    home.desktop_entry(A, "org-a", "one", SESSION, &app);
    home.desktop_entry(B, "org-b", "two", SESSION, &app);
    home.desktop_entry(C, "org-c", "three", SESSION, &app);
    home.signed_in(B);
}

fn profile_accounts(home: &Home, name: &str) -> Vec<String> {
    sync::load(&home.rt.layout.chatkeep_home).unwrap().profiles[name]
        .accounts
        .clone()
}

#[test]
fn accounts_go_by_their_name_or_e_mail_address() {
    let home = Home::new();
    three_accounts(&home);
    home.config(json!({"oauthAccount": {"accountUuid": B, "emailAddress": "me@home.test"}}));
    cli(&home, &["claude", "accounts", "name", "aaaa", "Work"]).unwrap();

    let shown = accounts::render(&home.rt, Theme::plain()).unwrap();
    assert!(shown.contains("Work"), "{shown}");
    assert!(shown.contains("me@home.test"), "{shown}");

    // The address stays known once the login that showed it is gone.
    home.config(json!({}));
    cli(
        &home,
        &["claude", "sync", "set", "pair", "work", "ME@home.test"],
    )
    .unwrap();
    assert_eq!(
        profile_accounts(&home, "pair"),
        vec![format!("{A}/org-a"), format!("{B}/org-b")]
    );

    // A name is unique and can be taken away again.
    assert!(
        error(cli(&home, &["claude", "accounts", "name", "cccc", "work"]))
            .contains("already named")
    );
    cli(&home, &["claude", "accounts", "name", "Work", "--clear"]).unwrap();
    let book = identity::load(&home.rt.layout.chatkeep_home).unwrap();
    assert_eq!(book.name(A), None);
    assert_eq!(book.email(B), Some("me@home.test"));
    assert!(
        error(cli(&home, &["claude", "accounts", "name", "zzzz", "x"])).contains("no account zzzz")
    );
}

#[test]
fn a_profile_takes_and_gives_up_one_account_at_a_time() {
    let home = Home::new();
    three_accounts(&home);
    cli(&home, &["claude", "sync", "set", "work", "aaaa", "bbbb"]).unwrap();
    let mut config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    let history = std::collections::BTreeSet::from(["chat".to_string()]);
    let profile = config.profiles.get_mut("work").unwrap();
    for label in profile.accounts.clone() {
        profile.known.insert(label, history.clone());
    }
    sync::save(&home.rt.layout.chatkeep_home, &config).unwrap();

    cli(&home, &["claude", "sync", "add", "work", "cccc"]).unwrap();
    assert_eq!(profile_accounts(&home, "work").len(), 3);
    assert!(
        error(cli(&home, &["claude", "sync", "add", "work", "cccc"]))
            .contains("already has every account")
    );
    assert!(
        error(cli(&home, &["claude", "sync", "add", "nope", "cccc"]))
            .contains("no sync profile named nope")
    );

    cli(&home, &["claude", "sync", "rm", "work", "bbbb"]).unwrap();
    assert_eq!(
        profile_accounts(&home, "work"),
        vec![format!("{A}/org-a"), format!("{C}/org-c")]
    );
    // What the profile remembers about an account that stays is kept.
    let config = sync::load(&home.rt.layout.chatkeep_home).unwrap();
    assert_eq!(
        config.profiles["work"].known.get(&format!("{A}/org-a")),
        Some(&history)
    );
    assert!(
        !config.profiles["work"]
            .known
            .contains_key(&format!("{B}/org-b"))
    );

    assert!(
        error(cli(&home, &["claude", "sync", "rm", "work", "bbbb"]))
            .contains("has no account bbbb")
    );
    assert!(
        error(cli(&home, &["claude", "sync", "rm", "work", "aaaa"]))
            .contains("fewer than two accounts")
    );

    // An account that left this machine can still be taken out by its label.
    cli(&home, &["claude", "sync", "add", "work", "bbbb"]).unwrap();
    fs::remove_dir_all(home.rt.layout.desktop_sessions_dir().unwrap().join(C)).unwrap();
    cli(&home, &["claude", "sync", "rm", "work", "cccc"]).unwrap();
    assert_eq!(profile_accounts(&home, "work").len(), 2);

    // Without accounts, rm still removes the whole profile.
    cli(&home, &["claude", "sync", "rm", "work"]).unwrap();
    assert!(
        sync::load(&home.rt.layout.chatkeep_home)
            .unwrap()
            .profiles
            .is_empty()
    );
}

#[test]
fn without_accounts_and_without_a_terminal_set_and_add_explain_themselves() {
    let home = Home::new();
    three_accounts(&home);
    let err = error(cli(&home, &["claude", "sync", "set", "work"]));
    assert!(err.contains("needs the accounts"), "{err}");
    cli(&home, &["claude", "sync", "set", "work", "aaaa", "bbbb"]).unwrap();
    let err = error(cli(&home, &["claude", "sync", "add", "work"]));
    assert!(err.contains("needs the accounts"), "{err}");
    let err = error(cli(&home, &["claude", "accounts", "name"]));
    assert!(err.contains("needs the account to name"), "{err}");
}

#[test]
fn picker_rows_say_who_an_account_is_on_one_row() {
    let home = Home::new();
    three_accounts(&home);
    identity::set_name(&home.rt, A, Some("Work")).unwrap();
    let listings = accounts::listings(&home.rt.layout).unwrap();
    let refs: Vec<&accounts::Listing> = listings.iter().collect();
    let book = identity::load(&home.rt.layout.chatkeep_home).unwrap();
    let rows = accounts::picker_rows(&book, &refs, 80);
    assert!(rows[0].starts_with("Work"), "{rows:?}");
    assert!(
        rows[0].contains("1 chat") && rows[0].contains("Chat one"),
        "{rows:?}"
    );
    assert!(rows[1].starts_with("bbbbbbbb (signed in)"), "{rows:?}");
    for width in [80, 50, 20] {
        for row in accounts::picker_rows(&book, &refs, width) {
            assert!(row.len() <= width - 6, "{width}: {row}");
        }
    }
}

#[test]
fn the_doctor_tells_apart_the_app_the_session_and_the_last_login() {
    let mut home = Home::new();
    three_accounts(&home);
    home.config(json!({
        "oauthAccount": {"accountUuid": A, "emailAddress": "old@work.test", "organizationUuid": "org-a", "organizationName": "Old"},
        "groveConfigCache": {A: {}, C: {}},
    }));
    home.rt.session_account = Some(Seen {
        account: C.to_string(),
        organization: Some("org-c".to_string()),
        email: Some("me@new.test".to_string()),
        ..Seen::default()
    });
    let checkup = doctor::checkup(&home.rt, None).unwrap();
    assert_eq!(checkup.desktop.as_deref(), Some(B));
    assert_eq!(checkup.desktop_organizations, vec!["org-b".to_string()]);
    assert_eq!(checkup.stale, 0, "A, B and C are all in use");
    let book = identity::book(&home.rt).unwrap();
    let shown = doctor::render(Theme::plain(), &checkup, &book);
    assert!(
        shown.contains("This session runs as me@new.test"),
        "{shown}"
    );
    assert!(shown.contains("Start a new session"), "{shown}");
    assert!(shown.contains("old@work.test"), "{shown}");
    assert!(
        shown.contains("does not decide which account they use"),
        "{shown}"
    );
    assert!(shown.contains("No claude command on PATH"), "{shown}");

    // Once the session and the app agree, only the old login is left to explain.
    home.rt.session_account = None;
    let checkup = doctor::checkup(&home.rt, Some(home.root.join("bin/claude"))).unwrap();
    assert_eq!(checkup.stale, 1);
    let shown = doctor::render(Theme::plain(), &checkup, &book);
    assert!(!shown.contains("Start a new session"), "{shown}");
    assert!(
        shown.contains("Desktop sessions use the account"),
        "{shown}"
    );
    assert!(shown.contains("chatkeep claude accounts prune"), "{shown}");
}

#[test]
fn prune_drops_only_the_caches_of_accounts_not_in_use() {
    let home = Home::new();
    three_accounts(&home);
    let before = json!({
        "oauthAccount": {"accountUuid": A, "organizationUuid": "org-a"},
        "groveConfigCache": {A: {"on": true}, C: {"on": true}},
        "passesEligibilityCache": {"org-a": {}, "org-b": {}, "org-c": {}},
        "metricsStatusCacheByPrincipal": {format!("acct:{B}/org-b"): {}, format!("acct:{C}/org-c"): {}},
        "clientDataCacheSlots": {"one": {"org": "org-c"}, "two": {"org": "org-b"}},
        "projects": {"/somewhere": {"allowedTools": []}},
    });
    home.config(before.clone());

    cli(&home, &["claude", "accounts", "prune", "-n"]).unwrap();
    assert_eq!(home.read_config(), before);

    cli(&home, &["claude", "accounts", "prune", "-y"]).unwrap();
    assert_eq!(
        home.read_config(),
        json!({
            "oauthAccount": {"accountUuid": A, "organizationUuid": "org-a"},
            "groveConfigCache": {A: {"on": true}},
            "passesEligibilityCache": {"org-a": {}, "org-b": {}},
            "metricsStatusCacheByPrincipal": {format!("acct:{B}/org-b"): {}},
            "clientDataCacheSlots": {"two": {"org": "org-b"}},
            "projects": {"/somewhere": {"allowedTools": []}},
        })
    );
    let backups: Vec<_> = fs::read_dir(home.rt.layout.backup_root())
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("claude-json-")
        })
        .collect();
    assert_eq!(backups.len(), 1);
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(backups[0].path()).unwrap()).unwrap();
    assert_eq!(saved, before);

    // A second run finds nothing left.
    cli(&home, &["claude", "accounts", "prune", "-y"]).unwrap();
    assert!(doctor::plan_prune(&home.rt).unwrap().stale.is_empty());
}

#[test]
fn prune_keeps_everything_when_no_account_is_known_to_be_in_use() {
    let home = Home::new();
    home.config(json!({"groveConfigCache": {A: {}}}));
    let err = error(cli(&home, &["claude", "accounts", "prune", "-y"]));
    assert!(
        err.contains("cannot tell which Claude account is in use"),
        "{err}"
    );
    assert_eq!(home.read_config(), json!({"groveConfigCache": {A: {}}}));
}

const ORG_WORK: &str = "697ca3f8-0000-4000-8000-000000000001";
const ORG_HOME: &str = "3ab1ac9b-0000-4000-8000-000000000002";

fn answer(home: &Home, args: &[&str]) -> serde_json::Value {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let tools = Tools::new(None, Some(home.rt.clone()));
    let response = chatkeep::json::respond(&args, || Ok(tools));
    assert_eq!(response.code, 0, "{:#}", response.body);
    response.body["results"][0]["data"].clone()
}

/// Account A with two organizations, used only in the desktop app: no login names it.
fn app_only_account(home: &Home) {
    let app = home.folder("app");
    home.session(&app, SESSION);
    home.desktop_entry(A, ORG_WORK, "one", SESSION, &app);
    home.desktop_entry(A, ORG_HOME, "two", SESSION, &app);
    home.signed_in(A);
}

#[test]
fn an_account_used_only_in_the_desktop_app_gets_its_names_from_the_apps_storage() {
    let home = Home::new();
    app_only_account(&home);
    let before = answer(&home, &["claude", "accounts", "ls", "--json"]);
    assert_eq!(before["accounts"][0]["label"], "aaaaaaaa");
    assert_eq!(before["accounts"][0]["email"], json!(null));

    let stored = common::app_storage::account(
        A,
        "me@work.test",
        "Sam Example",
        &[(ORG_WORK, "Work Org"), (ORG_HOME, "Home")],
    );
    let log = common::app_storage::put_log(&home, "000003.log", &[stored]);

    let named = |data: &serde_json::Value| {
        let accounts = data["accounts"].as_array().unwrap();
        assert_eq!(accounts.len(), 2);
        for account in accounts {
            assert_eq!(account["label"], "me@work.test");
            assert_eq!(account["email"], "me@work.test");
            assert_eq!(account["full_name"], "Sam Example");
            assert_eq!(account["name"], json!(null));
        }
        let names: Vec<(&str, &str)> = accounts
            .iter()
            .map(|account| {
                (
                    account["organization"].as_str().unwrap(),
                    account["organization_name"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(names, vec![(ORG_HOME, "Home"), (ORG_WORK, "Work Org")]);
    };
    named(&answer(&home, &["claude", "accounts", "ls", "--json"]));

    // The same file with other content, at the same size and time: a second look that read
    // it again would find no account in it.
    let length = fs::metadata(&log).unwrap().len() as usize;
    let modified = fs::metadata(&log).unwrap().modified().unwrap();
    let record = identity::app::record_path(&home.rt.layout.chatkeep_home);
    let recorded = fs::read(&record).unwrap();
    fs::write(&log, vec![0u8; length]).unwrap();
    fs::File::options()
        .write(true)
        .open(&log)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(identity::app::open_account(&home.rt.layout, true).len(), 1);
    assert_eq!(fs::read(&record).unwrap(), recorded);
    named(&answer(&home, &["claude", "accounts", "ls", "--json"]));

    // The names stay once the app has switched account and emptied its storage.
    fs::remove_file(&log).unwrap();
    assert!(identity::app::open_account(&home.rt.layout, true).is_empty());
    named(&answer(&home, &["claude", "accounts", "ls", "--json"]));
    let book = identity::load(&home.rt.layout.chatkeep_home).unwrap();
    assert_eq!(book.full_name(A), Some("Sam Example"));
    assert_eq!(book.organization_name(ORG_WORK), Some("Work Org"));

    // Wherever one account shows with several organizations, they go by name.
    let profiles = answer(&home, &["claude", "sync", "profiles", "--json"]);
    assert_eq!(profiles["profiles"], json!([]));
    let rows = accounts::picker_rows(
        &book,
        &accounts::listings(&home.rt.layout)
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        120,
    );
    assert!(
        rows[0].contains("me@work.test") && rows[0].contains("Home"),
        "{rows:?}"
    );
    assert!(rows[1].contains("Work Org"), "{rows:?}");
    assert!(!rows.concat().contains("org 697ca3f8"), "{rows:?}");
}

#[test]
fn a_dry_run_shows_the_names_from_the_apps_storage_and_saves_nothing() {
    let mut home = Home::new();
    app_only_account(&home);
    common::app_storage::put_log(
        &home,
        "000003.log",
        &[common::app_storage::account(
            A,
            "me@work.test",
            "Sam Example",
            &[],
        )],
    );
    home.rt.dry_run = true;
    let book = identity::book(&home.rt).unwrap();
    assert_eq!(book.label(A), "me@work.test");
    let chatkeep_home = &home.rt.layout.chatkeep_home;
    assert!(!identity::book_path(chatkeep_home).exists());
    assert!(!identity::app::record_path(chatkeep_home).exists());

    home.rt.dry_run = false;
    assert_eq!(
        identity::book_unsaved(&home.rt).unwrap().label(A),
        "me@work.test"
    );
    assert!(!identity::book_path(chatkeep_home).exists());
    assert!(!identity::app::record_path(chatkeep_home).exists());
}

#[test]
fn the_doctor_shows_what_the_apps_storage_says() {
    let home = Home::new();
    app_only_account(&home);
    let checkup = doctor::checkup(&home.rt, None).unwrap();
    let book = identity::book(&home.rt).unwrap();
    let shown = doctor::render(Theme::plain(), &checkup, &book);
    assert!(
        shown.contains("no account in the desktop app's storage"),
        "{shown}"
    );

    common::app_storage::put_log(
        &home,
        "000003.log",
        &[
            common::app_storage::account(
                A,
                "me@work.test",
                "Sam Example",
                &[(ORG_WORK, "Work Org")],
            ),
            common::app_storage::account(B, "me@home.test", "Sam", &[]),
        ],
    );
    let checkup = doctor::checkup(&home.rt, None).unwrap();
    assert_eq!(
        checkup
            .app_storage
            .iter()
            .map(|seen| seen.account.as_str())
            .collect::<Vec<_>>(),
        vec![A, B]
    );
    let book = identity::book(&home.rt).unwrap();
    let shown = doctor::render(Theme::plain(), &checkup, &book);
    assert!(shown.contains("app storage"), "{shown}");
    assert!(
        shown.contains("me@work.test (aaaaaaaa), org Work Org (697ca3f8)"),
        "{shown}"
    );
    assert!(shown.contains("me@home.test (bbbbbbbb)"), "{shown}");
    // The app's own line names its organizations too.
    assert!(
        shown.contains("Home") || shown.contains("3ab1ac9b"),
        "{shown}"
    );

    let data = answer(&home, &["claude", "accounts", "doctor", "--json"]);
    assert_eq!(
        data["app_storage"],
        json!([
            {
                "account": A,
                "label": "me@work.test",
                "email": "me@work.test",
                "full_name": "Sam Example",
                "organizations": [{"id": ORG_WORK, "name": "Work Org"}],
            },
            {
                "account": B,
                "label": "me@home.test",
                "email": "me@home.test",
                "full_name": "Sam",
                "organizations": [],
            },
        ])
    );
    assert_eq!(data["desktop"]["full_name"], "Sam Example");
    assert_eq!(
        data["desktop"]["organization_names"],
        json!([null, "Work Org"])
    );

    // An account that is only left over in the app's storage is not in use: its caches go.
    home.config(json!({"groveConfigCache": {A: {}, B: {}}}));
    assert_eq!(doctor::plan_prune(&home.rt).unwrap().stale.len(), 1);
}
