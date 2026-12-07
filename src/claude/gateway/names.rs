//! The names the clients of the gateway see: `<prefix>__<tool>`, the prefix made from the connector's name.
//! MCP clients accept a tool name of at most 64 characters from `[a-zA-Z0-9_-]`. A tool whose
//! name does not fit, or has other characters, keeps as much of its name as fits, with a short
//! mark of its whole name at the end, so two long names never become one.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

use super::store::{Connector, Store};

pub const MAX_NAME: usize = 64;
/// The longest prefix, so a tool name keeps most of the room.
pub const MAX_PREFIX: usize = 20;
const MARK: usize = 6;
const SEPARATOR: &str = "__";

fn allowed(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// `name` lowercase, with every run of other characters as one `_`, at most `MAX_PREFIX`
/// long. Never empty, and never holds `__`, so a prefix ends where the first `__` is.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.truncate(MAX_PREFIX);
    let out = out.trim_end_matches('_').to_string();
    if out.is_empty() {
        "connector".to_string()
    } else {
        out
    }
}

/// `base`, or `base_2`, `base_3` and on: the first that `taken` does not hold. The number
/// always fits within `MAX_PREFIX`.
pub fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| {
            let tail = format!("_{n}");
            let mut head = base.to_string();
            head.truncate(MAX_PREFIX - tail.len());
            format!("{}{tail}", head.trim_end_matches('_'))
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or_default()
}

/// The prefix of every connector, in the order of the store: two connectors with the same
/// name get `_2` and on, the one added first keeps the plain prefix.
pub fn prefixes(store: &Store) -> BTreeMap<String, String> {
    let mut used = BTreeSet::new();
    let mut out = BTreeMap::new();
    for connector in &store.connectors {
        let prefix = unique(&slug(&connector.name), |candidate| used.contains(candidate));
        used.insert(prefix.clone());
        out.insert(connector.key.clone(), prefix);
    }
    out
}

fn mark(tool: &str) -> String {
    Sha256::digest(tool.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()[..MARK]
        .to_string()
}

/// The marked form of `tool`: what fits of it, with only allowed characters, then `_` and a
/// mark of the whole name.
fn marked(prefix: &str, tool: &str) -> String {
    let room = MAX_NAME - prefix.len() - SEPARATOR.len() - 1 - MARK;
    let clean: String = tool
        .chars()
        .map(|c| if allowed(c) { c } else { '_' })
        .take(room)
        .collect();
    format!("{prefix}{SEPARATOR}{clean}_{}", mark(tool))
}

/// The name the clients see for `tool` of the connector with `prefix`.
pub fn exposed(prefix: &str, tool: &str) -> String {
    let plain = format!("{prefix}{SEPARATOR}{tool}");
    if !tool.is_empty() && tool.chars().all(allowed) && plain.len() <= MAX_NAME {
        plain
    } else {
        marked(prefix, tool)
    }
}

/// The names the clients see for every tool of one connector, by its name on the server. Two
/// tools that would get the same name both get the marked form.
pub fn tool_names(prefix: &str, connector: &Connector) -> Vec<(String, String)> {
    let names = connector.tool_names();
    let plain: Vec<String> = names.iter().map(|tool| exposed(prefix, tool)).collect();
    names
        .iter()
        .zip(&plain)
        .map(|(tool, name)| {
            let twice = plain.iter().filter(|other| *other == name).count() > 1;
            let name = if twice {
                marked(prefix, tool)
            } else {
                name.clone()
            };
            (tool.clone(), name)
        })
        .collect()
}

/// One tool as the clients see it, and where a call goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub exposed: String,
    pub connector: String,
    pub tool: String,
    /// The tool as the server gave it, with `name` set to `exposed`.
    pub definition: Value,
}

/// Every tool the clients get: of the connectors that are on and can be used, the tools that
/// are not switched off.
pub fn catalog(store: &Store) -> Vec<Entry> {
    let prefixes = prefixes(store);
    let mut entries = Vec::new();
    for connector in store.connectors.iter().filter(|c| c.listed()) {
        let Some(prefix) = prefixes.get(&connector.key) else {
            continue;
        };
        for (tool, exposed) in tool_names(prefix, connector) {
            if !connector.tool_enabled(&tool) {
                continue;
            }
            let Some(definition) = connector
                .tools
                .iter()
                .find(|item| item.get("name").and_then(Value::as_str) == Some(tool.as_str()))
            else {
                continue;
            };
            let mut definition = definition.clone();
            if let Some(object) = definition.as_object_mut() {
                object.insert("name".to_string(), Value::String(exposed.clone()));
            }
            entries.push(Entry {
                exposed,
                connector: connector.key.clone(),
                tool,
                definition,
            });
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::gateway::store::State;
    use crate::claude::gateway::store::tests::connector;
    use serde_json::json;

    fn valid(name: &str) -> bool {
        name.len() <= MAX_NAME && name.chars().all(allowed)
    }

    #[test]
    fn a_prefix_is_lowercase_with_underscores() {
        assert_eq!(slug("Linear"), "linear");
        assert_eq!(slug("Sentry EU (prod)"), "sentry_eu_prod");
        assert_eq!(slug("  --  "), "connector");
        assert_eq!(slug("Ünïcode Things"), "n_code_things");
        assert_eq!(slug("A very long connector name indeed").len(), 20);
        assert!(!slug("a  b").contains("__"));
    }

    #[test]
    fn two_connectors_with_one_name_get_their_own_prefix() {
        let store = Store {
            connectors: vec![connector("a", "Linear"), connector("b", "linear")],
            ..Store::default()
        };
        let prefixes = prefixes(&store);
        assert_eq!(prefixes["a"], "linear");
        assert_eq!(prefixes["b"], "linear_2");
        let long = "x".repeat(MAX_PREFIX);
        assert_eq!(unique(&long, |c| c == long).len(), MAX_PREFIX);
    }

    #[test]
    fn a_name_that_fits_stays_as_it_is() {
        assert_eq!(exposed("linear", "list_issues"), "linear__list_issues");
    }

    #[test]
    fn a_name_that_is_too_long_is_cut_and_marked() {
        let tool = "a_really_long_tool_name_that_goes_on_and_on_and_on_and_on_forever";
        let one = exposed("sentry", tool);
        let other = exposed("sentry", &format!("{tool}_and_more"));
        assert!(valid(&one), "{one}");
        assert_eq!(one.len(), MAX_NAME);
        assert!(one.starts_with("sentry__a_really_long"));
        assert_ne!(one, other);
        let prefix = "x".repeat(MAX_PREFIX);
        assert!(valid(&exposed(&prefix, tool)));
    }

    #[test]
    fn other_characters_are_replaced_and_marked() {
        let name = exposed("docs", "search.pages");
        assert!(valid(&name), "{name}");
        assert!(name.starts_with("docs__search_pages_"));
        assert_ne!(name, exposed("docs", "search_pages"));
        assert!(valid(&exposed("docs", "")));
    }

    #[test]
    fn the_catalog_holds_only_what_is_on_and_ready() {
        let mut on = connector("linear", "Linear");
        on.tools = vec![
            json!({"name": "list", "description": "List", "inputSchema": {"type": "object"}}),
            json!({"name": "delete", "inputSchema": {"type": "object"}}),
        ];
        on.disabled_tools = vec!["delete".into()];
        let mut off = connector("sentry", "Sentry");
        off.tools = vec![json!({"name": "issues"})];
        off.enabled = false;
        let mut signed_out = connector("plane", "Plane");
        signed_out.tools = vec![json!({"name": "issues"})];
        signed_out.state = State::SignInAgain;
        let store = Store {
            connectors: vec![on, off, signed_out],
            ..Store::default()
        };
        let entries = catalog(&store);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].exposed, "linear__list");
        assert_eq!(entries[0].tool, "list");
        assert_eq!(entries[0].definition["name"], "linear__list");
        assert_eq!(entries[0].definition["description"], "List");
    }
}
