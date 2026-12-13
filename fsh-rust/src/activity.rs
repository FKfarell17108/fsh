//! Activity log store (port of the storage half of generalHistory.ts).
//!
//! File: `~/.fsh_general_history.json`, newest first, at most 500 events,
//! the same JSON the TypeScript version writes. Every operation reloads the
//! file first, so two shells open at once do not overwrite each other's
//! events.

use crate::shell::home_dir;
use crate::util::{json_escape, make_id, now_ms};
use serde_json::Value;
use std::path::PathBuf;

const MAX_EVENTS: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub id: String,
    /// command | copy | move | rename | trash | restore | delete | empty_trash
    pub kind: String,
    pub label: String,
    pub detail: String,
    pub ts: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Category {
    Commands,
    FileMutations,
    TrashOps,
}

pub const CATEGORIES: [Category; 3] = [Category::Commands, Category::FileMutations, Category::TrashOps];

impl Category {
    pub fn of(kind: &str) -> Category {
        match kind {
            "command" => Category::Commands,
            "trash" | "restore" | "delete" | "empty_trash" => Category::TrashOps,
            _ => Category::FileMutations,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Category::Commands => "Commands",
            Category::FileMutations => "File & Folder Mutations",
            Category::TrashOps => "Trash Operations",
        }
    }

    pub fn empty_text(self) -> &'static str {
        match self {
            Category::Commands => "no commands yet",
            Category::FileMutations => "no file operations yet",
            Category::TrashOps => "no trash activity yet",
        }
    }

    /// SGR colour code for the category.
    pub fn color(self) -> &'static str {
        match self {
            Category::Commands => "32",
            Category::FileMutations => "36",
            Category::TrashOps => "33",
        }
    }
}

fn log_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_general_history.json")
}

pub fn parse(text: &str) -> Vec<Event> {
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let items = match value.as_array() {
        Some(a) => a,
        None => return Vec::new(),
    };
    let field = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    items
        .iter()
        .filter(|item| item.get("kind").and_then(Value::as_str).is_some())
        .map(|item| Event {
            id: field(item, "id"),
            kind: field(item, "kind"),
            label: field(item, "label"),
            detail: field(item, "detail"),
            ts: item.get("ts").and_then(Value::as_u64).unwrap_or(0),
        })
        .collect()
}

pub fn serialize(events: &[Event]) -> String {
    if events.is_empty() {
        return "[]".to_string();
    }
    let items: Vec<String> = events
        .iter()
        .map(|e| {
            format!(
                "  {{\n    \"id\": \"{}\",\n    \"kind\": \"{}\",\n    \"label\": \"{}\",\n    \"detail\": \"{}\",\n    \"ts\": {}\n  }}",
                json_escape(&e.id),
                json_escape(&e.kind),
                json_escape(&e.label),
                json_escape(&e.detail),
                e.ts
            )
        })
        .collect();
    format!("[\n{}\n]", items.join(",\n"))
}

pub fn load() -> Vec<Event> {
    match std::fs::read_to_string(log_file()) {
        Ok(text) => parse(&text),
        Err(_) => Vec::new(),
    }
}

pub fn save(events: &[Event]) {
    let _ = std::fs::write(log_file(), serialize(events));
}

/// Records an event at the top of the log. A repeated command replaces its
/// earlier entry instead of piling up.
pub fn log_event(kind: &str, label: &str, detail: &str) {
    let mut events = load();
    if kind == "command" {
        events.retain(|e| !(e.kind == "command" && e.label == label));
    }
    events.insert(
        0,
        Event {
            id: make_id(),
            kind: kind.to_string(),
            label: label.to_string(),
            detail: detail.to_string(),
            ts: now_ms(),
        },
    );
    events.truncate(MAX_EVENTS);
    save(&events);
}

pub fn delete_command_events(cmds: &[String]) {
    let mut events = load();
    events.retain(|e| !(e.kind == "command" && cmds.contains(&e.label)));
    save(&events);
}

pub fn delete_all_command_events() {
    let mut events = load();
    events.retain(|e| e.kind != "command");
    save(&events);
}

pub fn delete_by_ids(ids: &[String]) {
    let mut events = load();
    events.retain(|e| !ids.contains(&e.id));
    save(&events);
}

pub fn delete_category(cat: Category) {
    let mut events = load();
    events.retain(|e| Category::of(&e.kind) != cat);
    save(&events);
}

/// Drops command events whose command is no longer in the shell history.
pub fn prune_commands(live_cmds: &[&str]) -> Vec<Event> {
    let mut events = load();
    let before = events.len();
    events.retain(|e| e.kind != "command" || live_cmds.contains(&e.label.as_str()));
    if events.len() != before {
        save(&events);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_rewrites_the_typescript_format() {
        let text = r#"[
  {
    "id": "m1abcd",
    "kind": "rename",
    "label": "a.txt",
    "detail": "a.txt  →  b.txt  (in ~/x)",
    "ts": 1700000000000
  },
  {
    "id": "m0wxyz",
    "kind": "command",
    "label": "echo \"hi\"",
    "detail": "",
    "ts": 1699999999000
  }
]"#;
        let events = parse(text);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].label, "echo \"hi\"");
        assert_eq!(serialize(&events), text);
    }

    #[test]
    fn categories() {
        assert_eq!(Category::of("command"), Category::Commands);
        assert_eq!(Category::of("copy"), Category::FileMutations);
        assert_eq!(Category::of("empty_trash"), Category::TrashOps);
    }
}
