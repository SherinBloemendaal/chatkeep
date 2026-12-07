//! `gateway serve`: the MCP server the Claude app starts, over stdin and stdout. It answers
//! `initialize` and `tools/list` at once, from the store: neither waits for a server or for
//! the Keychain, because the app gives up on a server that is slow to start. Calls run side
//! by side, each on its own thread. Nothing but protocol messages goes to stdout.
//!
//! The protocol itself is [`Core`]: the catalog, the watcher of the store, the background
//! refresh and the answers. It writes nowhere; a transport (stdio here, HTTP in `endpoint`)
//! decides where an answer and a `notifications/tools/list_changed` go.

use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime};

use super::Ctx;
use super::mcp::Remote;
use super::names::{self, Entry};
use super::refresh;
use super::store::{self, Connector, Store};

/// The MCP versions this server speaks; it answers with the client's when it knows it.
pub const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const LATEST: &str = "2025-06-18";

const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Clone)]
pub struct Settings {
    /// How often the store is looked at for changes.
    pub watch: Duration,
    /// How often the lists are checked for age; `None`: never refresh in the background.
    pub refresh_every: Option<Duration>,
    /// How old a list may get before the background refresh asks again.
    pub stale_after: Duration,
    /// How long one call may take.
    pub call_timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            watch: Duration::from_secs(2),
            refresh_every: Some(Duration::from_secs(60)),
            stale_after: Duration::from_secs(10 * 60),
            call_timeout: Duration::from_secs(5 * 60),
        }
    }
}

/// What `tools/list` answers, and where a call goes.
#[derive(Default)]
struct Catalog {
    entries: Vec<Entry>,
    connectors: Vec<Connector>,
}

impl Catalog {
    fn of(store: Store) -> Self {
        Self {
            entries: names::catalog(&store),
            connectors: store.connectors,
        }
    }

    fn definitions(&self) -> Vec<Value> {
        self.entries
            .iter()
            .map(|entry| entry.definition.clone())
            .collect()
    }
}

/// Where a transport wants a message the server sends by itself.
pub type Notify = Box<dyn Fn(&Value) + Send + Sync>;

struct Shared {
    ctx: Ctx,
    notify: Notify,
    /// Whether `list_changed` waits until the client said it is initialized.
    gated: bool,
    catalog: RwLock<Catalog>,
    remotes: Mutex<HashMap<String, Arc<Remote>>>,
    refreshing: Mutex<BTreeSet<String>>,
    initialized: AtomicBool,
    stop: AtomicBool,
    settings: Settings,
}

/// A JSON-RPC answer to request `id`.
fn answer(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// A JSON-RPC error for request `id`.
pub fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

impl Shared {
    fn catalog(&self) -> std::sync::RwLockReadGuard<'_, Catalog> {
        self.catalog
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The client for `connector`, made again when its address or sign-in kind changed.
    fn remote(&self, connector: &Connector) -> Arc<Remote> {
        let mut remotes = self
            .remotes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(remote) = remotes.get(&connector.key)
            && remote.same(connector)
        {
            return remote.clone();
        }
        let remote = Arc::new(Remote::new(
            &self.ctx,
            connector,
            self.settings.call_timeout,
        ));
        remotes.insert(connector.key.clone(), remote.clone());
        remote
    }

    fn sleep(&self, total: Duration) -> bool {
        let step = Duration::from_millis(50);
        let mut slept = Duration::ZERO;
        while slept < total {
            if self.stop.load(Ordering::SeqCst) {
                return false;
            }
            std::thread::sleep(step.min(total - slept));
            slept += step;
        }
        !self.stop.load(Ordering::SeqCst)
    }
}

/// What the store file looks like from outside: it changed when this did.
fn signature(ctx: &Ctx) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(store::path(&ctx.home)).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn load(ctx: &Ctx) -> Option<Store> {
    match Store::load(&ctx.home) {
        Ok(store) => Some(store),
        Err(_) => {
            eprintln!(
                "chatkeep: the list of gateway connectors cannot be read; it is left as it was."
            );
            None
        }
    }
}

/// What a transport does with one message of the client.
pub enum Step {
    /// Answer with this at once.
    Reply(Value),
    /// The message could not be read as one request or notification: answer with this error.
    Refused(Value),
    /// A notification, or an answer of the client: nothing to send back.
    Quiet,
    /// A tool call: answer with [`Core::call`], which may take as long as the connector does.
    Call { id: Value, params: Value },
}

/// The MCP server without a transport. Clones share one server.
#[derive(Clone)]
pub struct Core {
    shared: Arc<Shared>,
}

impl Core {
    /// Read the store and start the watcher and the background refresh. `notify` gets
    /// `notifications/tools/list_changed`; with `gated`, only after the client said it is
    /// initialized.
    pub fn start(ctx: Ctx, settings: Settings, gated: bool, notify: Notify) -> Core {
        let mut seen = signature(&ctx);
        let catalog = Catalog::of(load(&ctx).unwrap_or_default());
        let shared = Arc::new(Shared {
            ctx,
            notify,
            gated,
            catalog: RwLock::new(catalog),
            remotes: Mutex::new(HashMap::new()),
            refreshing: Mutex::new(BTreeSet::new()),
            initialized: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            settings,
        });
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                while shared.sleep(shared.settings.watch) {
                    let now = signature(&shared.ctx);
                    if now == seen {
                        continue;
                    }
                    seen = now;
                    watch(&shared);
                }
            });
        }
        if let Some(every) = shared.settings.refresh_every {
            let shared = shared.clone();
            std::thread::spawn(move || {
                loop {
                    refresh_stale(&shared);
                    if !shared.sleep(every) {
                        break;
                    }
                }
            });
        }
        Core { shared }
    }

    /// What to do with one message of the client.
    pub fn step(&self, text: &str) -> Step {
        step(&self.shared, text)
    }

    /// Run a tool call and give its answer.
    pub fn call(&self, id: Value, params: &Value) -> Value {
        call(&self.shared, id, params)
    }

    /// End the watcher and the background refresh.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

fn write_line(out: &Mutex<Box<dyn Write + Send>>, message: &Value) {
    let mut out = out
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A client that is gone cannot be told; the read loop ends on its own.
    let _ = writeln!(out, "{message}");
    let _ = out.flush();
}

/// Serve MCP on `input` and `output` until `input` closes.
pub fn serve(
    ctx: Ctx,
    input: impl BufRead,
    output: impl Write + Send + 'static,
    settings: Settings,
) {
    let out: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(Box::new(output)));
    let notify = {
        let out = out.clone();
        Box::new(move |message: &Value| write_line(&out, message))
    };
    let core = Core::start(ctx, settings, true, notify);
    for line in input.lines() {
        let Ok(line) = line else {
            break;
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match core.step(line) {
            Step::Reply(message) | Step::Refused(message) => write_line(&out, &message),
            Step::Quiet => {}
            Step::Call { id, params } => {
                let core = core.clone();
                let out = out.clone();
                std::thread::spawn(move || write_line(&out, &core.call(id, &params)));
            }
        }
    }
    core.stop();
}

/// Read the store again; when what Claude gets changed, say so.
fn watch(shared: &Arc<Shared>) {
    let Some(store) = load(&shared.ctx) else {
        return;
    };
    let fresh = Catalog::of(store);
    let changed = {
        let mut catalog = shared
            .catalog
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let changed = catalog.definitions() != fresh.definitions();
        *catalog = fresh;
        changed
    };
    if changed && (!shared.gated || shared.initialized.load(Ordering::SeqCst)) {
        (shared.notify)(&json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
    }
}

/// Ask again, each on its own thread, the connectors that are listed and whose list is
/// older than `stale_after`. The answers go to the store; the watcher takes them from there.
fn refresh_stale(shared: &Arc<Shared>) {
    let stale_after = shared.settings.stale_after;
    let due: Vec<Connector> = shared
        .catalog()
        .connectors
        .iter()
        .filter(|connector| connector.listed())
        .filter(|connector| {
            connector
                .tools_read_at
                .as_deref()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .and_then(|at| {
                    let at = SystemTime::from(at);
                    SystemTime::now().duration_since(at).ok()
                })
                .is_none_or(|age| age >= stale_after)
        })
        .cloned()
        .collect();
    for connector in due {
        let started = shared
            .refreshing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(connector.key.clone());
        if !started {
            continue;
        }
        let shared = shared.clone();
        std::thread::spawn(move || {
            let remote = shared.remote(&connector);
            refresh::refresh_with(&shared.ctx, &remote);
            shared
                .refreshing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&connector.key);
        });
    }
}

fn step(shared: &Shared, text: &str) -> Step {
    let message: Value = match serde_json::from_str(text) {
        Ok(message) => message,
        Err(_) => return Step::Refused(error(Value::Null, PARSE_ERROR, "Parse error")),
    };
    let Some(object) = message.as_object() else {
        return Step::Refused(error(Value::Null, INVALID_REQUEST, "Invalid Request"));
    };
    let id = object.get("id").cloned();
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        // An answer of the client to a request: this server sends none, so there is nothing
        // to match it with.
        if id.is_none() {
            return Step::Refused(error(Value::Null, INVALID_REQUEST, "Invalid Request"));
        }
        return Step::Quiet;
    };
    let Some(id) = id else {
        if method == "notifications/initialized" {
            shared.initialized.store(true, Ordering::SeqCst);
        }
        return Step::Quiet;
    };
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|asked| VERSIONS.contains(asked))
                .unwrap_or(LATEST);
            Step::Reply(answer(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": true}},
                    "serverInfo": {
                        "name": "chatkeep",
                        "title": "Chatkeep",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            ))
        }
        "ping" => Step::Reply(answer(id, json!({}))),
        "tools/list" => {
            shared.initialized.store(true, Ordering::SeqCst);
            let tools = shared.catalog().definitions();
            Step::Reply(answer(id, json!({"tools": tools})))
        }
        "tools/call" => Step::Call { id, params },
        _ => Step::Reply(error(id, METHOD_NOT_FOUND, "Method not found")),
    }
}

fn call(shared: &Shared, id: Value, params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return error(id, INVALID_PARAMS, "The call names no tool.");
    };
    let found = {
        let catalog = shared.catalog();
        catalog
            .entries
            .iter()
            .find(|entry| entry.exposed == name)
            .and_then(|entry| {
                catalog
                    .connectors
                    .iter()
                    .find(|connector| connector.key == entry.connector)
                    .map(|connector| (entry.tool.clone(), connector.clone()))
            })
    };
    let Some((tool, connector)) = found else {
        return error(id, INVALID_PARAMS, &format!("Unknown tool: {name}"));
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let remote = shared.remote(&connector);
    match remote.request("tools/call", json!({"name": tool, "arguments": arguments})) {
        Ok(result) => {
            // The connector works again: an older failure no longer stands.
            if connector.last_error.is_some() {
                let _ = Store::update(&shared.ctx.home, |store| {
                    if let Ok(kept) = store.find_mut(&connector.key)
                        && kept.state == store::State::Ready
                    {
                        kept.last_error = None;
                    }
                    Ok(())
                });
            }
            answer(id, result)
        }
        Err(failure) => {
            let sentence = failure.sentence(&connector.name);
            if failure.of_connector() {
                let _ = Store::update(&shared.ctx.home, |store| {
                    if let Ok(kept) = store.find_mut(&connector.key) {
                        kept.fail(failure.reason(), sentence.clone());
                    }
                    Ok(())
                });
            }
            answer(
                id,
                json!({"content": [{"type": "text", "text": sentence}], "isError": true}),
            )
        }
    }
}
