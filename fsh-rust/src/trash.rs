//! Trash store (port of trash.ts).
//!
//! Trashed items live in `~/.fsh_trash/<id>`; `~/.fsh_trash/.meta.json`
//! records where each one came from, in the same JSON the TypeScript version
//! writes.

use crate::activity::log_event;
use crate::shell::home_dir;
use crate::util::{self, homify, io_error_text, json_escape, now_ms};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct TrashEntry {
    pub id: String,
    pub name: String,
    pub original_path: String,
    pub trashed_at: u64,
    pub is_dir: bool,
}

pub fn trash_dir() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_trash")
}

fn meta_file() -> PathBuf {
    trash_dir().join(".meta.json")
}

pub fn parse(text: &str) -> Vec<TrashEntry> {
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
        .filter(|item| item.get("id").and_then(Value::as_str).is_some())
        .map(|item| TrashEntry {
            id: field(item, "id"),
            name: field(item, "name"),
            original_path: field(item, "originalPath"),
            trashed_at: item.get("trashedAt").and_then(Value::as_u64).unwrap_or(0),
            is_dir: item.get("isDir").and_then(Value::as_bool).unwrap_or(false),
        })
        .collect()
}

pub fn serialize(entries: &[TrashEntry]) -> String {
    if entries.is_empty() {
        return "[]".to_string();
    }
    let items: Vec<String> = entries
        .iter()
        .map(|e| {
            format!(
                "  {{\n    \"id\": \"{}\",\n    \"name\": \"{}\",\n    \"originalPath\": \"{}\",\n    \"trashedAt\": {},\n    \"isDir\": {}\n  }}",
                json_escape(&e.id),
                json_escape(&e.name),
                json_escape(&e.original_path),
                e.trashed_at,
                e.is_dir
            )
        })
        .collect();
    format!("[\n{}\n]", items.join(",\n"))
}

pub fn load_meta() -> Vec<TrashEntry> {
    match std::fs::read_to_string(meta_file()) {
        Ok(text) => parse(&text),
        Err(_) => Vec::new(),
    }
}

fn save_meta(entries: &[TrashEntry]) -> std::io::Result<()> {
    std::fs::create_dir_all(trash_dir())?;
    std::fs::write(meta_file(), serialize(entries))
}

/// Moves a file or directory into the trash.
pub fn move_to_trash(full_path: &str) -> Result<(), String> {
    let err = |e: std::io::Error| io_error_text(&e);
    let src = Path::new(full_path);
    // A symlink is trashed as the link itself, so its own type is what counts.
    let is_dir = std::fs::symlink_metadata(src).map_err(err)?.is_dir();
    std::fs::create_dir_all(trash_dir()).map_err(err)?;

    let name = util::base_name(full_path);
    let now = now_ms();
    let mut id = format!("{}_{}", now, name);
    let mut n = 1;
    while trash_dir().join(&id).symlink_metadata().is_ok() {
        id = format!("{}-{}_{}", now, n, name);
        n += 1;
    }

    util::move_path(src, &trash_dir().join(&id)).map_err(err)?;

    let mut meta = load_meta();
    meta.insert(
        0,
        TrashEntry {
            id,
            name: name.clone(),
            original_path: full_path.to_string(),
            trashed_at: now,
            is_dir,
        },
    );
    save_meta(&meta).map_err(err)?;
    log_event("trash", &name, &homify(full_path));
    Ok(())
}

/// Path of a trashed item inside the trash directory.
pub fn item_path(entry: &TrashEntry) -> String {
    trash_dir().join(&entry.id).to_string_lossy().into_owned()
}

fn forget(id: &str) -> Result<(), String> {
    let mut meta = load_meta();
    meta.retain(|e| e.id != id);
    save_meta(&meta).map_err(|e| io_error_text(&e))
}

/// A free path for restoring to `original`: the path itself, or with
/// "(restored)", "(restored 2)"... before the extension when it is taken.
fn restore_target(original: &str) -> String {
    if !util::path_exists(original) {
        return original.to_string();
    }
    let dir = util::parent_of(original);
    let name = util::base_name(original);
    let (base, ext) = util::split_ext(&name);
    let mut n = 1;
    loop {
        let suffix = if n == 1 { "(restored)".to_string() } else { format!("(restored {})", n) };
        let candidate = util::join_path(&dir, &format!("{}{}{}", base, suffix, ext));
        if !util::path_exists(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

/// Puts a trashed item back where it came from. If something is there now,
/// the item comes back under a "(restored)" name; nothing is overwritten.
pub fn restore(entry: &TrashEntry) -> Result<(), String> {
    let err = |e: std::io::Error| io_error_text(&e);
    let src = item_path(entry);
    if !util::path_exists(&src) {
        return Err("File not found in trash".to_string());
    }
    let dest = restore_target(&entry.original_path);
    std::fs::create_dir_all(util::parent_of(&dest)).map_err(err)?;
    util::move_path(Path::new(&src), Path::new(&dest)).map_err(err)?;
    forget(&entry.id)?;
    log_event("restore", &entry.name, &format!("restored to {}", homify(&dest)));
    Ok(())
}

/// Deletes a trashed item for good.
pub fn delete(entry: &TrashEntry) -> Result<(), String> {
    let src = item_path(entry);
    if util::path_exists(&src) {
        util::remove_recursive(Path::new(&src)).map_err(|e| io_error_text(&e))?;
    }
    forget(&entry.id)?;
    log_event(
        "delete",
        &entry.name,
        &format!("permanently deleted (was at {})", entry.original_path),
    );
    Ok(())
}

/// Deletes everything in the trash for good.
pub fn delete_all() -> Result<(), String> {
    let meta = load_meta();
    for entry in &meta {
        let src = item_path(entry);
        if util::path_exists(&src) {
            util::remove_recursive(Path::new(&src)).map_err(|e| io_error_text(&e))?;
        }
    }
    save_meta(&[]).map_err(|e| io_error_text(&e))?;
    log_event(
        "empty_trash",
        &format!("{} item{} permanently deleted", meta.len(), if meta.len() == 1 { "" } else { "s" }),
        "trash emptied",
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_the_typescript_format() {
        let text = r#"[
  {
    "id": "1700000000000_notes.txt",
    "name": "notes.txt",
    "originalPath": "/home/u/notes.txt",
    "trashedAt": 1700000000000,
    "isDir": false
  }
]"#;
        let entries = parse(text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].original_path, "/home/u/notes.txt");
        assert!(!entries[0].is_dir);
        assert_eq!(serialize(&entries), text);
        assert!(parse("garbage").is_empty());
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    #[test]
    fn restoring_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("fsh_trash_{}", util::make_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("a.txt").to_string_lossy().into_owned();
        assert_eq!(restore_target(&original), original);
        std::fs::write(&original, "").unwrap();
        assert_eq!(restore_target(&original), format!("{}/a(restored).txt", dir.display()));
        std::fs::write(dir.join("a(restored).txt"), "").unwrap();
        assert_eq!(restore_target(&original), format!("{}/a(restored 2).txt", dir.display()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
