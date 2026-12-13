//! File history: the log of copies, moves and renames, with undo (port of
//! fileOpsLog.ts). Drawn inside the browser's screen; the caller redraws
//! itself afterwards.

use crate::file_ops::{self, FileOp};
use crate::keys::{read_key, Key};
use crate::sort::{self, LogKey, LogSort, SortDir, DEFAULT_LOG_SORT, LOG_OPTIONS};
use crate::tui::{self, at, dim, fg, nav, nav_colored, sty, NavColor, NavItem, ACTIVE, ACTIVE_SEL, CLR, SEL};
use crate::util::{self, homify, io_error_text, local_date_hm};
use std::collections::HashSet;
use std::path::Path;

/// Rows taken by the key bar and its rule.
const NR: usize = 2;

fn sort_log(ops: &mut [FileOp], sort: LogSort) {
    fn status_rank(status: &str) -> u8 {
        match status {
            "done" => 0,
            "error" => 2,
            _ => 1,
        }
    }
    ops.sort_by(|a, b| {
        let ord = match sort.key {
            LogKey::Date => a.timestamp.cmp(&b.timestamp),
            LogKey::Kind => a.kind.cmp(&b.kind),
            LogKey::Status => status_rank(&a.status).cmp(&status_rank(&b.status)),
        };
        if sort.dir == SortDir::Asc {
            ord
        } else {
            ord.reverse()
        }
    });
}

fn kind_code(kind: &str) -> &'static str {
    match kind {
        "copy" => "36;1",
        "cut" => "33;1",
        "move" => "35;1",
        _ => "34;1",
    }
}

fn badge(op: &FileOp) -> (&'static str, &'static str) {
    match op.status.as_str() {
        "done" => ("✓", "32"),
        "error" => ("✗", "31"),
        _ => ("…", "33"),
    }
}

/// Where undoing a rename puts the item back.
fn rename_origin(op: &FileOp) -> String {
    util::join_path(&util::parent_of(&op.dest_path), &op.src_name)
}

fn can_undo(op: &FileOp) -> bool {
    if op.status != "done" || !util::path_exists(&op.dest_path) {
        return false;
    }
    match op.kind.as_str() {
        "copy" => true,
        "move" | "cut" => !util::path_exists(&op.src_path),
        "rename" => !util::path_exists(&rename_origin(op)),
        _ => false,
    }
}

fn perform_undo(op: &FileOp) -> Result<(), String> {
    let err = |e: std::io::Error| io_error_text(&e);
    let dest = Path::new(&op.dest_path);
    match op.kind.as_str() {
        "copy" => util::remove_recursive(dest).map_err(err),
        "move" | "cut" => {
            let src = Path::new(&op.src_path);
            if let Some(parent) = src.parent() {
                std::fs::create_dir_all(parent).map_err(err)?;
            }
            util::move_path(dest, src).map_err(err)
        }
        "rename" => std::fs::rename(dest, rename_origin(op)).map_err(err),
        _ => Err("unsupported operation".to_string()),
    }
}

fn undo_description(op: &FileOp) -> String {
    match op.kind.as_str() {
        "copy" => format!("Delete copy at: {}", homify(&op.dest_path)),
        "move" | "cut" => format!("Move back to: {}", homify(&op.src_path)),
        "rename" => format!("Rename back to: {}", op.src_name),
        _ => "Undo operation".to_string(),
    }
}

/// Writes `lines` from row `start` down and blanks the rest of the area.
fn draw_lines(start: usize, avail: usize, lines: &[String]) {
    let mut out = String::new();
    for i in 0..avail {
        out.push_str(&format!("{}{}", at(start + i, 1), CLR));
        if let Some(line) = lines.get(i) {
            out.push_str(line);
        }
    }
    tui::w(&out);
}

fn rule() -> String {
    dim(&"─".repeat(tui::cols().saturating_sub(2).min(60)))
}

struct Panel {
    ops: Vec<FileOp>,
    sort: LogSort,
    sel: usize,
    scroll: usize,
    selected: HashSet<String>,
}

/// What a sub-screen wants the panel to do next.
#[derive(PartialEq)]
enum Next {
    Stay,
    Close,
}

impl Panel {
    fn vis(&self) -> usize {
        tui::rows().saturating_sub(NR + 3).max(1)
    }

    fn reload(&mut self) {
        let keep = self.ops.get(self.sel).map(|op| op.id.clone());
        self.ops = file_ops::load_log();
        sort_log(&mut self.ops, self.sort);
        self.selected.retain(|id| self.ops.iter().any(|op| &op.id == id));
        self.sel = keep
            .and_then(|id| self.ops.iter().position(|op| op.id == id))
            .unwrap_or(self.sel)
            .min(self.ops.len().saturating_sub(1));
        let vis = self.vis();
        tui::adjust_scroll(self.sel, &mut self.scroll, vis);
    }

    fn targets(&self) -> Vec<FileOp> {
        if !self.selected.is_empty() {
            return self.ops.iter().filter(|op| self.selected.contains(&op.id)).cloned().collect();
        }
        self.ops.get(self.sel).cloned().into_iter().collect()
    }

    fn nav(&self) -> Vec<NavItem> {
        vec![
            nav("Nav", "Navigate"),
            nav("Ent", "Detail"),
            nav("Spc", "Select"),
            nav("A", "All"),
            nav("U", "Undo"),
            nav("X", "Delete"),
            nav("Esc", if self.selected.is_empty() { "Back" } else { "Deselect" }),
        ]
    }

    fn draw_list(&self) {
        let start = NR + 2;
        let cols = tui::cols();
        let vis = self.vis();
        if self.ops.is_empty() {
            draw_lines(start, vis, &[dim("  (no file operations yet)")]);
            return;
        }

        let mut lines = Vec::with_capacity(vis);
        for i in 0..vis {
            let idx = self.scroll + i;
            let Some(op) = self.ops.get(idx) else {
                break;
            };
            let (mark, mark_code) = badge(op);
            let time = local_date_hm(op.timestamp);
            let undoable = can_undo(op);
            let name = tui::pad_end(&tui::truncate(&util::base_name(&op.src_path), 26), 26);
            let left_w = cols.saturating_sub(time.chars().count() + 2);
            let is_sel = self.selected.contains(&op.id);

            if idx == self.sel || is_sel {
                let raw = format!(
                    "  {} {:<6}  {}{}",
                    mark,
                    op.kind,
                    name,
                    if undoable { " ↩" } else { "  " }
                );
                let code = match (idx == self.sel, is_sel) {
                    (true, true) => ACTIVE_SEL,
                    (true, false) => ACTIVE,
                    _ => SEL,
                };
                lines.push(sty(code, &format!("{}  {}", tui::pad_or_trim(&raw, left_w), time)));
            } else {
                let left = format!(
                    "  {} {}  {}{}",
                    sty(mark_code, mark),
                    sty(kind_code(&op.kind), &format!("{:<6}", op.kind)),
                    name,
                    if undoable { sty("32", " ↩") } else { "  ".to_string() }
                );
                lines.push(format!("{}  {}", tui::pad_or_trim(&left, left_w), dim(&time)));
            }
        }
        draw_lines(start, vis, &lines);
    }

    fn draw_bottom(&self) {
        let cols = tui::cols();
        let rows = tui::rows();
        let hint = format!(
            "  {}{}{}{}{}",
            sty("37", "["),
            sty("36;1", "S"),
            sty("37", "]"),
            dim(" Sort: "),
            sty("36", sort::label_of(&LOG_OPTIONS, self.sort).0)
        );
        tui::w(&format!("{}{}\x1b[0m{}", at(rows.saturating_sub(1), 1), CLR, hint));

        let mut left = "  File History".to_string();
        if !self.ops.is_empty() {
            left.push_str(&format!(
                "  {} op{}",
                self.ops.len(),
                if self.ops.len() == 1 { "" } else { "s" }
            ));
        }
        let mut left = dim(&left);
        if !self.selected.is_empty() {
            left.push_str(&sty("35", &format!("  {} sel", self.selected.len())));
        }
        let hint = tui::scroll_hint(self.ops.len(), self.scroll, self.vis());
        let right = if hint.is_empty() { String::new() } else { format!("{}  ", hint) };
        let gap = cols.saturating_sub(tui::visible_len(&left) + tui::visible_len(&right));
        tui::w(&format!("{}{}\x1b[0m{}{}{}", at(rows, 1), CLR, left, " ".repeat(gap), dim(&right)));
    }

    fn draw(&self) {
        tui::draw_navbar(&[self.nav()]);
        self.draw_list();
        self.draw_bottom();
    }

    fn redraw(&self) {
        tui::clear_screen();
        self.draw();
    }

    fn confirm_delete(&mut self, targets: &[FileOp]) {
        let title = if targets.len() > 1 {
            format!("DELETE {} ENTRIES?", targets.len())
        } else {
            "DELETE ENTRY?".to_string()
        };
        tui::clear_screen();
        let confirmed = tui::popup_input(&title, None, &[], &mut |_| self.draw()).is_some();
        if confirmed {
            let ids: Vec<String> = targets.iter().map(|op| op.id.clone()).collect();
            file_ops::remove_ops(&ids);
            self.selected.clear();
            self.reload();
        }
        self.redraw();
    }

    /// A full-screen message that waits for Esc, Enter or Ctrl+C.
    fn message_screen(nav_items: &[NavItem], lines: &[String], status: &str) {
        loop {
            tui::clear_screen();
            tui::draw_navbar(&[nav_items.to_vec()]);
            draw_lines(3, tui::rows().saturating_sub(3), lines);
            tui::draw_bottom_bar(status, "");
            match read_key() {
                Key::Esc | Key::Ctrl('c') | Key::Enter | Key::Eof => return,
                Key::Char('n') | Key::Char('N') | Key::Char('q') => return,
                _ => {}
            }
        }
    }

    fn undo(&mut self, op: &FileOp) {
        let back = [nav_colored("Esc", "Back", NavColor::Green)];
        let to_line = |label: &str| {
            let to = if op.kind == "rename" { op.dest_name.clone() } else { homify(&op.dest_path) };
            format!("  {}{}", dim(label), sty("37", &to))
        };

        if !can_undo(op) {
            let lines = vec![
                sty("31;1", "  Cannot undo this operation"),
                rule(),
                format!("  {}", dim("Files may have been moved, renamed, or deleted since this operation.")),
                String::new(),
                format!("  {}{}", dim("operation: "), sty("37", &op.kind.to_uppercase())),
                format!("  {}{}", dim("from:      "), sty("37", &homify(&op.src_path))),
                to_line("to:        "),
            ];
            Panel::message_screen(&back, &lines, "Undo not available");
            self.redraw();
            return;
        }

        let mut lines = vec![
            sty("33;1", &format!("  Undo: {}", op.kind.to_uppercase())),
            rule(),
            format!("  {}", dim("what will happen:")),
            format!("  {}", sty("37", &undo_description(op))),
            String::new(),
            format!("  {}", dim("original operation:")),
            format!("  {}{}", dim("from: "), sty("37", &homify(&op.src_path))),
            to_line("to:   "),
        ];
        if op.kind == "copy" {
            lines.push(String::new());
            lines.push(format!(
                "  {}",
                sty("33", "warning: this will permanently delete the copied file/folder")
            ));
        }
        let confirm_nav = [
            nav_colored("Y", "Confirm Undo", NavColor::Yellow),
            nav_colored("N/Esc", "Cancel", NavColor::Green),
        ];

        let confirmed = loop {
            tui::clear_screen();
            tui::draw_navbar(&[confirm_nav.to_vec()]);
            draw_lines(3, tui::rows().saturating_sub(3), &lines);
            tui::draw_bottom_bar("Undo operation?", "");
            match read_key() {
                Key::Char('y') | Key::Char('Y') => break true,
                Key::Char('n') | Key::Char('N') | Key::Esc | Key::Ctrl('c') | Key::Eof => break false,
                _ => {}
            }
        };

        if confirmed {
            match perform_undo(op) {
                Ok(()) => {
                    file_ops::remove_ops(std::slice::from_ref(&op.id));
                    self.selected.clear();
                    self.reload();
                }
                Err(e) => {
                    let lines = vec![sty("31;1", "  Undo failed"), rule(), format!("  {}", sty("31", &e))];
                    Panel::message_screen(&back, &lines, "Undo error");
                }
            }
        }
        self.redraw();
    }

    fn detail(&mut self, op: &FileOp) -> Next {
        loop {
            let undoable = can_undo(op);
            let (mark, mark_code) = badge(op);
            let mut lines = vec![
                String::new(),
                format!(
                    "  {}  {}  {}",
                    sty(kind_code(&op.kind), &op.kind.to_uppercase()),
                    sty(mark_code, mark),
                    dim(&local_date_hm(op.timestamp))
                ),
                format!("  {}", dim(&format!("id: {}", op.id))),
                String::new(),
                format!("  {}", dim("from")),
                format!("  {}", sty("37", &homify(&op.src_path))),
                String::new(),
            ];
            if op.kind == "rename" {
                lines.push(format!("  {}", dim("renamed to")));
                lines.push(format!("  {}", sty("37", &op.dest_name)));
            } else {
                lines.push(format!("  {}", dim("to")));
                lines.push(format!("  {}", sty("37", &homify(&op.dest_path))));
            }
            lines.push(String::new());
            lines.push(format!(
                "  {}{}",
                dim("type:  "),
                sty("37", if op.is_dir { "directory" } else { "file" })
            ));
            if undoable {
                lines.push(String::new());
                lines.push(format!(
                    "  {}{}",
                    fg("32", "↩ undo available"),
                    dim("  —  press U to undo")
                ));
            } else if op.status == "done" {
                lines.push(String::new());
                lines.push(format!(
                    "  {}",
                    dim("↩ undo not available  (files may have moved or been deleted)")
                ));
            }
            if let (true, Some(error)) = (op.status == "error", &op.error) {
                lines.push(String::new());
                lines.push(format!("  {}", sty("31", &format!("error: {}", error))));
            }

            let detail_nav = [
                nav_colored("U", "Undo", if undoable { NavColor::Yellow } else { NavColor::Default }),
                nav_colored("X", "Delete Entry", NavColor::Red),
                nav("Esc", "Back"),
            ];
            tui::clear_screen();
            tui::draw_navbar(&[detail_nav.to_vec()]);
            draw_lines(NR + 2, tui::rows().saturating_sub(NR + 2), &lines);
            tui::draw_bottom_bar(&op.kind.to_uppercase(), "");

            match read_key() {
                Key::Ctrl('c') | Key::Eof => return Next::Close,
                Key::Esc | Key::Char('q') => {
                    self.redraw();
                    return Next::Stay;
                }
                Key::Char('u') | Key::Char('U') => {
                    self.undo(op);
                    return Next::Stay;
                }
                Key::Char('x') | Key::Char('X') => {
                    self.confirm_delete(std::slice::from_ref(op));
                    return Next::Stay;
                }
                _ => {}
            }
        }
    }

    fn run(&mut self) {
        self.redraw();
        loop {
            let vis = self.vis();
            match read_key() {
                Key::Up => self.sel = self.sel.saturating_sub(1),
                Key::Down => {
                    if self.sel + 1 < self.ops.len() {
                        self.sel += 1;
                    }
                }
                Key::PageUp => self.sel = self.sel.saturating_sub(vis),
                Key::PageDown => self.sel = (self.sel + vis).min(self.ops.len().saturating_sub(1)),
                Key::Home => self.sel = 0,
                Key::End => self.sel = self.ops.len().saturating_sub(1),
                Key::Ctrl('c') | Key::Char('q') | Key::Eof => return,
                Key::Esc => {
                    if self.selected.is_empty() {
                        return;
                    }
                    self.selected.clear();
                }
                Key::Char(' ') => {
                    if let Some(op) = self.ops.get(self.sel) {
                        if !self.selected.remove(&op.id) {
                            self.selected.insert(op.id.clone());
                        }
                    }
                }
                Key::Char('a') => {
                    if self.selected.len() == self.ops.len() {
                        self.selected.clear();
                    } else {
                        self.selected = self.ops.iter().map(|op| op.id.clone()).collect();
                    }
                }
                Key::Char('s') => {
                    let anchor = tui::rows().saturating_sub(2);
                    if let Some(chosen) = sort::pick(&LOG_OPTIONS, self.sort, anchor) {
                        self.sort = chosen;
                        self.reload();
                    }
                    tui::clear_screen();
                }
                Key::Char('x') | Key::Char('X') => {
                    let targets = self.targets();
                    if !targets.is_empty() {
                        self.confirm_delete(&targets);
                    }
                    continue;
                }
                Key::Char('u') | Key::Char('U') => {
                    if let Some(op) = self.ops.get(self.sel).cloned() {
                        self.undo(&op);
                    }
                    continue;
                }
                Key::Enter => {
                    if let Some(op) = self.ops.get(self.sel).cloned() {
                        if self.detail(&op) == Next::Close {
                            return;
                        }
                    }
                    continue;
                }
                Key::Resize => tui::clear_screen(),
                _ => continue,
            }
            let vis = self.vis();
            tui::adjust_scroll(self.sel, &mut self.scroll, vis);
            self.draw();
        }
    }
}

/// Shows the file history until the user leaves it.
pub fn show() {
    let mut panel = Panel {
        ops: Vec::new(),
        sort: DEFAULT_LOG_SORT,
        sel: 0,
        scroll: 0,
        selected: HashSet::new(),
    };
    panel.reload();
    panel.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(kind: &str, status: &str, ts: u64) -> FileOp {
        FileOp {
            id: format!("{}{}", kind, ts),
            kind: kind.to_string(),
            src_path: "/nowhere/a".to_string(),
            src_name: "a".to_string(),
            dest_path: "/nowhere/b".to_string(),
            dest_name: "b".to_string(),
            is_dir: false,
            timestamp: ts,
            status: status.to_string(),
            error: None,
        }
    }

    #[test]
    fn sorts_by_date_and_status() {
        let mut ops = vec![op("copy", "done", 1), op("move", "error", 3), op("rename", "done", 2)];
        sort_log(&mut ops, DEFAULT_LOG_SORT);
        assert_eq!(ops.iter().map(|o| o.timestamp).collect::<Vec<_>>(), vec![3, 2, 1]);
        sort_log(&mut ops, LogSort { key: LogKey::Status, dir: SortDir::Desc });
        assert_eq!(ops[0].status, "error");
    }

    #[test]
    fn undo_moves_a_file_back() {
        let dir = std::env::temp_dir().join(format!("fsh_undo_{}", util::make_id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        let src = dir.join("a.txt").to_string_lossy().into_owned();
        let dest = dir.join("to/a.txt").to_string_lossy().into_owned();
        std::fs::write(&dest, "x").unwrap();

        let mut moved = op("move", "done", 1);
        moved.src_path = src.clone();
        moved.dest_path = dest.clone();
        assert!(can_undo(&moved));
        perform_undo(&moved).unwrap();
        assert!(util::path_exists(&src) && !util::path_exists(&dest));
        // Nothing left at the destination, so it cannot be undone twice.
        assert!(!can_undo(&moved));

        let mut failed = op("copy", "error", 2);
        failed.dest_path = src;
        assert!(!can_undo(&failed));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
