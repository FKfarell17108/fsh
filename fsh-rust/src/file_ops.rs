//! Copy, move and rename with a log that makes them undoable (port of
//! fileOps.ts).
//!
//! Log file: `~/.fsh_fileops.json`, newest first, at most 200 entries, in the
//! same JSON the TypeScript version writes.
//!
//! Safer than the original in three places: a directory cannot be copied or
//! moved into itself, symlinks are copied as links rather than followed, and
//! a move only falls back to copy-and-delete when the rename failed because
//! the target is on another filesystem.

use crate::activity::log_event;
use crate::shell::home_dir;
use crate::util::{self, homify, io_error_text, json_escape, make_id, now_ms};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAX_LOG: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub struct FileOp {
    pub id: String,
    /// "copy", "cut", "move" or "rename".
    pub kind: String,
    pub src_path: String,
    pub src_name: String,
    pub dest_path: String,
    pub dest_name: String,
    pub is_dir: bool,
    pub timestamp: u64,
    /// "pending", "done" or "error".
    pub status: String,
    pub error: Option<String>,
}

fn log_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_fileops.json")
}

pub fn parse(text: &str) -> Vec<FileOp> {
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
        .map(|item| FileOp {
            id: field(item, "id"),
            kind: field(item, "kind"),
            src_path: field(item, "srcPath"),
            src_name: field(item, "srcName"),
            dest_path: field(item, "destPath"),
            dest_name: field(item, "destName"),
            is_dir: item.get("isDir").and_then(Value::as_bool).unwrap_or(false),
            timestamp: item.get("timestamp").and_then(Value::as_u64).unwrap_or(0),
            status: field(item, "status"),
            error: item.get("error").and_then(Value::as_str).map(str::to_string),
        })
        .collect()
}

pub fn serialize(ops: &[FileOp]) -> String {
    if ops.is_empty() {
        return "[]".to_string();
    }
    let items: Vec<String> = ops
        .iter()
        .map(|op| {
            let mut s = format!(
                "  {{\n    \"id\": \"{}\",\n    \"kind\": \"{}\",\n    \"srcPath\": \"{}\",\n    \"srcName\": \"{}\",\n    \"destPath\": \"{}\",\n    \"destName\": \"{}\",\n    \"isDir\": {},\n    \"timestamp\": {},\n    \"status\": \"{}\"",
                json_escape(&op.id),
                json_escape(&op.kind),
                json_escape(&op.src_path),
                json_escape(&op.src_name),
                json_escape(&op.dest_path),
                json_escape(&op.dest_name),
                op.is_dir,
                op.timestamp,
                json_escape(&op.status)
            );
            if let Some(error) = &op.error {
                s.push_str(&format!(",\n    \"error\": \"{}\"", json_escape(error)));
            }
            s.push_str("\n  }");
            s
        })
        .collect();
    format!("[\n{}\n]", items.join(",\n"))
}

pub fn load_log() -> Vec<FileOp> {
    match std::fs::read_to_string(log_file()) {
        Ok(text) => parse(&text),
        Err(_) => Vec::new(),
    }
}

fn save_log(ops: &[FileOp]) {
    let _ = std::fs::write(log_file(), serialize(ops));
}

/// Removes the given entries from the log.
pub fn remove_ops(ids: &[String]) {
    let mut ops = load_log();
    ops.retain(|op| !ids.contains(&op.id));
    save_log(&ops);
}

/// Adds the finished operation to the log and returns its error, if any.
fn record(mut op: FileOp, result: Result<(), String>) -> Option<String> {
    match &result {
        Ok(()) => op.status = "done".to_string(),
        Err(e) => {
            op.status = "error".to_string();
            op.error = Some(e.clone());
        }
    }
    let mut ops = load_log();
    ops.insert(0, op);
    ops.truncate(MAX_LOG);
    save_log(&ops);
    result.err()
}

fn new_op(kind: &str, src: &str, dest: &str) -> FileOp {
    FileOp {
        id: make_id(),
        kind: kind.to_string(),
        src_path: src.to_string(),
        src_name: util::base_name(src),
        dest_path: dest.to_string(),
        dest_name: util::base_name(dest),
        // A symlink to a directory counts as a file: it is copied and moved
        // as a link.
        is_dir: std::fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false),
        timestamp: now_ms(),
        status: "pending".to_string(),
        error: None,
    }
}

/// True when `dest` is `src` itself or lies inside it.
fn is_inside(src: &str, dest: &str) -> bool {
    dest == src || dest.starts_with(&format!("{}/", src.trim_end_matches('/')))
}

fn check_not_inside(op: &FileOp, verb: &str) -> Result<(), String> {
    if op.is_dir && is_inside(&op.src_path, &op.dest_path) {
        Err(format!("cannot {} a directory into itself", verb))
    } else {
        Ok(())
    }
}

fn arrow(src: &str, dest: &str) -> String {
    format!("{}  →  {}", homify(src), homify(dest))
}

/// Copies `src` to `dest`. Returns an error message, or None on success.
pub fn exec_copy(src: &str, dest: &str) -> Option<String> {
    let op = new_op("copy", src, dest);
    let result = check_not_inside(&op, "copy").and_then(|()| {
        util::copy_recursive(Path::new(src), Path::new(dest)).map_err(|e| io_error_text(&e))
    });
    if result.is_ok() {
        log_event("copy", &op.src_name, &arrow(src, dest));
    }
    record(op, result)
}

/// Moves `src` to `dest`. Returns an error message, or None on success.
pub fn exec_move(src: &str, dest: &str) -> Option<String> {
    let op = new_op("move", src, dest);
    let result = check_not_inside(&op, "move").and_then(|()| {
        util::move_path(Path::new(src), Path::new(dest)).map_err(|e| io_error_text(&e))
    });
    if result.is_ok() {
        log_event("move", &op.src_name, &arrow(src, dest));
    }
    record(op, result)
}

/// Renames `src` to `new_name` in the same directory. The caller checks that
/// the new name is free.
pub fn exec_rename(src: &str, new_name: &str) -> Option<String> {
    let dir = util::parent_of(src);
    let dest = util::join_path(&dir, new_name);
    let op = new_op("rename", src, &dest);
    let result = if new_name.contains('/') {
        Err("a name cannot contain '/'".to_string())
    } else if util::path_exists(&dest) {
        Err(format!("'{}' already exists", new_name))
    } else {
        std::fs::rename(src, &dest).map_err(|e| io_error_text(&e))
    };
    if result.is_ok() {
        log_event(
            "rename",
            &op.src_name,
            &format!("{}  →  {}  (in {})", op.src_name, new_name, homify(&dir)),
        );
    }
    record(op, result)
}

/// A path in `dest_dir` for `name` that is not taken yet: "name", then
/// "name (1)", "name (2)" and so on, keeping the extension.
pub fn unique_dest(dest_dir: &str, name: &str) -> String {
    let (base, ext) = util::split_ext(name);
    let mut candidate = util::join_path(dest_dir, name);
    let mut i = 1;
    while util::path_exists(&candidate) {
        candidate = util::join_path(dest_dir, &format!("{} ({}){}", base, i, ext));
        i += 1;
    }
    candidate
}

#[derive(Clone)]
pub struct ClipItem {
    pub path: String,
    pub name: String,
}

/// What Copy or Cut picked up, waiting for Paste. It outlives the browser, so
/// items can be copied in one `ls` session and pasted in the next.
#[derive(Clone)]
pub struct Clipboard {
    pub cut: bool,
    pub label: String,
    pub items: Vec<ClipItem>,
}

static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);

pub fn clipboard() -> Option<Clipboard> {
    CLIPBOARD.lock().ok().and_then(|c| c.clone())
}

pub fn set_clipboard(clip: Option<Clipboard>) {
    if let Ok(mut c) = CLIPBOARD.lock() {
        *c = clip;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_the_typescript_format() {
        let text = r#"[
  {
    "id": "abc1",
    "kind": "copy",
    "srcPath": "/a/x.txt",
    "srcName": "x.txt",
    "destPath": "/b/x.txt",
    "destName": "x.txt",
    "isDir": false,
    "timestamp": 1700000000000,
    "status": "done"
  },
  {
    "id": "abc2",
    "kind": "move",
    "srcPath": "/a/y",
    "srcName": "y",
    "destPath": "/b/y",
    "destName": "y",
    "isDir": true,
    "timestamp": 1700000000001,
    "status": "error",
    "error": "boom"
  }
]"#;
        let ops = parse(text);
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[1].error.as_deref(), Some("boom"));
        assert_eq!(serialize(&ops), text);
    }

    #[test]
    fn a_directory_is_inside_itself() {
        assert!(is_inside("/a/b", "/a/b"));
        assert!(is_inside("/a/b", "/a/b/c"));
        assert!(!is_inside("/a/b", "/a/bc"));
    }

    #[test]
    fn unique_names_keep_the_extension() {
        let dir = std::env::temp_dir().join(format!("fsh_ops_{}", make_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        assert_eq!(unique_dest(&d, "a.txt"), format!("{}/a.txt", d));
        std::fs::write(dir.join("a.txt"), "").unwrap();
        assert_eq!(unique_dest(&d, "a.txt"), format!("{}/a (1).txt", d));
        std::fs::write(dir.join("a (1).txt"), "").unwrap();
        assert_eq!(unique_dest(&d, "a.txt"), format!("{}/a (2).txt", d));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
