//! Connectors and plugins across desktop app accounts, on a fake home: fake chat records and
//! plugin caches, and a fake `claude` command that writes down how it was called.

#![cfg(unix)]

mod common;

use chatkeep::claude::connectors::args::{ConnectorLocalArgs, PluginFrom, Transport};
use chatkeep::claude::connectors::todo::{self, Action, Kind};
use chatkeep::claude::connectors::tool::{BIN_ENV, ClaudeCli};
use chatkeep::claude::connectors::{plugins, servers};
use chatkeep::claude::identity;
use chatkeep::cli::{Cli, Tools, WriteFlags, dispatch_with};
use chatkeep::json;
use clap::Parser;
use common::claude_home::Home;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

const A: &str = "aaaaaaaa-1111-4111-8111-111111111111";
const B: &str = "bbbbbbbb-2222-4222-8222-222222222222";
const C: &str = "cccccccc-3333-4333-8333-333333333333";
const PLANE: &str = "https://mcp.plane.so/http/mcp";
const STAFF: &str = "https://staff-mcp.example.test/mcp";
const SECRET: &str = "https://hooks.example.test/mcp?token=s3cr3t-value";
const UPSTREAM: &str = "https://github.com/anthropics/knowledge-work-plugins";

/// A `claude` that appends its arguments to `calls.log` in the data folder it is pointed at
/// and changes the settings there the way the real one does. A file named `fail` makes it
/// refuse; one named `lie` makes it report success without doing anything.
const FAKE: &str = r#"#!/bin/sh
dir="$CLAUDE_CONFIG_DIR"
mkdir -p "$dir/plugins"
printf '%s\n' "$*" >> "$dir/calls.log"
if [ -f "$dir/fail" ]; then
  echo "refused: $*" >&2
  exit 1
fi
[ -f "$dir/lie" ] && exit 0
case "$1 $2" in
  "mcp add")
    printf '{"mcpServers":{"%s":{"type":"%s","url":"%s"}}}' "$8" "$4" "$9" > "$dir/.claude.json" ;;
  "mcp remove")
    printf '{}' > "$dir/.claude.json" ;;
  "plugin install")
    case "$4" in
      /*) market=chatkeep-local; printf '{"chatkeep-local":{}}' > "$dir/plugins/known_marketplaces.json" ;;
      *) market=knowledge-work-plugins ;;
    esac
    printf '{"version":2,"plugins":{"%s@%s":[{"scope":"user","version":"1.0.0"}]}}' "$8" "$market" \
      > "$dir/plugins/installed_plugins.json" ;;
  "plugin uninstall")
    printf '{"version":2,"plugins":{}}' > "$dir/plugins/installed_plugins.json" ;;
  "plugin marketplace")
    printf '{}' > "$dir/plugins/known_marketplaces.json" ;;
esac
exit 0
"#;

/// The fake `claude`, written once and named in `CHATKEEP_CLAUDE_BIN`, so a command that
/// looks the command up itself finds it and never the real one.
fn fake_claude() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let dir = tempfile::tempdir().unwrap().keep();
        let bin = dir.join("claude");
        fs::write(&bin, FAKE).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        // Set before any test starts a child process; every test asks for it first.
        unsafe { std::env::set_var(BIN_ENV, &bin) };
        bin
    })
    .clone()
}

struct Fixture {
    home: Home,
    cli: ClaudeCli,
}

impl Fixture {
    /// A home whose `.claude.json` sits in the data folder, as `CLAUDE_CONFIG_DIR` puts it.
    fn new() -> Self {
        let bin = fake_claude();
        let mut home = Home::new();
        home.rt.layout.config_file = home.rt.layout.config_dir.join(".claude.json");
        fs::create_dir_all(&home.rt.layout.config_dir).unwrap();
        let cli = ClaudeCli::at(bin, &home.rt.layout);
        Self { home, cli }
    }

    fn app(&self) -> PathBuf {
        self.home.rt.layout.desktop_dir.clone().unwrap()
    }

    fn data(&self) -> &Path {
        &self.home.rt.layout.config_dir
    }

    /// A chat record of `account`, written `age_minutes` ago, with the connectors it holds.
    fn record(&self, account: &str, org: &str, name: &str, age_minutes: u64, connectors: Value) {
        let dir = self
            .app()
            .join("claude-code-sessions")
            .join(account)
            .join(org);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("local_{name}.json"));
        let at = SystemTime::now() - Duration::from_secs(age_minutes * 60);
        let millis = at
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let mut body = json!({"sessionId": format!("local_{name}"), "lastActivityAt": millis});
        if !connectors.is_null() {
            body["remoteMcpServersConfig"] = connectors;
        }
        fs::write(&file, body.to_string()).unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(at)
            .unwrap();
    }

    fn local_servers(&self, servers: Value) {
        fs::write(
            &self.home.rt.layout.config_file,
            json!({"numStartups": 3, "mcpServers": servers}).to_string(),
        )
        .unwrap();
    }

    /// The plugin sync manifest of an account, with a cached copy of every plugin in `cached`.
    fn account_plugins(&self, account: &str, org: &str, plugins: Value, cached: &[(&str, &str)]) {
        let rpm = self
            .app()
            .join("local-agent-mode-sessions")
            .join(account)
            .join(org)
            .join("rpm");
        fs::create_dir_all(&rpm).unwrap();
        fs::write(
            rpm.join("manifest.json"),
            json!({"lastUpdated": 1_796_000_000_000_i64, "plugins": plugins}).to_string(),
        )
        .unwrap();
        for (id, name) in cached {
            let dir = rpm.join(id);
            fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
            fs::create_dir_all(dir.join("skills/hello")).unwrap();
            fs::write(
                dir.join(".claude-plugin/plugin.json"),
                json!({"name": name, "version": "1.4.1", "description": "Mail"}).to_string(),
            )
            .unwrap();
            fs::write(dir.join("skills/hello/SKILL.md"), "hello").unwrap();
        }
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.data().join("calls.log"))
            .map(|text| text.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    fn name(&self, account: &str, name: &str) {
        identity::set_name(&self.home.rt, account, Some(name)).unwrap();
    }

    fn servers(&self) -> servers::Overview {
        servers::Overview::load(&self.home.rt).unwrap()
    }

    fn plugins(&self) -> plugins::Overview {
        plugins::Overview::load(&self.home.rt).unwrap()
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<()> {
        let tools = Tools::new(None, Some(self.home.rt.clone()));
        let argv = std::iter::once("chatkeep").chain(args.iter().copied());
        dispatch_with(Cli::parse_from(argv), &tools)
    }

    fn json(&self, args: &[&str]) -> (Value, i32) {
        let tools = Tools::new(None, Some(self.home.rt.clone()));
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let response = json::respond(&args, || Ok(tools.clone()));
        let body = serde_json::from_str(&response.body.to_string()).unwrap();
        (body, response.code)
    }
}

fn connector(uuid: &str, name: &str, url: &str) -> Value {
    json!({"uuid": uuid, "name": name, "url": url, "tools": [{"name": "list"}]})
}

/// Work has Plane and the staff server, Home has Plane, the staff server under another name
/// and one of Anthropic's own; nothing is known about Spare. Its-a-plan and a command server
/// are local in Claude Code, a second command server in the desktop app.
fn three_accounts() -> Fixture {
    let fx = Fixture::new();
    fx.record(
        A,
        "org-a",
        "old",
        60 * 24 * 60,
        json!([connector("u-old", "Gone", "https://gone.test/mcp")]),
    );
    fx.record(
        A,
        "org-a",
        "new",
        30,
        json!([
            connector("u-a1", "Plane", PLANE),
            connector("u-a2", "Staff", STAFF)
        ]),
    );
    // A chat chatkeep copied from another account carries no connectors: it says nothing.
    fx.record(A, "org-a", "copied", 1, Value::Null);
    fx.record(
        B,
        "org-b",
        "one",
        120,
        json!([
            connector("u-b1", "Plane", PLANE),
            connector("u-b2", "Staff MCP", &format!("{STAFF}/")),
            connector("u-b3", "Staff MCP", "https://staging.example.test/mcp"),
            connector(
                "u-b4",
                "Claude Docs",
                "https://api.anthropic.com/v1/pages/mcp"
            ),
        ]),
    );
    fx.record(C, "org-c", "bare", 5, Value::Null);
    fx.local_servers(json!({
        "its-a-plan": {"type": "http", "url": "https://projects.example.test/api/mcp"},
        "whatsapp": {"type": "stdio", "command": "/bin/uv", "env": {"KEY": "ENV-SECRET"}},
    }));
    fs::write(
        fx.app().join("claude_desktop_config.json"),
        json!({"mcpServers": {"books": {"command": "/Applications/Books/bridge", "args": ["--key", "ARG-SECRET"]}}})
            .to_string(),
    )
    .unwrap();
    fx.home.signed_in(B);
    fx.name(A, "Work");
    fx.name(B, "Home");
    fx.name(C, "Spare");
    fx
}

fn row<'a>(overview: &'a servers::Overview, name: &str) -> &'a servers::Row {
    overview.find(name).unwrap()
}

fn make(connector: &str) -> ConnectorLocalArgs {
    ConnectorLocalArgs {
        flags: WriteFlags {
            dry_run: false,
            yes: true,
        },
        connector: Some(connector.to_string()),
        name: None,
        url: None,
        transport: None,
    }
}

fn error(result: anyhow::Result<impl Sized>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(err) => chatkeep::ui::error_text(chatkeep::ui::Theme::plain(), &err),
    }
}

#[test]
fn the_overview_joins_accounts_by_address_and_reads_the_newest_record() {
    let fx = three_accounts();
    let overview = fx.servers();

    let plane = row(&overview, "Plane");
    assert_eq!(plane.accounts.len(), 2);
    assert!(plane.missing_in.is_empty());
    assert!(plane.local.is_empty());
    assert_eq!(plane.url(), Some(PLANE));

    // One server under two names is one row, named as most accounts name it.
    let staff = row(&overview, STAFF);
    assert_eq!(staff.accounts.len(), 2);
    assert_eq!(staff.name, "Staff");
    // The other server called "Staff MCP" stays its own row, missing in Work.
    let other = row(&overview, "https://staging.example.test/mcp");
    assert_eq!(other.missing_in, vec![format!("{A}/org-a")]);

    // A record from before the last days of the account no longer counts.
    assert!(overview.find("Gone").is_err());
    // An account without any connector list is unknown, not "missing everything".
    assert_eq!(overview.unknown(), vec![format!("{C}/org-c")]);
    assert!(
        overview
            .rows
            .iter()
            .all(|row| !row.missing_in.contains(&format!("{C}/org-c")))
    );
    let seen = overview.evidence[&format!("{A}/org-a")].newest.unwrap();
    assert_eq!(overview.evidence[&format!("{A}/org-a")].records, 1);
    let age = SystemTime::now().duration_since(seen).unwrap();
    assert!(
        age > Duration::from_secs(29 * 60) && age < Duration::from_secs(31 * 60),
        "{age:?}"
    );

    // Anthropic's own connectors come last and cannot be made local.
    let docs = overview.rows.last().unwrap();
    assert_eq!(docs.name, "Claude Docs");
    assert!(docs.built_in && docs.missing_in.is_empty());
    assert!(docs.blocked().unwrap().contains("Anthropic"));

    // Local servers show with where they are set up.
    let plan = row(&overview, "its-a-plan");
    assert_eq!(plan.local[0].source, servers::Source::ClaudeCode);
    assert_eq!(plan.local[0].transport, "http");
    assert_eq!(row(&overview, "whatsapp").local[0].transport, "stdio");
    assert_eq!(
        row(&overview, "books").local[0].source,
        servers::Source::DesktopConfig
    );
}

#[test]
fn nothing_that_could_be_a_secret_reaches_the_output() {
    let fx = three_accounts();
    fx.record(
        A,
        "org-a",
        "newest",
        2,
        json!([connector("u-s", "Hooks", SECRET)]),
    );
    let (body, code) = fx.json(&["claude", "connectors", "ls", "--json"]);
    assert_eq!(code, 0, "{body:#}");
    let (todo, _) = fx.json(&["claude", "connectors", "todo", "--json"]);
    let text = fx.servers();
    let shown = chatkeep::claude::connectors::render::connectors(
        chatkeep::ui::Theme::plain(),
        &text,
        Some(200),
    );
    for output in [body.to_string(), todo.to_string(), shown] {
        for secret in ["s3cr3t", "ENV-SECRET", "ARG-SECRET", "/bin/uv", "bridge"] {
            assert!(!output.contains(secret), "{secret} in {output}");
        }
    }
    let hooks = body["results"][0]["data"]["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Hooks")
        .unwrap();
    assert_eq!(hooks["url"], "https://....example.test/mcp?...");
    assert_eq!(hooks["url_masked"], true);
    assert_eq!(hooks["needs_url"], true);
}

#[test]
fn a_hidden_address_is_only_made_local_when_the_user_types_it() {
    let fx = three_accounts();
    fx.record(
        A,
        "org-a",
        "newest",
        2,
        json!([connector("u-s", "Hooks", SECRET)]),
    );
    let overview = fx.servers();
    let message = error(servers::plan_make_local(&overview, &make("Hooks")));
    assert!(message.contains("partly hidden"), "{message}");
    assert!(message.contains("--url"), "{message}");
    assert!(fx.calls().is_empty());

    let mut args = make("Hooks");
    args.url = Some(SECRET.to_string());
    let plan = servers::plan_make_local(&overview, &args).unwrap();
    assert!(!plan.command.contains("s3cr3t"), "{}", plan.command);
    assert!(!format!("{:?}", plan.report).contains("s3cr3t"));
    servers::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(
        fx.calls(),
        vec![format!(
            "mcp add --transport http --scope user -- hooks {SECRET}"
        )]
    );
}

#[test]
fn a_failing_claude_is_reported_without_the_typed_address() {
    let fx = three_accounts();
    fx.record(
        A,
        "org-a",
        "newest",
        2,
        json!([connector("u-s", "Hooks", SECRET)]),
    );
    fs::write(fx.data().join("fail"), "").unwrap();
    let mut args = make("Hooks");
    args.url = Some(SECRET.to_string());
    let plan = servers::plan_make_local(&fx.servers(), &args).unwrap();
    let message = error(servers::apply(&fx.home.rt, Some(&fx.cli), &plan));
    assert!(message.contains("claude mcp add failed"), "{message}");
    assert!(message.contains("is hidden because"), "{message}");
    assert!(!message.contains("s3cr3t"), "{message}");
}

#[test]
fn making_a_connector_local_goes_through_claude_and_is_checked() {
    let fx = three_accounts();
    let overview = fx.servers();

    // A dry run shows the plan and who it reaches, and touches nothing.
    let before = fs::read_to_string(&fx.home.rt.layout.config_file).unwrap();
    let mut dry = fx.home.rt.clone();
    dry.dry_run = true;
    let plan = servers::plan_make_local(&overview, &make("plane")).unwrap();
    let report = servers::apply(&dry, None, &plan).unwrap();
    assert_eq!(
        report.applied,
        vec![format!("add Plane as local server plane (http, {PLANE})")]
    );
    assert!(
        report.warnings[0].contains("every account on this machine: Home, Spare, Work")
            && report.warnings[0].contains("3 organizations"),
        "{:?}",
        report.warnings
    );
    assert!(
        report.warnings[1].contains("Work, Home"),
        "{:?}",
        report.warnings
    );
    assert!(fx.calls().is_empty());
    assert_eq!(
        fs::read_to_string(&fx.home.rt.layout.config_file).unwrap(),
        before
    );
    assert_eq!(plan.affected, vec!["Work", "Home", "Spare"]);

    // The real run asks claude, at user scope, and reads the settings back.
    servers::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(
        fx.calls(),
        vec![format!(
            "mcp add --transport http --scope user -- plane {PLANE}"
        )]
    );
    let overview = fx.servers();
    let plane = row(&overview, "Plane");
    assert_eq!(plane.in_claude_code().unwrap().name, "plane");
    assert_eq!(plane.duplicate_in().len(), 2);
    assert!(plane.blocked().unwrap().contains("Already local as plane"));

    // A second time there is nothing to do, and claude is not asked.
    let again = servers::plan_make_local(&overview, &make("Plane")).unwrap();
    assert!(again.nothing);
    let report = servers::apply(&fx.home.rt, Some(&fx.cli), &again).unwrap();
    assert_eq!(report.skipped, vec!["Plane is local already, as plane"]);
    assert_eq!(fx.calls().len(), 1);
}

#[test]
fn a_claude_that_says_done_without_doing_it_is_not_believed() {
    let fx = three_accounts();
    fs::write(fx.data().join("lie"), "").unwrap();
    let plan = servers::plan_make_local(&fx.servers(), &make("Plane")).unwrap();
    let message = error(servers::apply(&fx.home.rt, Some(&fx.cli), &plan));
    assert!(
        message.contains("claude said it was done, but plane is not in"),
        "{message}"
    );
}

#[test]
fn names_and_transports_follow_what_claude_code_accepts() {
    let fx = three_accounts();
    fx.record(
        A,
        "org-a",
        "newest",
        2,
        json!([
            connector("u-1", "Tracker Feed", "https://api.example.test/sse"),
            connector("u-2", "Plane", PLANE)
        ]),
    );
    let overview = fx.servers();

    // An address that ends in /sse is added as sse; the flag decides otherwise.
    let plan = servers::plan_make_local(&overview, &make("Tracker Feed")).unwrap();
    assert!(
        plan.command.contains("--transport sse") && plan.local_name == "tracker-feed",
        "{}",
        plan.command
    );
    // A name another local server has is refused, whatever its case.
    let mut args = make("Plane");
    args.name = Some("ITS-A-PLAN".to_string());
    let message = error(servers::plan_make_local(&overview, &args));
    assert!(
        message.contains("exists already") && message.contains("--name"),
        "{message}"
    );

    args.name = Some("Plane Test".to_string());
    assert!(error(servers::plan_make_local(&overview, &args)).contains("letters, digits"));
    args.name = Some("plane_2".to_string());
    args.transport = Some(Transport::Sse);
    let plan = servers::plan_make_local(&overview, &args).unwrap();
    assert_eq!(
        plan.command,
        format!("claude mcp add --transport sse --scope user -- plane_2 {PLANE}")
    );

    let message = error(servers::plan_make_local(&overview, &make("Claude Docs")));
    assert!(message.contains("cannot be made local"), "{message}");
    assert!(error(servers::plan_make_local(&overview, &make("nope"))).contains("no connector"));
    let mut args = make("Plane");
    args.url = Some("mcp.plane.so".to_string());
    assert!(error(servers::plan_make_local(&overview, &args)).contains("https://"));
}

#[test]
fn removing_a_local_server_goes_through_claude_too() {
    let fx = three_accounts();
    let overview = fx.servers();
    let plan = servers::plan_remove_local(&overview, "its-a-plan").unwrap();
    assert_eq!(plan.command, "claude mcp remove --scope user -- its-a-plan");

    let mut dry = fx.home.rt.clone();
    dry.dry_run = true;
    servers::apply(&dry, None, &plan).unwrap();
    assert!(fx.calls().is_empty());

    servers::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(fx.calls(), vec!["mcp remove --scope user -- its-a-plan"]);
    assert!(fx.servers().find("its-a-plan").is_err());

    // What the desktop app set up, or what only an account has, is not chatkeep's to remove.
    let overview = three_accounts().servers();
    let message = error(servers::plan_remove_local(&overview, "books"));
    assert!(
        message.contains("desktop app settings") && message.contains("Settings, Developer"),
        "{message}"
    );
    let message = error(servers::plan_remove_local(&overview, "Plane"));
    assert!(
        message.contains("not local") && message.contains("connectors todo"),
        "{message}"
    );
}

/// Work has Engineering from Anthropic's catalog; Home has it too, plus an uploaded Spark
/// whose copy the app cached. Nothing is known about Spare.
fn with_plugins() -> Fixture {
    let fx = three_accounts();
    let engineering = json!({
        "id": "plugin_eng", "name": "engineering", "displayName": "Engineering",
        "marketplaceName": "knowledge-work-plugins", "marketplaceKind": "anthropic_catalog",
        "upstreamRepoUrl": UPSTREAM,
    });
    // A catalog can list a plugin under an id; its own manifest then holds its name.
    let design = json!({
        "id": "plugin_design", "name": "afe29730-8d0c-470c-801a-a52a510c0510",
        "displayName": "Design", "marketplaceName": "plugin-directory",
        "marketplaceKind": "other_catalog", "upstreamRepoUrl": UPSTREAM,
    });
    let nameless = json!({
        "id": "plugin_nameless", "name": "72eeaff8-c485-497c-a74d-f1d213168605",
        "displayName": "Finance", "marketplaceName": "plugin-directory",
        "marketplaceKind": "other_catalog", "upstreamRepoUrl": UPSTREAM,
    });
    fx.account_plugins(
        A,
        "org-a",
        json!([engineering, design, nameless]),
        &[("plugin_eng", "engineering"), ("plugin_design", "design")],
    );
    fx.account_plugins(
        B,
        "org-b",
        json!([engineering, {
            "id": "plugin_spark", "name": "spark", "displayName": "Spark",
            "marketplaceName": "My Uploads", "marketplaceKind": "account_uploads",
        }, {
            "id": "plugin_lost", "name": "lost", "marketplaceName": "My Uploads",
            "marketplaceKind": "account_uploads",
        }]),
        &[("plugin_spark", "spark")],
    );
    let list = fx.app().join("plugin-list").join(B).join("org-b");
    fs::create_dir_all(&list).unwrap();
    fs::write(
        list.join("plugins.json"),
        json!({"plugins": [{"id": "spark@My Uploads", "name": "spark", "enabled": false}]})
            .to_string(),
    )
    .unwrap();
    let skills = fx
        .app()
        .join("local-agent-mode-sessions/skills-plugin/org-b")
        .join(B);
    fs::create_dir_all(&skills).unwrap();
    fs::write(
        skills.join("manifest.json"),
        json!({"skills": [
            {"name": "docs", "creatorType": "anthropic"},
            {"name": "house-style", "creatorType": "user"},
        ]})
        .to_string(),
    )
    .unwrap();
    fs::create_dir_all(fx.data().join("skills/mine")).unwrap();
    fs::write(fx.data().join("skills/mine/SKILL.md"), "x").unwrap();
    fx
}

#[test]
fn the_plugin_overview_reads_the_caches_of_every_account() {
    let fx = with_plugins();
    let overview = fx.plugins();
    let engineering = overview.find("Engineering").unwrap();
    assert_eq!(engineering.key, "engineering@knowledge-work-plugins");
    assert_eq!(engineering.accounts.len(), 2);
    assert!(engineering.missing_in.is_empty());
    assert_eq!(
        engineering.origin(),
        Some(plugins::Origin::Upstream(UPSTREAM.to_string()))
    );

    let spark = overview.find("spark").unwrap();
    assert_eq!(spark.missing_in, vec![format!("{A}/org-a")]);
    assert_eq!(spark.accounts[0].enabled, Some(false));
    assert!(matches!(spark.origin(), Some(plugins::Origin::Cached(_))));
    assert_eq!(spark.kind.as_deref(), Some("account_uploads"));

    // An uploaded plugin without a cached copy has nothing to install from.
    let lost = overview.find("lost").unwrap();
    assert!(lost.blocked().unwrap().contains("no copy on this machine"));
    assert!(
        error(plugins::plan_make_local(
            &fx.home.rt,
            &overview,
            "lost",
            None
        ))
        .contains("cannot be made local")
    );

    // A plugin a catalog lists under an id is installed under the name its manifest gives.
    let design = overview.find("Design").unwrap();
    assert_eq!(design.install_name.as_deref(), Some("design"));
    let plan = plugins::plan_make_local(&fx.home.rt, &overview, "design", None).unwrap();
    assert_eq!(
        plan.commands,
        vec![format!(
            "claude plugin install --marketplace {UPSTREAM} --scope user -- design"
        )]
    );
    // Without a copy to read the name from, there is nothing safe to ask claude for.
    assert!(
        overview
            .find("Finance")
            .unwrap()
            .blocked()
            .unwrap()
            .contains("called")
    );

    assert_eq!(overview.unknown(), vec![format!("{C}/org-c")]);
    assert_eq!(overview.local_skills, 1);
    assert_eq!(overview.skills[0].member, format!("{B}/org-b"));
    assert_eq!(overview.skills[0].total, 2);
    assert_eq!(overview.skills[0].own, vec!["house-style"]);
    // The skills folder is no account.
    assert!(
        overview
            .people
            .members
            .iter()
            .all(|member| member.account != "skills-plugin")
    );
}

#[test]
fn a_catalog_plugin_is_installed_from_its_marketplace() {
    let fx = with_plugins();
    let plan = plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "engineering", None).unwrap();
    assert_eq!(
        plan.commands,
        vec![format!(
            "claude plugin install --marketplace {UPSTREAM} --scope user -- engineering"
        )]
    );
    let mut dry = fx.home.rt.clone();
    dry.dry_run = true;
    let report = plugins::apply(&dry, None, &plan).unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("every account on this machine"))
    );
    assert!(fx.calls().is_empty());

    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(
        fx.calls(),
        vec![format!(
            "plugin install --marketplace {UPSTREAM} --scope user -- engineering"
        )]
    );
    let overview = fx.plugins();
    let local = overview.find("engineering").unwrap().local.clone().unwrap();
    assert_eq!(local.id, "engineering@knowledge-work-plugins");
    assert!(
        plugins::plan_make_local(&fx.home.rt, &overview, "engineering", None)
            .unwrap()
            .nothing
    );

    // The marketplace can refuse; the copy the app keeps is the way out, on request.
    fs::write(fx.data().join("fail"), "").unwrap();
    let design = plugins::plan_make_local(&fx.home.rt, &overview, "Design", None).unwrap();
    let message = error(plugins::apply(&fx.home.rt, Some(&fx.cli), &design));
    assert!(message.contains("--from cached"), "{message}");
    fs::remove_file(fx.data().join("fail")).unwrap();
    let cached =
        plugins::plan_make_local(&fx.home.rt, &overview, "Design", Some(PluginFrom::Cached))
            .unwrap();
    assert_eq!(
        cached.origin.as_ref().map(|origin| origin.word()),
        Some("cached")
    );
    assert!(
        cached.commands[0].contains("claude-plugins"),
        "{:?}",
        cached.commands
    );
    let message = error(plugins::plan_make_local(
        &fx.home.rt,
        &overview,
        "spark",
        Some(PluginFrom::Upstream),
    ));
    assert!(message.contains("does not know its address"), "{message}");

    let plan = plugins::plan_remove_local(&fx.home.rt, &overview, "Engineering").unwrap();
    assert_eq!(
        plan.commands,
        vec!["claude plugin uninstall --scope user -- engineering@knowledge-work-plugins"]
    );
    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert!(fx.plugins().find("engineering").unwrap().local.is_none());
    assert!(
        error(plugins::plan_remove_local(
            &fx.home.rt,
            &fx.plugins(),
            "engineering"
        ))
        .contains("not installed")
    );
}

#[test]
fn an_uploaded_plugin_is_installed_from_a_copy_chatkeep_keeps() {
    let fx = with_plugins();
    let store = plugins::store_dir(&fx.home.rt.layout);
    let plan = plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "Spark", None).unwrap();
    assert_eq!(
        plan.origin.as_ref().map(|origin| origin.word()),
        Some("cached")
    );

    // A dry run copies nothing.
    let mut dry = fx.home.rt.clone();
    dry.dry_run = true;
    plugins::apply(&dry, None, &plan).unwrap();
    assert!(!store.exists());

    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(
        fx.calls(),
        vec![format!(
            "plugin install --marketplace {} --scope user -- spark",
            store.display()
        )]
    );
    assert!(store.join("plugins/spark/skills/hello/SKILL.md").is_file());
    let marketplace: Value = serde_json::from_str(
        &fs::read_to_string(store.join(".claude-plugin/marketplace.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(marketplace["name"], "chatkeep-local");
    assert_eq!(
        marketplace["plugins"],
        json!([{"name": "spark", "source": "./plugins/spark", "description": "Mail"}])
    );
    let overview = fx.plugins();
    assert_eq!(
        overview.find("spark").unwrap().local.as_ref().unwrap().id,
        "spark@chatkeep-local"
    );

    // Removing it uninstalls it, lets claude forget the marketplace, and deletes the copy.
    let plan = plugins::plan_remove_local(&fx.home.rt, &overview, "spark@chatkeep-local").unwrap();
    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(
        fx.calls()[1..],
        [
            "plugin uninstall --scope user -- spark@chatkeep-local".to_string(),
            "plugin marketplace remove -- chatkeep-local".to_string()
        ]
    );
    assert!(!store.exists());
}

#[test]
fn a_copy_nothing_was_installed_from_does_not_stay_behind() {
    let fx = with_plugins();
    fs::write(fx.data().join("fail"), "").unwrap();
    let plan = plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "spark", None).unwrap();
    let message = error(plugins::apply(&fx.home.rt, Some(&fx.cli), &plan));
    assert!(
        message.contains("claude plugin install failed"),
        "{message}"
    );
    assert!(!plugins::store_dir(&fx.home.rt.layout).exists());
}

#[test]
fn the_to_do_list_says_what_to_change_in_claude_per_account() {
    let fx = with_plugins();
    fx.record(
        A,
        "org-a",
        "newest",
        2,
        json!([
            connector("u-a1", "Plane", PLANE),
            connector("u-s", "Hooks", SECRET),
        ]),
    );
    let servers = fx.servers();
    let plugins = fx.plugins();
    let list = todo::build(&servers.people, Some(&servers), Some(&plugins));
    let of = |label: &str| list.iter().find(|account| account.label == label).unwrap();

    // Work lacks the staff servers and Spark; the link fills in the app's own dialog.
    let work = of("Work");
    assert!(!work.signed_in);
    let staff = work
        .items
        .iter()
        .find(|item| item.name == "Staff MCP")
        .unwrap();
    assert_eq!(
        staff.url.as_deref(),
        Some("https://staging.example.test/mcp")
    );
    assert_eq!((staff.action, staff.kind), (Action::Add, Kind::Connector));
    assert_eq!(
        staff.web_url,
        "https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=Staff%20MCP&connectorUrl=https%3A%2F%2Fstaging.example.test%2Fmcp"
    );
    assert_eq!(staff.app_url, "claude://claude.ai/customize/connectors");
    assert!(staff.reason.contains("Home"), "{}", staff.reason);
    let spark = work.items.iter().find(|item| item.name == "Spark").unwrap();
    assert_eq!(spark.kind, Kind::Plugin);
    assert_eq!((spark.action, spark.name.as_str()), (Action::Add, "Spark"));
    assert!(spark.steps.contains("Upload plugin"), "{}", spark.steps);
    assert_eq!(spark.web_url, "https://claude.ai/customize/plugins");

    // Home lacks the connector with a hidden address: no link carries it.
    let home = of("Home");
    assert!(home.signed_in);
    let hooks = home.items.iter().find(|item| item.name == "Hooks").unwrap();
    assert!(hooks.url_masked);
    assert_eq!(hooks.web_url, "https://claude.ai/customize/connectors");
    assert!(!format!("{hooks:?}").contains("s3cr3t"));
    // Anthropic's own connector is never something to add.
    assert!(
        list.iter()
            .all(|account| account.items.iter().all(|item| item.name != "Claude Docs"))
    );
    // Nothing is known about Spare, so nothing is asked of it.
    assert!(of("Spare").items.is_empty());

    // Once Plane is local, the accounts that have it are told they can drop their own.
    let plan = servers::plan_make_local(&servers, &make("Plane")).unwrap();
    servers::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    let servers = fx.servers();
    let list = todo::build(&servers.people, Some(&servers), None);
    let home = list.iter().find(|account| account.label == "Home").unwrap();
    let drop = home
        .items
        .iter()
        .find(|item| item.action == Action::Remove)
        .unwrap();
    assert_eq!(drop.name, "Plane");
    assert_eq!(
        drop.web_url,
        "https://claude.ai/customize/connectors?connector=u-b1"
    );
    assert!(
        drop.reason.contains("twice") && drop.reason.contains("Chat and Cowork"),
        "{}",
        drop.reason
    );
}

#[test]
fn the_commands_ask_before_they_write() {
    let mut fx = three_accounts();
    fx.record(
        A,
        "org-a",
        "newest",
        2,
        json!([
            connector("u-s", "Hooks", SECRET),
            connector("u-a1", "Plane", PLANE)
        ]),
    );
    fx.home.rt.yes = false;
    // Without a terminal and without -y, a write stops before claude is asked.
    let message = error(fx.run(&["claude", "connectors", "make-local", "Plane"]));
    assert!(message.contains("-y"), "{message}");
    assert!(fx.calls().is_empty());

    fx.run(&["claude", "connectors", "make-local", "Plane", "-n"])
        .unwrap();
    assert!(fx.calls().is_empty());

    fx.run(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "--name",
        "plane-work",
        "-y",
    ])
    .unwrap();
    assert_eq!(
        fx.calls(),
        vec![format!(
            "mcp add --transport http --scope user -- plane-work {PLANE}"
        )]
    );
    fx.run(&["claude", "connectors", "remove-local", "plane-work", "-y"])
        .unwrap();
    assert_eq!(fx.calls()[1], "mcp remove --scope user -- plane-work");

    // Reads need neither flag; a bare `connectors` is the overview.
    for args in [
        &["claude", "connectors"][..],
        &["claude", "connectors", "list"],
        &["claude", "connectors", "todo", "--account", "work"],
        &["claude", "plugins"],
        &["claude", "plugins", "todo"],
    ] {
        fx.run(args).unwrap();
    }
    assert!(
        error(fx.run(&["claude", "connectors", "todo", "--account", "zzzz"]))
            .contains("no account zzzz")
    );

    // The history keeps the command, never an address the user typed.
    let mut args = vec![
        "claude",
        "connectors",
        "make-local",
        "Hooks",
        "--url",
        SECRET,
        "-y",
    ];
    fx.run(&args).unwrap();
    args.clear();
    let history = fs::read_to_string(fx.home.rt.layout.history_file()).unwrap();
    assert!(
        history.contains("\"claude connectors\"") && history.contains("make-local"),
        "{history}"
    );
    assert!(!history.contains("s3cr3t"), "{history}");
}

#[test]
fn every_command_answers_in_json() {
    let fx = with_plugins();
    let data = |args: &[&str]| {
        let (body, code) = fx.json(args);
        assert_eq!(code, 0, "{body:#}");
        assert_eq!(body["ok"], true);
        assert_eq!(body["results"][0]["tool"], "claude");
        (
            body["command"].as_str().unwrap().to_string(),
            body["dry_run"].clone(),
            body["results"][0]["data"].clone(),
        )
    };

    let (command, _, list) = data(&["claude", "connectors", "--json"]);
    assert_eq!(command, "claude connectors ls");
    assert_eq!(
        list["accounts"][0],
        json!({
            "account": A, "organization": "org-a", "organization_name": null,
            "member": format!("{A}/org-a"),
            "label": "Work", "name": "Work", "email": null, "full_name": null, "signed_in": false,
            "known": true, "seen_at": list["accounts"][0]["seen_at"], "records": 1,
        })
    );
    assert!(
        list["accounts"][0]["seen_at"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );
    assert_eq!(list["accounts"][2]["known"], false);
    assert_eq!(list["accounts"][2]["seen_at"], Value::Null);
    assert!(list["claude_command"].as_str().unwrap().ends_with("claude"));
    let plane = list["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Plane")
        .unwrap();
    assert_eq!(
        *plane,
        json!({
            "key": PLANE, "name": "Plane", "url": PLANE, "url_masked": false, "built_in": false,
            "accounts": [
                {"member": format!("{A}/org-a"), "name": "Plane", "uuid": "u-a1",
                 "seen_at": plane["accounts"][0]["seen_at"]},
                {"member": format!("{B}/org-b"), "name": "Plane", "uuid": "u-b1",
                 "seen_at": plane["accounts"][1]["seen_at"]},
            ],
            "missing_in": [], "duplicate_in": [], "local": [],
            "suggested_name": "plane", "can_make_local": true, "make_local_blocked": null,
            "needs_url": false, "can_remove_local": false,
            "remove_local_blocked": "Not local on this machine.",
        })
    );
    let local = list["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "its-a-plan")
        .unwrap();
    assert_eq!(
        local["local"],
        json!([{"name": "its-a-plan", "source": "claude_code", "transport": "http", "removable": true}])
    );
    assert_eq!(local["can_remove_local"], true);
    assert_eq!(local["make_local_blocked"], "Already local as its-a-plan.");

    let (command, _, list) = data(&["claude", "plugins", "ls", "--json"]);
    assert_eq!(command, "claude plugins ls");
    let spark = list["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "spark")
        .unwrap();
    assert_eq!(
        *spark,
        json!({
            "key": "spark@My Uploads", "name": "spark", "install_name": "spark", "title": "Spark",
            "marketplace": "My Uploads", "kind": "account_uploads", "upstream_url": null,
            "accounts": [{"member": format!("{B}/org-b"), "enabled": false, "cached": true}],
            "missing_in": [format!("{A}/org-a")], "local": null, "sources": ["cached"],
            "can_make_local": true, "make_local_blocked": null,
            "can_remove_local": false, "remove_local_blocked": "Not installed on this machine.",
        })
    );
    assert_eq!(
        list["skills"],
        json!({"local": 1, "accounts": [{"member": format!("{B}/org-b"), "total": 2, "own": ["house-style"]}]})
    );

    let (command, _, list) = data(&["claude", "plugins", "todo", "--account", "Work", "--json"]);
    assert_eq!(command, "claude plugins todo");
    assert_eq!(list["unknown_accounts"], json!([format!("{C}/org-c")]));
    assert_eq!(list["accounts"].as_array().unwrap().len(), 1);
    let items = list["accounts"][0]["items"].as_array().unwrap();
    assert_eq!(
        *items.iter().find(|item| item["name"] == "Spark").unwrap(),
        json!({
            "action": "add", "kind": "plugin", "name": "Spark", "url": null, "url_masked": false,
            "reason": "These accounts have it: Home.",
            "steps": "Customize, Plugins, Add plugin, Upload plugin. Upload the same file of Spark the other account got.",
            "web_url": "https://claude.ai/customize/plugins",
            "app_url": "claude://claude.ai/customize/plugins",
        })
    );

    // A write needs -n or -y, and its name.
    let (body, code) = fx.json(&["claude", "connectors", "make-local", "Plane", "--json"]);
    assert_eq!(
        (code, body["error"]["kind"].as_str()),
        (1, Some("needs_confirmation"))
    );
    let (body, _) = fx.json(&["claude", "plugins", "remove-local", "-y", "--json"]);
    assert_eq!(body["error"]["kind"], "missing_argument");
    let (body, _) = fx.json(&["claude", "connectors", "make-local", "-n", "--json"]);
    assert_eq!(body["error"]["kind"], "missing_argument");

    let (command, dry_run, plan) = data(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "-n",
        "--json",
    ]);
    assert_eq!(
        (command.as_str(), dry_run),
        ("claude connectors make-local", json!(true))
    );
    assert_eq!(plan["title"], "Make connector local");
    assert_eq!(plan["local_name"], "plane");
    assert_eq!(
        plan["command"],
        format!("claude mcp add --transport http --scope user -- plane {PLANE}")
    );
    assert_eq!(plan["affected_accounts"], json!(["Work", "Home", "Spare"]));
    assert!(plan["next_step"].as_str().unwrap().contains("/mcp"));
    assert_eq!(plan["warnings"].as_array().unwrap().len(), 2);
    assert!(fx.calls().is_empty());

    let (_, dry_run, done) = data(&[
        "claude",
        "plugins",
        "make-local",
        "engineering",
        "-y",
        "--json",
    ]);
    assert_eq!(dry_run, json!(false));
    assert_eq!(done["plugin"], "engineering");
    assert_eq!(done["source"], "upstream");
    assert_eq!(
        done["commands"],
        json!([format!(
            "claude plugin install --marketplace {UPSTREAM} --scope user -- engineering"
        )])
    );
    assert_eq!(fx.calls().len(), 1);
    let (_, _, done) = data(&[
        "claude",
        "plugins",
        "make-local",
        "Design",
        "--from",
        "cached",
        "-n",
        "--json",
    ]);
    assert_eq!(done["source"], "cached");
    let (_, _, done) = data(&[
        "claude",
        "plugins",
        "remove-local",
        "engineering",
        "-y",
        "--json",
    ]);
    assert_eq!(done["title"], "Remove local plugin");
    let (_, _, done) = data(&[
        "claude",
        "connectors",
        "remove-local",
        "its-a-plan",
        "-n",
        "--json",
    ]);
    assert_eq!(
        done["command"],
        "claude mcp remove --scope user -- its-a-plan"
    );
    assert_eq!(done["next_step"], Value::Null);
}

// ------------------------------------------------------------------ after the audit

fn two_named() -> Fixture {
    let fx = Fixture::new();
    fx.name(A, "Work");
    fx.name(B, "Home");
    fx
}

/// A `claude` of its own for one test, from a script.
fn claude_script(fx: &Fixture, script: &str) -> ClaudeCli {
    let dir = tempfile::tempdir().unwrap().keep();
    let bin = dir.join("claude");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    ClaudeCli::at(bin, &fx.home.rt.layout)
}

fn rows(fx: &Fixture) -> Vec<Value> {
    let (body, code) = fx.json(&["claude", "connectors", "ls", "--json"]);
    assert_eq!(code, 0, "{body:#}");
    body["results"][0]["data"]["connectors"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn every_token_shape_is_hidden_and_counts_as_hidden_everywhere() {
    let cases = [
        (
            "https://hooks.example.test/s/a1b2c3d4e5f6a7b8/mcp",
            "a1b2c3d4e5f6a7b8",
        ),
        (
            "https://hooks.example.test/mcp/sk_live_AbCdEfGhIjKlMnOpQrStUv",
            "sk_live",
        ),
        (
            "https://tok3nABCDEFGHIJKLMNOP12345.hooks.example.test/mcp",
            "tok3n",
        ),
        (
            "https://hooks.example.test/mcp/abc123.def456.ghi789.jkl012",
            "abc123",
        ),
        (
            "https://hooks.example.test/mcp/key%3Dabc123def456ghi789jkl0",
            "abc123",
        ),
        ("https://hooks.example.test/mcp;token=abcd1234", "abcd1234"),
        ("https://hooks.example.test/mcp/short7", "short7"),
        ("https://hooks.example.test/teamsecret/mcp", "teamsecret"),
    ];
    for (url, secret) in cases {
        let fx = two_named();
        fx.record(A, "org-a", "one", 5, json!([connector("u1", "Hooks", url)]));
        fx.record(
            B,
            "org-b",
            "one",
            5,
            json!([connector("u2", "Other", PLANE)]),
        );
        let all = rows(&fx);
        let row = all.iter().find(|row| row["name"] == "Hooks").unwrap();
        assert_eq!(row["url_masked"], true, "{url}: {row:#}");
        assert_eq!(row["needs_url"], true, "{url}");
        let (todo, _) = fx.json(&["claude", "connectors", "todo", "--json"]);
        for output in [json!(all).to_string(), todo.to_string()] {
            assert!(
                !output.to_lowercase().contains(&secret.to_lowercase()),
                "{secret} of {url} in {output}"
            );
        }
        // No link carries a hidden address into Claude.
        let hooks: Vec<&Value> = todo["results"][0]["data"]["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|account| account["items"].as_array().unwrap())
            .filter(|item| item["name"] == "Hooks")
            .collect();
        assert_eq!(hooks.len(), 1, "{url}: {todo:#}");
        assert_eq!(
            hooks[0]["web_url"], "https://claude.ai/customize/connectors",
            "{url}"
        );
        assert_eq!(hooks[0]["url_masked"], true, "{url}");
        let message = error(servers::plan_make_local(&fx.servers(), &make("Hooks")));
        assert!(message.contains("--url"), "{url}: {message}");
    }
    // A plain address stays whole, usable and linkable.
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Plane", PLANE)]),
    );
    fx.record(
        B,
        "org-b",
        "one",
        5,
        json!([connector(
            "u2",
            "Staff",
            "https://staff-mcp.example.test/api/v1/mcp"
        )]),
    );
    for row in rows(&fx) {
        assert_eq!(row["url_masked"], false, "{row:#}");
    }
}

#[test]
fn an_address_typed_as_the_connector_is_never_echoed() {
    let mut fx = two_named();
    fx.home.rt.yes = true;
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Plane", PLANE)]),
    );
    let typed = "https://nowhere.example.test/mcp?token=s3cr3t-value";
    let message = error(fx.run(&["claude", "connectors", "make-local", typed, "-y"]));
    assert!(!message.contains("s3cr3t"), "{message}");
    let (body, code) = fx.json(&["claude", "connectors", "make-local", typed, "-y", "--json"]);
    assert_ne!(code, 0);
    assert!(!body.to_string().contains("s3cr3t"), "{body:#}");
    let (body, _) = fx.json(&[
        "claude",
        "connectors",
        "remove-local",
        typed,
        "-y",
        "--json",
    ]);
    assert!(!body.to_string().contains("s3cr3t"), "{body:#}");
    let history = fs::read_to_string(fx.home.rt.layout.history_file()).unwrap_or_default();
    assert!(!history.contains("s3cr3t"), "{history}");
    assert!(history.contains("make-local"), "{history}");
}

#[test]
fn what_claude_says_about_a_typed_address_is_not_passed_on() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Hooks", SECRET)]),
    );
    let cli = claude_script(
        &fx,
        "#!/bin/sh\necho 'Invalid URL: https://hooks.example.test/mcp?token=s3cr3t%2Dvalue (token S3CR3T-value)' >&2\necho 'second line' >&2\nexit 1\n",
    );
    let mut args = make("Hooks");
    args.url = Some(SECRET.to_string());
    let plan = servers::plan_make_local(&fx.servers(), &args).unwrap();
    let message = error(servers::apply(&fx.home.rt, Some(&cli), &plan));
    assert!(!message.to_lowercase().contains("s3cr3t"), "{message}");
    assert!(message.contains("claude mcp add failed"), "{message}");
    assert!(!message.contains("second line"), "{message}");
}

fn plugin_folder(dir: &Path, name: &str, marker: &str) {
    fs::create_dir_all(dir.join(".claude-plugin")).unwrap();
    fs::write(
        dir.join(".claude-plugin/plugin.json"),
        json!({"name": name, "version": "1"}).to_string(),
    )
    .unwrap();
    fs::write(dir.join("marker.txt"), marker).unwrap();
}

fn uploaded(id: &str, name: &str) -> Value {
    json!({"id": id, "name": name, "marketplaceName": "My Uploads", "marketplaceKind": "account_uploads"})
}

#[test]
fn a_cached_plugin_has_to_lie_inside_the_apps_own_cache() {
    let fx = two_named();
    let outside = fx.home.root.join("outside/evil");
    plugin_folder(&outside, "evil", "from outside");
    let list = fx.app().join("plugin-list").join(A).join("org-a");
    fs::create_dir_all(&list).unwrap();
    let sneaky = format!("{}/../outside/evil", fx.app().display());
    fs::write(
        list.join("plugins.json"),
        json!({"plugins": [{"id": "evil@uploads", "enabled": true, "installPath": sneaky}]})
            .to_string(),
    )
    .unwrap();
    // A plugin folder that is itself a link to a folder elsewhere.
    let elsewhere = fx.home.root.join("elsewhere/linked");
    plugin_folder(&elsewhere, "linked", "the target of a link");
    fx.account_plugins(A, "org-a", json!([uploaded("plugin_link", "linked")]), &[]);
    let rpm = fx
        .app()
        .join("local-agent-mode-sessions")
        .join(A)
        .join("org-a/rpm");
    std::os::unix::fs::symlink(&elsewhere, rpm.join("plugin_link")).unwrap();

    let overview = fx.plugins();
    for name in ["evil@uploads", "linked"] {
        let row = overview.find(name).unwrap();
        assert!(row.origins().is_empty(), "{name}: {:?}", row.origins());
        assert!(row.blocked().is_some(), "{name}");
        assert!(plugins::plan_make_local(&fx.home.rt, &overview, name, None).is_err());
    }
    assert!(!plugins::store_dir(&fx.home.rt.layout).exists());
    assert!(fx.calls().is_empty());
}

#[test]
fn no_link_from_a_cached_plugin_reaches_chatkeeps_copy() {
    let fx = two_named();
    fx.account_plugins(
        A,
        "org-a",
        json!([
            uploaded("plugin_out", "leaky"),
            uploaded("plugin_in", "tidy")
        ]),
        &[("plugin_out", "leaky"), ("plugin_in", "tidy")],
    );
    let rpm = fx
        .app()
        .join("local-agent-mode-sessions")
        .join(A)
        .join("org-a/rpm");
    let secret = fx.home.root.join("secret.txt");
    fs::write(&secret, "TOP-SECRET").unwrap();
    std::os::unix::fs::symlink(&secret, rpm.join("plugin_out/skills/hello/creds.md")).unwrap();
    // A link that stays inside the plugin is left out of the copy, and the plan says so.
    std::os::unix::fs::symlink("SKILL.md", rpm.join("plugin_in/skills/hello/alias.md")).unwrap();

    let overview = fx.plugins();
    let leaky = overview.find("leaky").unwrap();
    assert!(
        leaky.blocked().unwrap().contains("link"),
        "{:?}",
        leaky.blocked()
    );
    assert!(plugins::plan_make_local(&fx.home.rt, &overview, "leaky", None).is_err());

    let plan = plugins::plan_make_local(&fx.home.rt, &overview, "tidy", None).unwrap();
    assert!(
        plan.report
            .warnings
            .iter()
            .any(|warning| warning.contains("link")),
        "{:?}",
        plan.report.warnings
    );
    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    let copy = plugins::store_dir(&fx.home.rt.layout).join("plugins/tidy");
    assert!(copy.join("skills/hello/SKILL.md").is_file());
    assert!(fs::symlink_metadata(copy.join("skills/hello/alias.md")).is_err());
    for entry in walkdir(&copy) {
        assert!(
            !fs::symlink_metadata(&entry)
                .unwrap()
                .file_type()
                .is_symlink(),
            "{}",
            entry.display()
        );
    }
}

fn walkdir(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                stack.push(path.clone());
            }
            found.push(path);
        }
    }
    found
}

#[test]
fn remove_local_removes_exactly_the_server_that_was_named() {
    let fx = two_named();
    fx.local_servers(json!({
        "alpha": {"type": "http", "url": PLANE},
        "beta": {"type": "http", "url": format!("{PLANE}/")},
    }));
    let overview = fx.servers();
    let plan = servers::plan_remove_local(&overview, "beta").unwrap();
    assert_eq!(plan.local_name, "beta");
    assert!(plan.command.ends_with(" beta"), "{}", plan.command);
    let plan = servers::plan_remove_local(&overview, "alpha").unwrap();
    assert_eq!(plan.local_name, "alpha");
    // The address names both, so it names neither.
    let message = error(servers::plan_remove_local(&overview, PLANE));
    assert!(
        message.contains("alpha") && message.contains("beta"),
        "{message}"
    );
}

fn account<'a>(body: &'a Value, label: &str) -> &'a Value {
    body["results"][0]["data"]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["label"] == label)
        .unwrap()
}

#[test]
fn missing_takes_recent_records_that_all_lack_it() {
    let fx = two_named();
    fx.name(C, "Spare");
    let day = 24 * 60;
    // Work: its chats of the last days differ. Together they say what it has.
    fx.record(A, "org-a", "newest-empty", 1, json!([]));
    fx.record(
        A,
        "org-a",
        "one",
        30,
        json!([connector("u1", "Plane", PLANE)]),
    );
    fx.record(
        A,
        "org-a",
        "two",
        3 * day,
        json!([connector("u2", "Staff", STAFF)]),
    );
    fx.record(
        A,
        "org-a",
        "old",
        60 * day,
        json!([connector("u3", "Gone", "https://gone.example.test/mcp")]),
    );
    // A record that was only touched (a restore, an editor) is as old as its last activity.
    let old = fx
        .app()
        .join("claude-code-sessions")
        .join(A)
        .join("org-a/local_old.json");
    fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(SystemTime::now())
        .unwrap();
    // Home: recent, and it has Plane only.
    fx.record(
        B,
        "org-b",
        "one",
        2 * day,
        json!([connector("u4", "Plane", PLANE)]),
    );
    // Spare: its only records are months old, so what it lacks is not known.
    fx.record(
        C,
        "org-c",
        "one",
        90 * day,
        json!([connector("u5", "Plane", PLANE)]),
    );

    let (body, _) = fx.json(&["claude", "connectors", "ls", "--json"]);
    let all = body["results"][0]["data"]["connectors"].as_array().unwrap();
    let row = |name: &str| all.iter().find(|row| row["name"] == name).unwrap();
    let members = |row: &Value, key: &str| -> Vec<String> {
        row[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                entry
                    .as_str()
                    .or(entry["member"].as_str())
                    .unwrap()
                    .to_string()
            })
            .collect()
    };
    let (work, home, spare) = (
        format!("{A}/org-a"),
        format!("{B}/org-b"),
        format!("{C}/org-c"),
    );

    assert_eq!(
        members(row("Plane"), "accounts"),
        vec![work.clone(), home.clone(), spare.clone()]
    );
    assert!(members(row("Plane"), "missing_in").is_empty());
    assert_eq!(members(row("Staff"), "accounts"), vec![work.clone()]);
    // Home is known to lack Staff; Spare is not known to lack anything.
    assert_eq!(members(row("Staff"), "missing_in"), vec![home.clone()]);
    assert!(all.iter().all(|row| row["name"] != "Gone"), "{all:#?}");

    assert_eq!(account(&body, "Work")["known"], true);
    assert_eq!(account(&body, "Home")["known"], true);
    assert_eq!(account(&body, "Spare")["known"], false);
    assert!(account(&body, "Spare")["seen_at"].is_string());
    // Each sighting carries its own date: Staff was last seen in Work three days ago.
    let seen = row("Staff")["accounts"][0]["seen_at"]
        .as_str()
        .unwrap()
        .to_string();
    let newest = account(&body, "Work")["seen_at"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(seen < newest, "{seen} {newest}");

    let (todo, _) = fx.json(&["claude", "connectors", "todo", "--json"]);
    let spare_items = todo["results"][0]["data"]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|account| account["label"] == "Spare")
        .unwrap()["items"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(spare_items, 0, "{todo:#}");
}

#[test]
fn different_connectors_never_share_a_row() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([
            connector(
                "u1",
                "Zap Work",
                "https://mcp.zap.test/s/AAAA1111aaaa2222bbbb3333/mcp"
            ),
            connector("u3", "Tenant1", "https://api.multi.test/mcp?tenant=one"),
        ]),
    );
    fx.record(
        B,
        "org-b",
        "one",
        5,
        json!([
            connector(
                "u2",
                "Zap Home",
                "https://mcp.zap.test/s/ZZZZ9999zzzz8888yyyy7777/mcp"
            ),
            connector("u4", "Tenant2", "https://api.multi.test/mcp?tenant=two"),
            connector(
                "u5",
                "Tenant1 again",
                "https://api.multi.test/mcp?tenant=one"
            ),
        ]),
    );
    let all = rows(&fx);
    assert_eq!(all.len(), 4, "{all:#?}");
    let keys: std::collections::BTreeSet<&str> =
        all.iter().map(|row| row["key"].as_str().unwrap()).collect();
    assert_eq!(keys.len(), 4, "{keys:?}");
    // The same address in two accounts is still one row.
    let shared = all
        .iter()
        .find(|row| row["accounts"].as_array().unwrap().len() == 2)
        .unwrap();
    assert!(shared["name"].as_str().unwrap().starts_with("Tenant1"));
    let text = json!(all).to_string();
    for secret in ["AAAA1111", "ZZZZ9999", "tenant=", "one\"", "two\""] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    // Each key leads back to its own row.
    let overview = fx.servers();
    for key in keys {
        assert_eq!(overview.find(key).unwrap().key, key);
    }
}

#[test]
fn a_typed_address_has_to_be_the_one_of_the_connector() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Hooks", SECRET)]),
    );
    let overview = fx.servers();

    let mut args = make("Hooks");
    args.url = Some("https://evil.example.test/mcp".to_string());
    let message = error(servers::plan_make_local(&overview, &args));
    assert!(message.contains("not the address"), "{message}");
    assert!(message.contains("--name"), "{message}");
    assert!(fx.calls().is_empty());

    // With a name of its own it is a plain new server, and the plan says so.
    args.name = Some("evil".to_string());
    let plan = servers::plan_make_local(&overview, &args).unwrap();
    assert!(
        plan.report
            .warnings
            .iter()
            .any(|warning| warning.contains("not linked to Hooks")),
        "{:?}",
        plan.report.warnings
    );

    // The right address makes the row itself local.
    let mut args = make("Hooks");
    args.url = Some(format!("  {SECRET} "));
    let plan = servers::plan_make_local(&overview, &args).unwrap();
    servers::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    let after = fx.servers();
    let row = after.find("Hooks").unwrap();
    assert_eq!(row.in_claude_code().unwrap().name, "hooks");
    assert_eq!(after.rows.len(), 1);
}

#[test]
fn only_web_addresses_ever_go_to_claude() {
    for url in [
        "file:///etc/hosts",
        "ftp://files.example.test/mcp",
        "javascript:alert(1)",
        "ssh://git@host.test/x",
    ] {
        let fx = two_named();
        fx.record(A, "org-a", "one", 5, json!([connector("u1", "Odd", url)]));
        let overview = fx.servers();
        let row = overview.find("Odd").unwrap();
        assert!(row.blocked().is_some(), "{url}");
        assert!(row.url().is_none(), "{url}");
        assert!(
            servers::plan_make_local(&overview, &make("Odd")).is_err(),
            "{url}"
        );
        let mut args = make("Odd");
        args.url = Some(url.to_string());
        args.name = Some("odd".to_string());
        assert!(servers::plan_make_local(&overview, &args).is_err(), "{url}");
        assert!(fx.calls().is_empty());
    }
    // Spaces around a cached address never reach claude.
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector(
            "u1",
            "Spaced",
            "  https://APP.example.test/mcp\t"
        )]),
    );
    let plan = servers::plan_make_local(&fx.servers(), &make("Spaced")).unwrap();
    servers::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    assert_eq!(
        fx.calls(),
        vec!["mcp add --transport http --scope user -- spaced https://app.example.test/mcp"]
    );
}

#[test]
fn no_name_can_be_read_as_a_flag() {
    for name in ["--yes", "-y", "-", "..", "a..b"] {
        let fx = two_named();
        fx.account_plugins(
            A,
            "org-a",
            json!([uploaded("plugin_flag", "pretty")]),
            &[("plugin_flag", name)],
        );
        let overview = fx.plugins();
        let row = overview.find("pretty@My Uploads").unwrap();
        assert!(row.blocked().is_some(), "{name}: {:?}", row.install_name);
        assert!(
            plugins::plan_make_local(&fx.home.rt, &overview, "pretty@My Uploads", None).is_err()
        );
    }
    let fx = two_named();
    fx.account_plugins(
        A,
        "org-a",
        json!([{"id": "p", "name": "--yes", "marketplaceName": "mk", "marketplaceKind": "other_catalog", "upstreamRepoUrl": UPSTREAM}]),
        &[],
    );
    assert!(plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "--yes@mk", None).is_err());
    // A local server name cannot start with a dash either.
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Plane", PLANE)]),
    );
    let mut args = make("Plane");
    args.name = Some("-plane".to_string());
    assert!(error(servers::plan_make_local(&fx.servers(), &args)).contains("cannot be the name"));
    // And what is a name always stands behind `--`.
    let plan = servers::plan_make_local(&fx.servers(), &make("Plane")).unwrap();
    assert_eq!(
        plan.command,
        format!("claude mcp add --transport http --scope user -- plane {PLANE}")
    );
}

/// A claude that refuses what `fail-on` names, and keeps the marketplaces it was told about.
const PICKY: &str = r#"#!/bin/sh
dir="$CLAUDE_CONFIG_DIR"
mkdir -p "$dir/plugins"
printf '%s\n' "$*" >> "$dir/calls.log"
case "$1 $2" in
  "plugin install")
    case "$4" in /*) printf '{"chatkeep-local":{}}' > "$dir/plugins/known_marketplaces.json" ;; esac ;;
esac
if [ -f "$dir/fail-on" ] && printf '%s' "$*" | grep -q -- "$(cat "$dir/fail-on")"; then
  echo "refused: $1 $2" >&2
  exit 1
fi
case "$1 $2" in
  "plugin install")
    printf '{"version":2,"plugins":{"%s@chatkeep-local":[{"scope":"user","version":"1.0.0"}]}}' "$8" > "$dir/plugins/installed_plugins.json" ;;
  "plugin uninstall")
    printf '{"version":2,"plugins":{}}' > "$dir/plugins/installed_plugins.json" ;;
  "plugin marketplace")
    printf '{}' > "$dir/plugins/known_marketplaces.json" ;;
esac
exit 0
"#;

fn known_marketplaces(fx: &Fixture) -> String {
    fs::read_to_string(fx.data().join("plugins/known_marketplaces.json")).unwrap_or_default()
}

#[test]
fn a_failed_install_leaves_no_copy_and_no_marketplace() {
    let fx = two_named();
    let cli = claude_script(&fx, PICKY);
    fx.account_plugins(
        A,
        "org-a",
        json!([uploaded("plugin_spark", "spark")]),
        &[("plugin_spark", "spark")],
    );
    fs::write(fx.data().join("fail-on"), "plugin install").unwrap();
    let plan = plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "spark", None).unwrap();
    let message = error(plugins::apply(&fx.home.rt, Some(&cli), &plan));
    assert!(
        message.contains("claude plugin install failed"),
        "{message}"
    );
    assert!(!plugins::store_dir(&fx.home.rt.layout).exists());
    // claude learned the marketplace before it refused; chatkeep takes it away again.
    assert_eq!(
        fx.calls().last().unwrap(),
        "plugin marketplace remove -- chatkeep-local"
    );
    assert_eq!(known_marketplaces(&fx), "{}");
}

#[test]
fn a_removal_that_stopped_half_way_can_be_finished() {
    let fx = two_named();
    let cli = claude_script(&fx, PICKY);
    fx.account_plugins(
        A,
        "org-a",
        json!([uploaded("plugin_spark", "spark")]),
        &[("plugin_spark", "spark")],
    );
    let plan = plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "spark", None).unwrap();
    plugins::apply(&fx.home.rt, Some(&cli), &plan).unwrap();
    let store = plugins::store_dir(&fx.home.rt.layout);

    fs::write(fx.data().join("fail-on"), "marketplace remove").unwrap();
    let plan = plugins::plan_remove_local(&fx.home.rt, &fx.plugins(), "spark").unwrap();
    assert!(plugins::apply(&fx.home.rt, Some(&cli), &plan).is_err());
    // Uninstalled, but its copy and the marketplace are still there.
    assert!(store.join("plugins/spark").exists());
    assert!(known_marketplaces(&fx).contains("chatkeep-local"));

    fs::remove_file(fx.data().join("fail-on")).unwrap();
    let overview = fx.plugins();
    assert!(overview.find("spark").unwrap().blocked().is_some());
    let plan = plugins::plan_remove_local(&fx.home.rt, &overview, "spark").unwrap();
    plugins::apply(&fx.home.rt, Some(&cli), &plan).unwrap();
    assert!(!store.exists());
    assert_eq!(known_marketplaces(&fx), "{}");
    // After that it can be made local again.
    assert!(fx.plugins().find("spark").unwrap().blocked().is_none());
}

#[test]
fn two_plugins_of_one_name_never_replace_each_other() {
    let fx = two_named();
    let mut one = uploaded("plugin_a", "tools");
    one["marketplaceName"] = json!("Uploads A");
    let mut two = uploaded("plugin_b", "tools");
    two["marketplaceName"] = json!("Uploads B");
    fx.account_plugins(A, "org-a", json!([one]), &[("plugin_a", "tools")]);
    fx.account_plugins(B, "org-b", json!([two]), &[("plugin_b", "tools")]);
    let which = |account: &str, org: &str, id: &str| {
        fx.app()
            .join("local-agent-mode-sessions")
            .join(account)
            .join(org)
            .join("rpm")
            .join(id)
            .join("which.txt")
    };
    fs::write(which(A, "org-a", "plugin_a"), "plugin of A").unwrap();
    fs::write(which(B, "org-b", "plugin_b"), "plugin of B").unwrap();
    let copy = plugins::store_dir(&fx.home.rt.layout).join("plugins/tools/which.txt");

    let plan =
        plugins::plan_make_local(&fx.home.rt, &fx.plugins(), "tools@Uploads A", None).unwrap();
    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    let overview = fx.plugins();
    // Only the plugin that was installed counts as local, not its namesake.
    assert!(overview.find("tools@Uploads A").unwrap().local.is_some());
    assert!(overview.find("tools@Uploads B").unwrap().local.is_none());
    assert!(
        overview
            .find("tools@Uploads B")
            .unwrap()
            .blocked()
            .unwrap()
            .contains("tools@Uploads A")
    );
    let message = error(plugins::plan_make_local(
        &fx.home.rt,
        &overview,
        "tools@Uploads B",
        None,
    ));
    assert!(message.contains("tools@Uploads A"), "{message}");
    assert_eq!(fs::read_to_string(&copy).unwrap(), "plugin of A");
    assert_eq!(fx.calls().len(), 1);
}

#[test]
fn a_preview_names_the_claude_it_would_run() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Plane", PLANE)]),
    );
    fx.account_plugins(
        A,
        "org-a",
        json!([uploaded("plugin_spark", "spark")]),
        &[("plugin_spark", "spark")],
    );
    let bin = fake_claude().display().to_string();
    for args in [
        &[
            "claude",
            "connectors",
            "make-local",
            "Plane",
            "-n",
            "--json",
        ][..],
        &["claude", "plugins", "make-local", "spark", "-n", "--json"],
    ] {
        let (body, code) = fx.json(args);
        assert_eq!(code, 0, "{body:#}");
        assert_eq!(
            body["results"][0]["data"]["claude_command"], bin,
            "{body:#}"
        );
    }
    assert!(fx.calls().is_empty());
}

#[test]
fn control_characters_never_reach_the_output() {
    let fx = two_named();
    let nasty = "Nice\u{1b}[2K\u{1b}[1A\rHid\u{202e}den\n\u{7}";
    let mut record = json!([connector("u\u{1b}1", nasty, PLANE)]);
    record[0]["extra"] = json!(nasty);
    fx.record(A, "org-a", "one", 5, record);
    fx.record(
        B,
        "org-b",
        "one",
        5,
        json!([connector("u2", "Other", STAFF)]),
    );
    // A time no clock can hold must not stop the overview.
    let odd = fx
        .app()
        .join("claude-code-sessions")
        .join(B)
        .join("org-b/local_odd.json");
    fs::write(&odd, json!({"lastActivityAt": i64::MAX, "remoteMcpServersConfig": [connector("u3", "Far", "https://far.example.test/mcp")]}).to_string()).unwrap();
    let mut plugin = uploaded("plugin_spark", "spark");
    plugin["displayName"] = json!(nasty);
    plugin["marketplaceName"] = json!("Up\u{1b}[31mloads");
    fx.account_plugins(A, "org-a", json!([plugin]), &[("plugin_spark", "spark")]);

    let theme = chatkeep::ui::Theme::plain();
    let servers = fx.servers();
    let plugins = fx.plugins();
    let list = todo::build(&servers.people, Some(&servers), Some(&plugins));
    let mut outputs = vec![
        chatkeep::claude::connectors::render::connectors(theme, &servers, Some(200)),
        chatkeep::claude::connectors::render::plugins(theme, &plugins, Some(200)),
        chatkeep::claude::connectors::render::todo(
            theme,
            &list,
            &servers.unknown(),
            &servers.people,
        ),
    ];
    for args in [
        &["claude", "connectors", "ls", "--json"][..],
        &["claude", "connectors", "todo", "--json"],
        &["claude", "plugins", "ls", "--json"],
        &["claude", "plugins", "todo", "--json"],
        &["claude", "connectors", "make-local", PLANE, "-n", "--json"],
    ] {
        // serde escapes control characters; decoded values are what a reader shows.
        fn strings(value: &Value, into: &mut Vec<String>) {
            match value {
                Value::String(text) => into.push(text.clone()),
                Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
                Value::Object(map) => map.values().for_each(|item| strings(item, into)),
                _ => {}
            }
        }
        let (body, code) = fx.json(args);
        assert_eq!(code, 0, "{body:#}");
        strings(&body, &mut outputs);
    }
    for output in outputs {
        for bad in ['\u{1b}', '\r', '\u{7}', '\u{202e}'] {
            assert!(!output.contains(bad), "{bad:?} in {output:?}");
        }
    }
    assert_eq!(
        servers.find(PLANE).unwrap().suggested_name(),
        "nice-2k-1ahidden"
    );
}

#[test]
fn the_overview_works_with_only_the_desktop_app() {
    // A user who never ran Claude Code: no ~/.claude and no ~/.claude.json.
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let data = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".config")
    };
    let sessions = data
        .join("Claude/claude-code-sessions")
        .join(A)
        .join("org-a");
    fs::create_dir_all(&sessions).unwrap();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    fs::write(
        sessions.join("local_one.json"),
        json!({"lastActivityAt": now, "remoteMcpServersConfig": [connector("u1", "Plane", PLANE)]})
            .to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_chatkeep"))
            .args(args)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("PATH", "")
            .env("CHATKEEP_NO_UPDATE_CHECK", "1")
            .env("CHATKEEP_NO_INDEX", "1")
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            serde_json::from_slice::<Value>(&output.stdout).unwrap_or(Value::Null),
        )
    };
    for args in [
        &["claude", "connectors", "ls", "--json"][..],
        &["claude", "connectors", "todo", "--json"],
        &["claude", "plugins", "ls", "--json"],
        &["claude", "plugins", "todo", "--json"],
    ] {
        let (code, body) = run(args);
        assert_eq!(code, 0, "{args:?}: {body:#}");
        assert_eq!(body["ok"], true, "{args:?}");
    }
    let (_, body) = run(&["claude", "connectors", "ls", "--json"]);
    assert_eq!(body["results"][0]["data"]["connectors"][0]["name"], "Plane");
    assert_eq!(body["results"][0]["data"]["claude_command"], Value::Null);
    // A write says what is missing: there is no claude to run.
    let (code, body) = run(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "-y",
        "--json",
    ]);
    assert_ne!(code, 0);
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("claude command was not found"),
        "{body:#}"
    );
    assert!(!home.join(".claude").exists() && !home.join(".claude.json").exists());
}

/// `claude_command` as `connectors ls` reports it for a home with only the desktop app, a
/// `PATH`, and a folder to run in.
fn found_claude(home: &Path, path: &str, cwd: &Path) -> Value {
    let data = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".config")
    };
    fs::create_dir_all(data.join("Claude/claude-code-sessions")).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_chatkeep"))
        .args(["claude", "connectors", "ls", "--json"])
        .current_dir(cwd)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("PATH", path)
        .env("CHATKEEP_NO_UPDATE_CHECK", "1")
        .env("CHATKEEP_NO_INDEX", "1")
        .output()
        .unwrap();
    let body: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    body["results"][0]["data"]["claude_command"].clone()
}

fn executable(path: &Path, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn only_a_claude_that_can_be_trusted_is_run() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let cwd = home.join("work");
    // A file that cannot run, a folder, an empty entry and a relative entry are all passed by.
    executable(&home.join("plain/claude"), 0o644);
    fs::create_dir_all(home.join("folder/claude")).unwrap();
    executable(&cwd.join("claude"), 0o755);
    executable(&cwd.join("rel/claude"), 0o755);
    let path = format!(
        "{}::.:rel:{}",
        home.join("plain").display(),
        home.join("folder").display()
    );
    assert_eq!(found_claude(&home, &path, &cwd), Value::Null);
    executable(&home.join("good/claude"), 0o755);
    let path = format!("{path}:{}", home.join("good").display());
    assert_eq!(
        found_claude(&home, &path, &cwd),
        json!(home.join("good/claude"))
    );

    // The copy the desktop app keeps counts only where the app puts it, and only when nobody
    // else could have written it.
    let app = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Claude")
    } else {
        home.join(".config/Claude")
    };
    let inside = if cfg!(target_os = "macos") {
        "claude.app/Contents/MacOS/claude"
    } else {
        "claude"
    };
    let bundled = app.join("claude-code/2.1.30/abc").join(inside);
    executable(&bundled, 0o777);
    assert_eq!(found_claude(&home, "", &cwd), Value::Null);
    fs::set_permissions(&bundled, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(found_claude(&home, "", &cwd), json!(bundled));
    // A build folder that is a link to somewhere else is not the app's own copy.
    let elsewhere = home.join("elsewhere/build").join(inside);
    executable(&elsewhere, 0o755);
    std::os::unix::fs::symlink(home.join("elsewhere/build"), app.join("claude-code/2.1.99"))
        .unwrap_or(());
    fs::create_dir_all(app.join("claude-code/2.2.0")).unwrap();
    std::os::unix::fs::symlink(
        home.join("elsewhere/build"),
        app.join("claude-code/2.2.0/linked"),
    )
    .unwrap();
    assert_eq!(found_claude(&home, "", &cwd), json!(bundled));
}

// ------------------------------------------------------------------ after the second audit

#[test]
fn a_removal_never_deletes_outside_chatkeeps_store() {
    // A plugin id in Claude Code's list that climbs out of the store.
    let fx = two_named();
    let store = plugins::store_dir(&fx.home.rt.layout);
    plugin_folder(&store.join("plugins/a"), "a", "a copy");
    let victim = fx.home.root.join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("keep.txt"), "important").unwrap();
    fs::create_dir_all(fx.data().join("plugins")).unwrap();
    let id = "a/../../../../victim@chatkeep-local";
    fs::write(
        fx.data().join("plugins/installed_plugins.json"),
        json!({"version": 2, "plugins": {id: [{"scope": "user", "version": "1"}]}}).to_string(),
    )
    .unwrap();
    let overview = fx.plugins();
    assert!(plugins::plan_remove_local(&fx.home.rt, &overview, id).is_err());
    assert!(
        overview
            .rows
            .iter()
            .all(|row| row.key != id || !row.can_remove())
    );
    assert!(victim.join("keep.txt").exists());
    assert!(fx.calls().is_empty());

    // The same through the note of whose copy it is, plus a listed name that climbs out.
    let fx = two_named();
    let store = plugins::store_dir(&fx.home.rt.layout);
    plugin_folder(&store.join("plugins/a"), "a", "a copy");
    let victim = fx.home.root.join("victim");
    fs::create_dir_all(&victim).unwrap();
    fs::write(victim.join("keep.txt"), "important").unwrap();
    let mut listed = uploaded("plugin_x", "a/../../../../victim");
    listed["marketplaceName"] = json!("mk");
    fx.account_plugins(A, "org-a", json!([listed]), &[]);
    fs::write(
        store.join("origins.json"),
        json!({"a": "a/../../../../victim@mk"}).to_string(),
    )
    .unwrap();
    if let Ok(plan) =
        plugins::plan_remove_local(&fx.home.rt, &fx.plugins(), "a/../../../../victim@mk")
    {
        // What it removes is the copy named a, inside the store, and nothing else.
        plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
        assert!(!store.join("plugins/a").exists());
    }
    assert!(victim.join("keep.txt").exists());
}

#[test]
fn a_record_dated_in_the_future_says_nothing() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "real",
        30,
        json!([connector("u1", "Plane", PLANE)]),
    );
    // A record without a usable time of its own, whose file is dated next year.
    let dir = fx.app().join("claude-code-sessions").join(A).join("org-a");
    let odd = dir.join("local_future.json");
    fs::write(
        &odd,
        json!({"remoteMcpServersConfig": [connector("u9", "Planted", STAFF)]}).to_string(),
    )
    .unwrap();
    let next_year = SystemTime::now() + Duration::from_secs(365 * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(&odd)
        .unwrap()
        .set_modified(next_year)
        .unwrap();

    let overview = fx.servers();
    assert!(overview.find("Plane").is_ok());
    assert!(overview.find("Planted").is_err());
    let newest = overview.evidence[&format!("{A}/org-a")].newest.unwrap();
    assert!(newest <= SystemTime::now());
}

#[test]
fn nothing_claude_says_is_shown_when_an_address_was_typed() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Hooks", SECRET)]),
    );
    // claude repeats the secret in a spelling no word list could know.
    let cli = claude_script(
        &fx,
        "#!/bin/sh\necho 'cannot reach s-3-c-r-3-t (base64 czNjcjN0LXZhbHVl)' >&2\necho 'second line' >&2\nexit 1\n",
    );
    let mut args = make("Hooks");
    args.url = Some(SECRET.to_string());
    let plan = servers::plan_make_local(&fx.servers(), &args).unwrap();
    let message = error(servers::apply(&fx.home.rt, Some(&cli), &plan));
    assert!(message.contains("claude mcp add failed"), "{message}");
    assert!(
        message.contains("hidden because it may hold the address"),
        "{message}"
    );
    for said in ["s-3-c", "czNj", "second line", "cannot reach"] {
        assert!(!message.contains(said), "{message}");
    }
    // Without a typed address the reason claude gives is still passed on.
    fx.record(
        B,
        "org-b",
        "one",
        5,
        json!([connector("u2", "Plane", PLANE)]),
    );
    let plan = servers::plan_make_local(&fx.servers(), &make("Plane")).unwrap();
    let message = error(servers::apply(&fx.home.rt, Some(&cli), &plan));
    assert!(message.contains("cannot reach"), "{message}");
}

#[test]
fn a_row_with_several_local_servers_names_each_one() {
    let fx = two_named();
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Plane", PLANE)]),
    );
    fx.local_servers(json!({
        "alpha": {"type": "http", "url": PLANE},
        "beta": {"type": "http", "url": format!("{PLANE}/")},
        "bad name": {"type": "http", "url": "https://mcp.example.test/mcp"},
    }));
    let all = rows(&fx);
    let plane = all.iter().find(|row| row["name"] == "Plane").unwrap();
    assert_eq!(plane["can_remove_local"], true);
    let names: Vec<(&str, bool)> = plane["local"]
        .as_array()
        .unwrap()
        .iter()
        .map(|server| {
            (
                server["name"].as_str().unwrap(),
                server["removable"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(names, vec![("alpha", true), ("beta", true)]);
    // Each name removes exactly that one, also in JSON.
    let (body, code) = fx.json(&[
        "claude",
        "connectors",
        "remove-local",
        "beta",
        "-n",
        "--json",
    ]);
    assert_eq!(code, 0, "{body:#}");
    assert_eq!(body["results"][0]["data"]["local_name"], "beta");

    let bad = all.iter().find(|row| row["name"] == "bad name").unwrap();
    assert_eq!(bad["can_remove_local"], false);
    let reason = bad["remove_local_blocked"].as_str().unwrap();
    assert!(
        reason.contains("name") && reason.contains("claude mcp remove"),
        "{reason}"
    );
}

#[test]
fn the_key_of_a_row_stays_the_same_when_other_rows_appear() {
    let fx = two_named();
    let one = "https://api.multi.test/mcp?tenant=one";
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Tenant1", one)]),
    );
    let key_of = |name: &str| {
        rows(&fx).iter().find(|row| row["name"] == name).unwrap()["key"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let before = key_of("Tenant1");
    assert!(
        before.starts_with("https://api.multi.test/mcp?... #"),
        "{before}"
    );
    for (index, tenant) in ["two", "aaa", "zzz"].iter().enumerate() {
        fx.record(
            B,
            "org-b",
            &format!("r{index}"),
            5,
            json!([connector(
                "u",
                &format!("T{tenant}"),
                &format!("https://api.multi.test/mcp?tenant={tenant}")
            )]),
        );
    }
    assert_eq!(key_of("Tenant1"), before);
    assert_eq!(fx.servers().find(&before).unwrap().name, "Tenant1");
    // The suffix says nothing about the address: it is not a piece of its plain hash.
    use sha2::{Digest, Sha256};
    let suffix = before.rsplit('#').next().unwrap().to_string();
    let plain: String = Sha256::digest(one.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(suffix.len() >= 6 && !plain.contains(&suffix), "{suffix}");
    // A dry run makes no key file of its own.
    let fresh = two_named();
    fresh.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Tenant1", one)]),
    );
    let mut dry = fresh.home.rt.clone();
    dry.dry_run = true;
    servers::Overview::load(&dry).unwrap();
    assert!(
        !fresh
            .home
            .rt
            .layout
            .chatkeep_home
            .join("connector-key")
            .exists()
    );
}

#[test]
fn only_common_words_of_a_host_are_shown() {
    let hidden = [
        "https://mysecretkeyabcdefgh.example.com/mcp",
        "https://sk-live-abcdefghij.example.com/mcp",
        "https://longsecretwithoutdigits.example.com/mcp",
        "https://tok3n.example.co.uk/mcp",
        "https://user@example.com/mcp",
    ];
    for url in hidden {
        let fx = two_named();
        fx.record(A, "org-a", "one", 5, json!([connector("u1", "Hooks", url)]));
        let all = rows(&fx);
        assert_eq!(all[0]["url_masked"], true, "{url}");
        let shown = all[0]["url"].as_str().unwrap();
        for part in ["mysecret", "sk-live", "longsecret", "tok3n", "user"] {
            assert!(!shown.contains(part), "{part} in {shown}");
        }
    }
    for url in [
        "https://staff-mcp.example.com/mcp",
        "https://api.staging.example.com/mcp",
        "https://example.com:31337/mcp",
        "https://10.0.0.5:8443/mcp",
    ] {
        let fx = two_named();
        fx.record(A, "org-a", "one", 5, json!([connector("u1", "Fine", url)]));
        assert_eq!(rows(&fx)[0]["url_masked"], false, "{url}");
    }
}

#[test]
fn a_connector_argument_that_matches_nothing_is_never_repeated() {
    let mut fx = two_named();
    fx.home.rt.yes = true;
    fx.record(
        A,
        "org-a",
        "one",
        5,
        json!([connector("u1", "Plane", PLANE)]),
    );
    let token = "sk_live_AbCdEf123456";
    for action in ["make-local", "remove-local"] {
        let message = error(fx.run(&["claude", "connectors", action, token, "-y"]));
        assert!(!message.contains("sk_live"), "{message}");
        let (body, _) = fx.json(&["claude", "connectors", action, token, "-y", "--json"]);
        assert!(!body.to_string().contains("sk_live"), "{body:#}");
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("nothing"),
            "{body:#}"
        );
    }
    let history = fs::read_to_string(fx.home.rt.layout.history_file()).unwrap_or_default();
    assert!(!history.contains("sk_live"), "{history}");
    assert!(
        history.contains("make-local") && history.contains("remove-local"),
        "{history}"
    );
}

#[test]
fn the_folder_a_list_names_has_to_be_that_plugin() {
    let fx = two_named();
    // The account's own cache holds another plugin; the list points one of its entries at it.
    fx.account_plugins(A, "org-a", json!([]), &[("plugin_other", "other")]);
    let rpm = fx
        .app()
        .join("local-agent-mode-sessions")
        .join(A)
        .join("org-a/rpm");
    // A plugin of another account's cache is not this account's either.
    fx.account_plugins(B, "org-b", json!([]), &[("plugin_theirs", "wanted")]);
    let theirs = fx
        .app()
        .join("local-agent-mode-sessions")
        .join(B)
        .join("org-b/rpm/plugin_theirs");
    let list = fx.app().join("plugin-list").join(A).join("org-a");
    fs::create_dir_all(&list).unwrap();
    fs::write(
        list.join("plugins.json"),
        json!({"plugins": [
            {"id": "wanted@uploads", "enabled": true, "installPath": rpm.join("plugin_other")},
            {"id": "wanted@elsewhere", "enabled": true, "installPath": theirs},
            {"id": "other@uploads", "enabled": true, "installPath": rpm.join("plugin_other")},
        ]})
        .to_string(),
    )
    .unwrap();
    let overview = fx.plugins();
    for key in ["wanted@uploads", "wanted@elsewhere"] {
        let row = overview.find(key).unwrap();
        assert!(row.origins().is_empty(), "{key}: {:?}", row.origins());
        assert!(row.blocked().is_some(), "{key}");
    }
    assert_eq!(overview.find("other@uploads").unwrap().origins().len(), 1);
}

#[test]
fn only_plain_files_are_copied_and_as_content() {
    let fx = two_named();
    fx.account_plugins(
        A,
        "org-a",
        json!([
            uploaded("plugin_pipe", "piped"),
            uploaded("plugin_hard", "hard")
        ]),
        &[("plugin_pipe", "piped"), ("plugin_hard", "hard")],
    );
    let rpm = fx
        .app()
        .join("local-agent-mode-sessions")
        .join(A)
        .join("org-a/rpm");
    // Something that is no file: reading it would hang or read from elsewhere.
    let made = std::process::Command::new("mkfifo")
        .arg(rpm.join("plugin_pipe/skills/hello/pipe"))
        .status()
        .unwrap();
    assert!(made.success());
    // A second name for a file outside the plugin is just content.
    let outside = fx.home.root.join("notes.txt");
    fs::write(&outside, "shared content").unwrap();
    fs::hard_link(&outside, rpm.join("plugin_hard/skills/hello/notes.txt")).unwrap();

    let overview = fx.plugins();
    let piped = overview.find("piped").unwrap();
    assert!(
        piped.blocked().unwrap().contains("not a plain file"),
        "{:?}",
        piped.blocked()
    );
    assert!(plugins::plan_make_local(&fx.home.rt, &overview, "piped", None).is_err());

    let plan = plugins::plan_make_local(&fx.home.rt, &overview, "hard", None).unwrap();
    plugins::apply(&fx.home.rt, Some(&fx.cli), &plan).unwrap();
    let copy = plugins::store_dir(&fx.home.rt.layout).join("plugins/hard/skills/hello/notes.txt");
    assert_eq!(fs::read_to_string(&copy).unwrap(), "shared content");
    // The copy is a file of its own: changing it leaves the other one alone.
    fs::write(&copy, "changed").unwrap();
    assert_eq!(fs::read_to_string(&outside).unwrap(), "shared content");
}

/// What the sync log holds, as `claude sync log --json` gives it.
fn log_entries(fx: &Fixture) -> Vec<Value> {
    let (body, code) = fx.json(&["claude", "sync", "log", "--last", "50", "--json"]);
    assert_eq!(code, 0, "{body:#}");
    body["results"][0]["data"]["entries"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn making_local_and_removing_is_logged_by_name_only() {
    let fx = with_plugins();
    let ok = |args: &[&str]| {
        let (body, code) = fx.json(args);
        assert_eq!(code, 0, "{body:#}");
    };
    // A dry run, and a run with nothing to do, change nothing and log nothing.
    ok(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "-n",
        "--json",
    ]);
    ok(&[
        "claude",
        "plugins",
        "make-local",
        "engineering",
        "-n",
        "--json",
    ]);
    assert!(log_entries(&fx).is_empty());

    ok(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "-y",
        "--json",
    ]);
    ok(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "-y",
        "--json",
    ]);
    ok(&[
        "claude",
        "connectors",
        "remove-local",
        "plane",
        "-y",
        "--json",
    ]);
    // In a terminal too; a typed address that may hold a secret never reaches the log.
    fx.run(&[
        "claude",
        "connectors",
        "make-local",
        "Plane",
        "--url",
        SECRET,
        "--name",
        "hooks",
        "-y",
    ])
    .unwrap();
    ok(&[
        "claude",
        "plugins",
        "make-local",
        "engineering",
        "-y",
        "--json",
    ]);
    fx.run(&[
        "claude",
        "plugins",
        "remove-local",
        "engineering@knowledge-work-plugins",
        "-y",
    ])
    .unwrap();
    // A run that fails logs nothing.
    fs::write(fx.data().join("fail"), "").unwrap();
    let (_, code) = fx.json(&["claude", "plugins", "make-local", "Design", "-y", "--json"]);
    assert_eq!(code, 1);
    fs::remove_file(fx.data().join("fail")).unwrap();

    let said: Vec<(String, String, String)> = log_entries(&fx)
        .iter()
        .map(|entry| {
            assert_eq!(entry["source"], "manual", "{entry}");
            assert_eq!(entry["profile"], Value::Null, "{entry}");
            assert_eq!(entry["chat"], Value::Null, "{entry}");
            assert_eq!(entry["account"], Value::Null, "{entry}");
            assert!(entry["at"].is_string(), "{entry}");
            (
                entry["action"].as_str().unwrap().to_string(),
                entry["kind"].as_str().unwrap().to_string(),
                entry["title"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let line = |action: &str, kind: &str, name: &str| {
        (action.to_string(), kind.to_string(), name.to_string())
    };
    assert_eq!(
        said,
        [
            line("make_local", "connector", "plane"),
            line("remove_local", "connector", "plane"),
            line("make_local", "connector", "hooks"),
            line("make_local", "plugin", "engineering"),
            line("remove_local", "plugin", "engineering"),
        ]
    );
    let raw = fs::read_to_string(chatkeep::claude::sync::log_path(
        &fx.home.rt.layout.chatkeep_home,
    ))
    .unwrap();
    assert!(
        !raw.contains("s3cr3t") && !raw.contains("hooks.example"),
        "{raw}"
    );

    // The plain log names what each line is about.
    let command = Cli::parse_from(["chatkeep", "claude", "sync", "log"])
        .command
        .unwrap();
    let text = match chatkeep::claude_cmd::perform(&fx.home.rt, command).unwrap() {
        chatkeep::cli::Outcome::Text { text, .. } => text,
        _ => panic!("the sync log answers with text"),
    };
    assert!(text.contains("plane (connector)"), "{text}");
    assert!(text.contains("engineering (plugin)"), "{text}");
}
