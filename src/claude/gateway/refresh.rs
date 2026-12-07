//! Ask connectors for their tools and keep the lists, so the MCP server answers `tools/list`
//! from the store at once.

use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

use super::Ctx;
use super::mcp::{Failure, Remote};
use super::store::{self, Connector, Store};

/// How long a refresh waits for one server.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// More pages than this is a server that never stops.
const PAGES: usize = 50;

/// What one refresh did.
#[derive(Debug, Clone)]
pub struct Refreshed {
    pub key: String,
    pub name: String,
    /// How many tools it has now; `None` when it failed.
    pub tools: Option<usize>,
    pub failure: Option<Failure>,
}

impl Refreshed {
    pub fn error(&self) -> Option<String> {
        self.failure
            .as_ref()
            .map(|failure| failure.sentence(&self.name))
    }
}

/// Every tool of the server, page by page.
pub fn list_tools(remote: &Remote) -> Result<Vec<Value>, Failure> {
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..PAGES {
        let params = match &cursor {
            Some(cursor) => json!({"cursor": cursor}),
            None => json!({}),
        };
        let page = remote.request("tools/list", params)?;
        let listed = page
            .get("tools")
            .and_then(Value::as_array)
            .ok_or(Failure::Unreadable)?;
        tools.extend(
            listed
                .iter()
                .filter(|tool| tool.get("name").and_then(Value::as_str).is_some())
                .cloned(),
        );
        cursor = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty())
            .map(str::to_string);
        if cursor.is_none() {
            return Ok(tools);
        }
    }
    Err(Failure::Unreadable)
}

/// Refresh one connector through `remote` and write down what it said.
pub fn refresh_with(ctx: &Ctx, remote: &Remote) -> Refreshed {
    let listed = list_tools(remote);
    let _ = Store::update(&ctx.home, |store| {
        if let Ok(connector) = store.find_mut(&remote.key) {
            match &listed {
                Ok(tools) => {
                    connector.tools = tools.clone();
                    connector.tools_read_at = Some(store::now());
                    connector.last_error = None;
                }
                Err(failure) => {
                    let sentence = failure.sentence(&connector.name);
                    connector.fail(failure.reason(), sentence);
                }
            }
        }
        Ok(())
    });
    Refreshed {
        key: remote.key.clone(),
        name: remote.name.clone(),
        tools: listed.as_ref().ok().map(Vec::len),
        failure: listed.err(),
    }
}

/// Refresh `connectors` side by side: one slow server does not hold up the others.
pub fn refresh_all(ctx: &Ctx, connectors: Vec<Connector>) -> Vec<Refreshed> {
    let handles: Vec<_> = connectors
        .into_iter()
        .map(|connector| {
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let remote = Arc::new(Remote::new(&ctx, &connector, TIMEOUT));
                refresh_with(&ctx, &remote)
            })
        })
        .collect();
    handles
        .into_iter()
        .filter_map(|handle| handle.join().ok())
        .collect()
}
