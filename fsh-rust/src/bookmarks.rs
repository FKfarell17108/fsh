//! Bookmark store and picker (port of bookmarks.ts and bookmarkPicker.ts).
//!
//! File: `~/.fsh_bookmarks.json`, the same JSON the TypeScript version writes.

use crate::keys::{read_key, Key};
use crate::shell::home_dir;
use crate::tui::{self, at, dim, nav, sty, Screen, ACTIVE, CLR};
use crate::util::{homify, json_escape, make_id, now_ms};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
    pub id: String,
    pub name: String,
    pub full_path: String,
    pub added_at: u64,
}

fn bookmark_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_bookmarks.json")
}

pub fn parse(text: &str) -> Vec<Bookmark> {
    let value: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };
    let items = match value.as_array() {
        Some(a) => a,
        None => return Vec::new(),
    };
    items
        .iter()
        .filter_map(|item| {
            let full_path = item.get("fullPath")?.as_str()?.to_string();
            Some(Bookmark {
                id: item.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
                name: item.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                full_path,
                added_at: item.get("addedAt").and_then(Value::as_u64).unwrap_or(0),
            })
        })
        .collect()
}

pub fn serialize(bookmarks: &[Bookmark]) -> String {
    if bookmarks.is_empty() {
        return "[]".to_string();
    }
    let items: Vec<String> = bookmarks
        .iter()
        .map(|b| {
            format!(
                "  {{\n    \"id\": \"{}\",\n    \"name\": \"{}\",\n    \"fullPath\": \"{}\",\n    \"addedAt\": {}\n  }}",
                json_escape(&b.id),
                json_escape(&b.name),
                json_escape(&b.full_path),
                b.added_at
            )
        })
        .collect();
    format!("[\n{}\n]", items.join(",\n"))
}

pub fn load() -> Vec<Bookmark> {
    match std::fs::read_to_string(bookmark_file()) {
        Ok(text) => parse(&text),
        Err(_) => Vec::new(),
    }
}

fn save(bookmarks: &[Bookmark]) {
    let _ = std::fs::write(bookmark_file(), serialize(bookmarks));
}

/// Adds or removes a bookmark for `full_path`. Returns true when it was added.
pub fn toggle(full_path: &str) -> bool {
    let mut bookmarks = load();
    if bookmarks.iter().any(|b| b.full_path == full_path) {
        bookmarks.retain(|b| b.full_path != full_path);
        save(&bookmarks);
        return false;
    }
    let name = Path::new(full_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| full_path.to_string());
    bookmarks.insert(
        0,
        Bookmark {
            id: make_id(),
            name,
            full_path: full_path.to_string(),
            added_at: now_ms(),
        },
    );
    save(&bookmarks);
    true
}

fn remove_by_id(id: &str) {
    let mut bookmarks = load();
    let before = bookmarks.len();
    bookmarks.retain(|b| b.id != id);
    if bookmarks.len() != before {
        save(&bookmarks);
    }
}

const NAV_ROWS: usize = 2;

fn visible_rows() -> usize {
    tui::rows().saturating_sub(NAV_ROWS + 2).max(1)
}

fn draw(bms: &[Bookmark], sel: usize, scroll: usize) {
    tui::draw_navbar(&[vec![
        nav("Nav", "Navigate"),
        nav("Ent", "Go to folder"),
        nav("X", "Remove bookmark"),
        nav("Esc", "Cancel"),
    ]]);

    let start = NAV_ROWS + 2;
    let cols = tui::cols();
    let vis = visible_rows();
    let mut out = String::new();

    if bms.is_empty() {
        out.push_str(&format!(
            "{}{}{}",
            at(start, 1),
            CLR,
            dim("  (no bookmarks yet — press B on a directory in ls/dir to bookmark it)")
        ));
        for i in 1..vis {
            out.push_str(&format!("{}{}", at(start + i, 1), CLR));
        }
    } else {
        for i in 0..vis {
            out.push_str(&format!("{}{}", at(start + i, 1), CLR));
            let bm = match bms.get(scroll + i) {
                Some(b) => b,
                None => continue,
            };
            let sub = homify(&bm.full_path);
            let sub_len = tui::text_width(&sub);
            let left_w = cols.saturating_sub(sub_len + 3);
            let max_name = left_w.saturating_sub(3).max(4);
            let name = tui::truncate(&format!("{}/", bm.name), max_name);
            let raw_left = format!("  {}", name);

            if scroll + i == sel {
                out.push_str(&sty(ACTIVE, &format!("{}  ", tui::pad_or_trim(&raw_left, left_w))));
                out.push_str(&sty("47;30;2", &sub));
            } else {
                out.push_str(&sty(
                    &format!("{};1", tui::hex_code("#FFD580")),
                    &tui::pad_end(&raw_left, left_w),
                ));
                out.push_str("  ");
                out.push_str(&dim(&sub));
            }
        }
    }
    tui::w(&out);

    let left = if bms.is_empty() {
        "Bookmarks  (empty)".to_string()
    } else {
        format!("Bookmarks  {} folder{}", bms.len(), if bms.len() == 1 { "" } else { "s" })
    };
    tui::draw_bottom_bar(&left, &tui::scroll_hint(bms.len(), scroll, vis));
}

/// Shows the bookmark picker. Returns the chosen directory, or None when
/// cancelled.
pub fn show_picker() -> Option<String> {
    let mut bms = load();
    let mut sel = 0usize;
    let mut scroll = 0usize;

    let _screen = Screen::enter();
    tui::clear_screen();
    draw(&bms, sel, scroll);

    loop {
        match read_key() {
            Key::Up => sel = sel.saturating_sub(1),
            Key::Down => {
                if sel + 1 < bms.len() {
                    sel += 1;
                }
            }
            Key::Ctrl('c') | Key::Esc | Key::Eof => return None,
            Key::Enter => {
                if let Some(bm) = bms.get(sel) {
                    return Some(bm.full_path.clone());
                }
            }
            Key::Char('x') | Key::Char('X') => {
                if let Some(bm) = bms.get(sel) {
                    remove_by_id(&bm.id);
                    bms = load();
                    sel = sel.min(bms.len().saturating_sub(1));
                }
            }
            Key::Resize => tui::clear_screen(),
            _ => continue,
        }
        tui::adjust_scroll(sel, &mut scroll, visible_rows());
        draw(&bms, sel, scroll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_typescript_format() {
        let text = r#"[
  {
    "id": "abc1234",
    "name": "proj \"x\"",
    "fullPath": "/home/u/proj \"x\"",
    "addedAt": 1700000000000
  }
]"#;
        let bms = parse(text);
        assert_eq!(bms.len(), 1);
        assert_eq!(bms[0].name, "proj \"x\"");
        assert_eq!(bms[0].added_at, 1700000000000);
        // Writing it back gives byte-identical text.
        assert_eq!(serialize(&bms), text);
    }

    #[test]
    fn broken_file_is_an_empty_list() {
        assert!(parse("not json").is_empty());
        assert!(parse("{}").is_empty());
        assert_eq!(serialize(&[]), "[]");
    }
}
