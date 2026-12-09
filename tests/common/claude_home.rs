//! A fake `~/.claude`, `~/.claude.json`, and Claude desktop app folder.

use anyhow::Result;
use chatkeep::claude::{self, gateway, ops, slug::project_slug};
use chatkeep::cursor::process::{ProcessInfo, ProcessSource};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const SESSION: &str = "11111111-1111-4111-8111-111111111111";
pub const OTHER: &str = "22222222-2222-4222-8222-222222222222";
pub const ACCOUNT: &str = "acct";
pub const ORG: &str = "org";
pub const DESKTOP_APP: &str = "/Applications/Claude.app/Contents/MacOS/Claude";
/// When the fake desktop app started, in seconds since 1970.
pub const APP_START: i64 = 1_796_202_439;

pub struct Processes(pub Vec<ProcessInfo>);

impl ProcessSource for Processes {
    fn processes(&self) -> Result<Vec<ProcessInfo>> {
        Ok(self.0.clone())
    }
}

pub fn process(pid: u32, exe: &str) -> ProcessInfo {
    ProcessInfo {
        pid,
        name: exe.rsplit('/').next().unwrap_or(exe).to_string(),
        exe: Some(PathBuf::from(exe)),
        args: Vec::new(),
    }
}

/// A background service for the gateway's address that only remembers what it was asked:
/// no test ever installs or starts a real one, or looks at a real port.
#[derive(Default)]
pub struct FakeService {
    pub state: Mutex<ServiceState>,
}

#[derive(Default, Clone)]
pub struct ServiceState {
    pub installed: bool,
    pub running: bool,
    pub starts: usize,
    pub stops: usize,
    /// What answers on each port, as `version_at` gives it.
    pub answering: BTreeMap<u16, String>,
    /// Ports another program uses.
    pub taken: Vec<u16>,
    /// chatkeep's home: `start` makes the port of its address answer, as a real start would.
    pub home: Option<PathBuf>,
}

impl FakeService {
    pub fn get(&self) -> ServiceState {
        self.state.lock().unwrap().clone()
    }

    pub fn with<T>(&self, change: impl FnOnce(&mut ServiceState) -> T) -> T {
        change(&mut self.state.lock().unwrap())
    }
}

impl gateway::service::Service for FakeService {
    fn available(&self) -> Result<()> {
        Ok(())
    }

    fn path(&self) -> Result<PathBuf> {
        Ok(PathBuf::from(
            "/fake/LaunchAgents/dev.chatkeep.gateway.plist",
        ))
    }

    fn installed(&self) -> Result<bool> {
        Ok(self.get().installed)
    }

    fn running(&self) -> Result<bool> {
        Ok(self.get().running)
    }

    fn start(&self) -> Result<PathBuf> {
        let mut state = self.state.lock().unwrap();
        state.installed = true;
        state.running = true;
        state.starts += 1;
        if let Some(home) = &state.home
            && let Some(address) = gateway::address::Address::load(home)?
        {
            let port = address.port;
            state
                .answering
                .insert(port, env!("CARGO_PKG_VERSION").to_string());
        }
        drop(state);
        self.path()
    }

    fn stop(&self) -> Result<bool> {
        let mut state = self.state.lock().unwrap();
        let was = state.installed || state.running;
        state.installed = false;
        state.running = false;
        state.stops += 1;
        state.answering.clear();
        Ok(was)
    }

    fn version_at(&self, port: u16) -> Option<String> {
        self.get().answering.get(&port).cloned()
    }

    fn port_free(&self, port: u16) -> bool {
        !self.get().taken.contains(&port)
    }
}

/// Gateway hooks that never reach the real Keychain, a browser, stdin or launchd.
pub fn gateway_hooks(service: Arc<FakeService>) -> gateway::Hooks {
    struct NoBrowser;
    impl gateway::Browser for NoBrowser {
        fn open(&self, _url: &str) -> Result<()> {
            anyhow::bail!("tests open no browser")
        }
    }
    struct NoInput;
    impl gateway::KeyInput for NoInput {
        fn read(&self, _interactive: bool) -> Result<String> {
            anyhow::bail!("tests read no stdin")
        }
    }
    gateway::Hooks {
        keychain: Arc::new(gateway::secrets::Memory::default()),
        browser: Arc::new(NoBrowser),
        input: Arc::new(NoInput),
        service,
    }
}

pub struct Home {
    _root: tempfile::TempDir,
    pub root: PathBuf,
    pub rt: claude::Runtime,
    /// The gateway's background service, as `rt` has it.
    pub service: Arc<FakeService>,
}

impl Home {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        let layout = claude::Layout {
            config_dir: path.join(".claude"),
            config_file: path.join(".claude.json"),
            desktop_dir: Some(path.join("Claude")),
            desktop_logs_dir: Some(path.join("Logs").join("Claude")),
            chatkeep_home: path.join("chatkeep"),
        };
        fs::create_dir_all(layout.projects_dir()).unwrap();
        let service = Arc::new(FakeService::default());
        service.with(|state| state.home = Some(layout.chatkeep_home.clone()));
        let rt = claude::Runtime {
            layout,
            dry_run: false,
            yes: true,
            quiet: true,
            interactive: false,
            cwd: path.clone(),
            processes: Arc::new(Processes(Vec::new())),
            cache: true,
            fresh: false,
            session_account: None,
            gateway: gateway_hooks(service.clone()),
        };
        Self {
            _root: root,
            root: path,
            rt,
            service,
        }
    }

    /// `name` under the fake home, `/`-separated, with the platform's own separator.
    pub fn path(&self, name: &str) -> PathBuf {
        name.split('/')
            .fold(self.root.clone(), |path, part| path.join(part))
    }

    pub fn folder(&self, name: &str) -> PathBuf {
        let dir = self.path(name);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub fn project_dir(&self, path: &Path) -> PathBuf {
        self.rt
            .layout
            .projects_dir()
            .join(project_slug(&path.to_string_lossy()))
    }

    /// A session started in `path`, with one subagent and a memory file mentioning the path.
    pub fn session(&self, path: &Path, id: &str) {
        let dir = self.project_dir(path);
        let cwd = path.to_string_lossy();
        let lines = [
            json!({"type": "user", "cwd": cwd, "sessionId": id, "message": {"content": format!("edit {cwd}/src/main.rs")}}),
            json!({"type": "custom-title", "customTitle": "Work", "sessionId": id}),
            json!({"type": "assistant", "cwd": cwd, "sessionId": id, "message": {"content": format!("see {cwd}-old and {cwd}/README")}}),
        ];
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        fs::create_dir_all(dir.join(id).join("subagents")).unwrap();
        fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
        fs::write(
            dir.join(id).join("subagents").join("agent-a1.jsonl"),
            format!("{}\n", json!({"cwd": cwd, "isSidechain": true})),
        )
        .unwrap();
    }

    /// A session with exactly these transcript lines.
    pub fn transcript(&self, path: &Path, id: &str, lines: &[Value]) -> PathBuf {
        let dir = self.project_dir(path);
        fs::create_dir_all(&dir).unwrap();
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let file = dir.join(format!("{id}.jsonl"));
        fs::write(&file, text).unwrap();
        file
    }

    /// Ids of the sessions the project of `path` holds, sorted.
    pub fn session_ids(&self, path: &Path) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(self.project_dir(path))
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| {
                        entry
                            .file_name()
                            .to_str()
                            .and_then(|name| name.strip_suffix(".jsonl"))
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        ids
    }

    /// The desktop app's entries of one account, parsed, sorted by file name.
    pub fn desktop_entries(&self, account: &str, organization: &str) -> Vec<Value> {
        let dir = self
            .rt
            .layout
            .desktop_sessions_dir()
            .unwrap()
            .join(account)
            .join(organization);
        let mut files: Vec<PathBuf> = fs::read_dir(dir)
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        files.sort();
        files
            .iter()
            .map(|file| serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap())
            .collect()
    }

    /// A desktop app entry under any account, with the fields an account owns.
    pub fn desktop_entry(
        &self,
        account: &str,
        organization: &str,
        name: &str,
        cli: &str,
        cwd: &Path,
    ) -> PathBuf {
        let dir = self
            .rt
            .layout
            .desktop_sessions_dir()
            .unwrap()
            .join(account)
            .join(organization);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("local_{name}.json"));
        fs::write(
            &file,
            serde_json::to_string(&json!({
                "sessionId": format!("local_{name}"),
                "cliSessionId": cli,
                "cwd": cwd.to_string_lossy(),
                "originCwd": cwd.to_string_lossy(),
                "title": format!("Chat {name}"),
                "bridgeSessionIds": ["session_remote"],
                "remoteMcpServersConfig": [{"name": "mail"}]
            }))
            .unwrap(),
        )
        .unwrap();
        file
    }

    /// Which account the desktop app is signed in with.
    pub fn signed_in(&self, account: &str) {
        let dir = self.rt.layout.desktop_dir.clone().unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("config.json"),
            json!({"lastKnownAccountUuid": account}).to_string(),
        )
        .unwrap();
    }

    /// The desktop app runs as process `pid` since `started` (seconds since 1970), signed in
    /// with `account`: what its settings say while it runs.
    pub fn app_started(&mut self, pid: u32, account: &str, started: i64) {
        let dir = self.rt.layout.desktop_dir.clone().unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("config.json"),
            json!({
                "lastKnownAccountUuid": account,
                "updaterRunningInstance": {
                    "pid": pid,
                    "bootEpochMs": 1,
                    "appVersion": "18.0.0",
                    "launchedEpochMs": started * 1000 + 642,
                },
            })
            .to_string(),
        )
        .unwrap();
        self.rt.processes = Arc::new(Processes(vec![process(pid, DESKTOP_APP)]));
    }

    /// The desktop app runs as process `pid` since `started`, signed in with `account`, and
    /// notes its start the way newer apps do: in a file of its own, not in its settings.
    pub fn app_started_with_mark(&mut self, pid: u32, account: &str, started: i64) {
        self.signed_in(account);
        self.app_mark(
            &json!({
                "pid": pid,
                "bootEpochMs": 1,
                "appVersion": "18.57950.1",
                "launchedEpochMs": started * 1000 + 642,
            })
            .to_string(),
        );
        self.rt.processes = Arc::new(Processes(vec![process(pid, DESKTOP_APP)]));
    }

    /// Write the file in which newer apps note their start: `text` as it is.
    pub fn app_mark(&self, text: &str) {
        let dir = self.rt.layout.desktop_dir.clone().unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mark-updaterRunningInstance"), text).unwrap();
    }

    /// Write the app's log file `name` (`main.log`, `main1.log`): one line per entry, with
    /// the time it was written in seconds since 1970, the way the app writes it.
    pub fn app_log(&self, name: &str, lines: &[(i64, String)]) {
        use chrono::TimeZone;
        let dir = self.rt.layout.desktop_logs_dir.clone().unwrap();
        fs::create_dir_all(&dir).unwrap();
        let text: String = lines
            .iter()
            .map(|(at, line)| {
                let stamp = chrono::Local
                    .timestamp_opt(*at, 0)
                    .unwrap()
                    .format("%Y-%m-%d %H:%M:%S");
                format!("{stamp} [info] {line}\n")
            })
            .collect();
        fs::write(dir.join(name), text).unwrap();
    }

    /// The lines the app logs when it loads `organization` of `account`, as it writes them.
    pub fn load_lines(&self, account: &str, organization: &str) -> Vec<String> {
        let root = self.rt.layout.desktop_dir.clone().unwrap();
        let chats = root
            .join("claude-code-sessions")
            .join(account)
            .join(organization);
        let agents = root
            .join("local-agent-mode-sessions")
            .join(account)
            .join(organization);
        vec![
            format!(
                "[LocalSessionManager] Initialization succeeded \u{2014} accountId={account}, orgId={organization}, existingSessions=0"
            ),
            format!("Loaded 0 persisted sessions from {}", agents.display()),
            format!(
                "[ScheduledTasks] Initialized {{ accountId: '{account}', orgId: '{organization}' }}"
            ),
            format!(
                "[CCDScheduledTasks] Initialized {{ accountId: '{account}', orgId: '{organization}' }}"
            ),
            format!(
                "Loaded 3 persisted sessions from {} (2 archived deferred, 2 of them unopened; hint used)",
                chats.display()
            ),
        ]
    }

    /// The lines the app logs when it starts to switch from one organization to another.
    pub fn switch_lines(from: &str, to: &str) -> Vec<String> {
        vec![
            format!(
                "[LocalAgentModeSessionManager] Org changed from {from} to {to}, reinitializing sessions"
            ),
            format!(
                "[LocalSessionManager] Org changed from {from} to {to}, reinitializing sessions"
            ),
            "[CCDScheduledTasks] Reset".to_string(),
        ]
    }

    /// A line an earlier run of the app left in its log. With it the log shows everything the
    /// app did since it started.
    pub fn earlier_run() -> (i64, String) {
        (APP_START - 3600, "App is quitting".to_string())
    }

    /// The desktop app runs and has `organization` of `account` open: its settings and its
    /// log both say so.
    pub fn app_open_with(&mut self, account: &str, organization: &str) {
        self.app_started(7, account, APP_START);
        let mut lines = vec![Self::earlier_run()];
        lines.extend(
            self.load_lines(account, organization)
                .into_iter()
                .map(|line| (APP_START + 1, line)),
        );
        self.app_log("main.log", &lines);
    }

    pub fn memory(&self, path: &Path, name: &str, text: &str) {
        let dir = self.project_dir(path).join("memory");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(name), text).unwrap();
    }

    pub fn config(&self, value: Value) {
        fs::write(
            &self.rt.layout.config_file,
            serde_json::to_string_pretty(&value).unwrap(),
        )
        .unwrap();
    }

    pub fn read_config(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.rt.layout.config_file).unwrap()).unwrap()
    }

    pub fn prompts(&self, lines: &[Value]) {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        fs::write(self.rt.layout.prompt_history(), text).unwrap();
    }

    pub fn desktop_session(&self, name: &str, cli: &str, cwd: &Path) -> PathBuf {
        let dir = self
            .rt
            .layout
            .desktop_sessions_dir()
            .unwrap()
            .join(ACCOUNT)
            .join(ORG);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("local_{name}.json"));
        let cwd = cwd.to_string_lossy();
        fs::write(
            &file,
            serde_json::to_string(&json!({
                "sessionId": format!("local_{name}"),
                "cliSessionId": cli,
                "cwd": cwd,
                "originCwd": cwd,
                "title": "Desk",
                "writtenBranches": [format!("{cwd}\u{0}main")]
            }))
            .unwrap(),
        )
        .unwrap();
        file
    }

    pub fn live(&mut self, pid: u32, cwd: &Path, exe: &str) {
        let dir = self.rt.layout.live_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{pid}.json")),
            json!({"pid": pid, "sessionId": SESSION, "cwd": cwd, "name": "Busy"}).to_string(),
        )
        .unwrap();
        self.rt.processes = Arc::new(Processes(vec![process(pid, exe)]));
    }

    pub fn running(&mut self, processes: Vec<ProcessInfo>) {
        self.rt.processes = Arc::new(Processes(processes));
    }

    pub fn mv(&self, from: &Path, to: &Path) -> Result<chatkeep::engine::Report> {
        let pairs = [(
            from.to_string_lossy().into_owned(),
            to.to_string_lossy().into_owned(),
        )];
        let (plans, report) = ops::plan_move(&self.rt, &pairs, None, false, false)?;
        ops::execute_move(&self.rt, plans, report)
    }

    /// Every file under the fake home, with its bytes, to prove a run changed nothing.
    pub fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        collect(&self.root, &mut out);
        out.retain(|(path, _)| !path.starts_with(self.root.join("chatkeep")));
        out.sort();
        out
    }
}

fn collect(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.push((path.clone(), Vec::new()));
            collect(&path, out);
        } else {
            out.push((path.clone(), fs::read(&path).unwrap()));
        }
    }
}

/// `text` as it reads inside a JSON string: on Windows every `\\` of a path is doubled there.
pub fn in_json(text: &str) -> String {
    let quoted = serde_json::to_string(text).unwrap();
    quoted[1..quoted.len() - 1].to_string()
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}
