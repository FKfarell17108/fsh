//! The trash manager behind `trash` (port of trashLs.ts).
//!
//! Differences from the TypeScript version:
//! - A restore or delete that fails is reported instead of ignored.
//! - Binary files are shown as "(binary file)" rather than as raw bytes.
//! - The sort label matches the order in use (it was inverted for dates).

use crate::keys::{read_key, read_key_timeout, Key};
use crate::preview::{self, Entry};
use crate::sort::{self, SortDir};
use crate::trash::{self, TrashEntry};
use crate::tui::{self, at, dim, nav, sty, NavItem, Screen, ACTIVE, ACTIVE_SEL, CLR, SEL};
use crate::util::{homify, join_path, local_date_hm, locale_cmp};
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
enum TrashKey {
    Date,
    Name,
    Size,
    Type,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct TrashSort {
    key: TrashKey,
    dir: SortDir,
}

const DEFAULT_SORT: TrashSort = TrashSort { key: TrashKey::Date, dir: SortDir::Desc };

const SORT_OPTIONS: [(&str, TrashSort); 8] = [
    ("Date newest", TrashSort { key: TrashKey::Date, dir: SortDir::Desc }),
    ("Date oldest", TrashSort { key: TrashKey::Date, dir: SortDir::Asc }),
    ("Name A>Z", TrashSort { key: TrashKey::Name, dir: SortDir::Asc }),
    ("Name Z>A", TrashSort { key: TrashKey::Name, dir: SortDir::Desc }),
    ("Size large", TrashSort { key: TrashKey::Size, dir: SortDir::Desc }),
    ("Size small", TrashSort { key: TrashKey::Size, dir: SortDir::Asc }),
    ("Type dir", TrashSort { key: TrashKey::Type, dir: SortDir::Asc }),
    ("Type file", TrashSort { key: TrashKey::Type, dir: SortDir::Desc }),
];

/// Rows taken by the key bar and its rule.
const NR: usize = 3;
/// Screen rows per trash entry: the name, then where it came from.
const ENTRY_H: usize = 2;
const STATUS_TIME: Duration = Duration::from_secs(2);

fn sort_entries(entries: &mut [TrashEntry], sort: TrashSort) {
    let size = |e: &TrashEntry| std::fs::symlink_metadata(trash::item_path(e)).map(|m| m.len()).unwrap_or(0);
    entries.sort_by(|a, b| {
        let ord = match sort.key {
            TrashKey::Date => a.trashed_at.cmp(&b.trashed_at),
            TrashKey::Name => locale_cmp(&a.name, &b.name),
            TrashKey::Size => size(a).cmp(&size(b)),
            TrashKey::Type => b.is_dir.cmp(&a.is_dir),
        };
        if sort.dir == SortDir::Asc {
            ord
        } else {
            ord.reverse()
        }
    });
}

fn rule() -> String {
    dim(&"─".repeat(tui::cols().saturating_sub(2).min(60)))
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

fn dir_line(e: &Entry) -> String {
    if e.is_dir {
        format!("{}{}", sty("34", "  ▸ "), sty("37", &format!("{}/", e.name)))
    } else {
        format!("    {}", sty("37", &e.name))
    }
}

fn text_line(line: &str) -> String {
    sty("37", &format!("  {}", tui::truncate(line, tui::cols().saturating_sub(4))))
}

/// A read-only look at a text file inside the trash.
fn view_file(full: &str, name: &str) {
    let lines = preview::read_text_lines(full);
    let mut scroll = 0usize;
    loop {
        let avail = tui::rows().saturating_sub(4).max(1);
        let total = lines.as_ref().map(|l| l.len()).unwrap_or(0);
        scroll = scroll.min(total.saturating_sub(avail));
        let shown: Vec<String> = match &lines {
            None => vec![sty("90", "  (binary file)")],
            Some(l) if l.is_empty() => vec![sty("90", "  (empty file)")],
            Some(l) => l.iter().skip(scroll).take(avail).map(|s| text_line(s)).collect(),
        };
        tui::clear_screen();
        tui::draw_navbar(&[vec![nav("Up/Dn", "Scroll"), nav("Esc", "Back")]]);
        draw_lines(4, avail, &shown);
        tui::draw_bottom_bar(name, &tui::scroll_hint(total, scroll, avail));

        match read_key() {
            Key::Esc | Key::Ctrl('c') | Key::Char('q') | Key::Eof => return,
            Key::Up => scroll = scroll.saturating_sub(1),
            Key::Down => scroll += 1,
            Key::PageUp => scroll = scroll.saturating_sub(avail),
            Key::PageDown => scroll += avail,
            _ => {}
        }
    }
}

/// Walks a directory inside the trash.
fn browse_dir(dir: &str, label: &str) {
    let entries = preview::list_dir(dir);
    let mut sel = 0usize;
    let mut scroll = 0usize;
    loop {
        let vis = tui::rows().saturating_sub(4).max(1);
        tui::adjust_scroll(sel, &mut scroll, vis);
        let cols = tui::cols();
        let lines: Vec<String> = if entries.is_empty() {
            vec![dim("  (empty)")]
        } else {
            entries
                .iter()
                .enumerate()
                .skip(scroll)
                .take(vis)
                .map(|(i, e)| {
                    let raw = format!(" {}{}{}", if e.is_dir { "▸ " } else { "  " }, e.name, if e.is_dir { "/" } else { "" });
                    if i == sel {
                        sty(ACTIVE, &tui::pad_or_trim(&raw, cols))
                    } else {
                        sty(if e.is_dir { "34" } else { "37" }, &tui::truncate(&raw, cols))
                    }
                })
                .collect()
        };
        tui::clear_screen();
        tui::draw_navbar(&[vec![nav("Nav", "Navigate"), nav("Ent", "Open"), nav("Esc", "Back")]]);
        draw_lines(4, vis, &lines);
        tui::draw_bottom_bar(label, &tui::scroll_hint(entries.len(), scroll, vis));

        match read_key() {
            Key::Esc | Key::Ctrl('c') | Key::Eof => return,
            Key::Up => sel = sel.saturating_sub(1),
            Key::Down => sel = (sel + 1).min(entries.len().saturating_sub(1)),
            Key::PageUp => sel = sel.saturating_sub(vis),
            Key::PageDown => sel = (sel + vis).min(entries.len().saturating_sub(1)),
            Key::Enter => {
                if let Some(e) = entries.get(sel) {
                    let full = join_path(dir, &e.name);
                    if e.is_dir {
                        browse_dir(&full, &format!("{}/{}", label, e.name));
                    } else {
                        view_file(&full, &e.name);
                    }
                }
            }
            _ => {}
        }
    }
}

struct View {
    entries: Vec<TrashEntry>,
    sort: TrashSort,
    sel: usize,
    scroll: usize,
    selected: HashSet<String>,
    status: Option<(String, Instant)>,
}

impl View {
    fn vis(&self) -> usize {
        (tui::rows().saturating_sub(NR + 3) / ENTRY_H).max(1)
    }

    fn reload(&mut self) {
        let keep = self.entries.get(self.sel).map(|e| e.id.clone());
        self.entries = trash::load_meta();
        sort_entries(&mut self.entries, self.sort);
        self.selected.retain(|id| self.entries.iter().any(|e| &e.id == id));
        self.sel = keep
            .and_then(|id| self.entries.iter().position(|e| e.id == id))
            .unwrap_or(self.sel)
            .min(self.entries.len().saturating_sub(1));
    }

    fn targets(&self) -> Vec<TrashEntry> {
        if !self.selected.is_empty() {
            return self.entries.iter().filter(|e| self.selected.contains(&e.id)).cloned().collect();
        }
        self.entries.get(self.sel).cloned().into_iter().collect()
    }

    fn nav(&self) -> Vec<Vec<NavItem>> {
        vec![
            vec![nav("Nav", "Navigate"), nav("Spc", "Select"), nav("A", "Select All"), nav("Ent", "Preview")],
            vec![
                nav("R", "Restore"),
                nav("X", "Delete Forever"),
                nav("D", "Empty Trash"),
                nav("Esc", if self.selected.is_empty() { "Quit" } else { "Deselect" }),
            ],
        ]
    }

    fn draw_content(&self) {
        let cols = tui::cols();
        let vis = self.vis();
        let mut lines = Vec::with_capacity(vis * ENTRY_H);

        for (idx, e) in self.entries.iter().enumerate().skip(self.scroll).take(vis) {
            let date = local_date_hm(e.trashed_at);
            let date_w = tui::text_width(&date);
            let from = format!(
                "from: {}",
                tui::truncate(&homify(&e.original_path), cols.saturating_sub(date_w + 12).max(4))
            );
            let pad = " ".repeat(cols.saturating_sub(tui::text_width(&from) + date_w + 6));
            let info = format!("    {}{}  {}", from, pad, date);

            let icon = if e.is_dir { "▸" } else { "·" };
            let name = tui::truncate(
                &format!("{}{}", e.name, if e.is_dir { "/" } else { "" }),
                cols.saturating_sub(4),
            );
            let name_line = format!("  {} {}", icon, name);

            let is_cursor = idx == self.sel;
            let is_sel = self.selected.contains(&e.id);
            let styles = match (is_cursor, is_sel) {
                (true, true) => Some((ACTIVE_SEL, ACTIVE_SEL)),
                (true, false) => Some((ACTIVE, "47;30")),
                (false, true) => Some((SEL, "35")),
                (false, false) => None,
            };
            match styles {
                Some((name_code, info_code)) => {
                    lines.push(sty(name_code, &tui::pad_or_trim(&name_line, cols)));
                    lines.push(sty(info_code, &tui::pad_or_trim(&info, cols)));
                }
                None => {
                    lines.push(format!(
                        "  {} {}",
                        sty(if e.is_dir { "34" } else { "90" }, icon),
                        sty("37", &name)
                    ));
                    lines.push(format!("    {}{}  {}", dim(&from), pad, dim(&date)));
                }
            }
        }
        if self.entries.is_empty() {
            lines.push(dim("  (trash is empty)"));
        }
        draw_lines(NR + 2, vis * ENTRY_H, &lines);
    }

    fn draw_bottom(&self) {
        let (cols, rows) = (tui::cols(), tui::rows());
        let hint = format!(
            "  {}{}{}{}{}",
            sty("37", "["),
            sty("36;1", "S"),
            sty("37", "]"),
            dim(" Sort: "),
            sty("36", sort::label_of(&SORT_OPTIONS, self.sort).0)
        );
        tui::w(&format!("{}{}\x1b[0m{}", at(rows.saturating_sub(1), 1), CLR, hint));

        if let Some((msg, _)) = &self.status {
            tui::w(&format!("{}{}\x1b[0m{}", at(rows, 1), CLR, msg));
            return;
        }
        let dirs = self.entries.iter().filter(|e| e.is_dir).count();
        let files = self.entries.len() - dirs;
        let mut left = "  Trash".to_string();
        if dirs > 0 {
            left.push_str(&format!("  {}d", dirs));
        }
        if files > 0 {
            left.push_str(&format!("  {}f", files));
        }
        let mut left = dim(&left);
        if !self.selected.is_empty() {
            left.push_str(&sty("35", &format!("  {} sel", self.selected.len())));
        }
        let hint = tui::scroll_hint(self.entries.len(), self.scroll, self.vis());
        let right = if hint.is_empty() { String::new() } else { format!("{}  ", hint) };
        let gap = cols.saturating_sub(tui::visible_len(&left) + tui::visible_len(&right));
        tui::w(&format!("{}{}\x1b[0m{}{}{}", at(rows, 1), CLR, left, " ".repeat(gap), dim(&right)));
    }

    fn render(&mut self) {
        let vis = self.vis();
        tui::adjust_scroll(self.sel, &mut self.scroll, vis);
        tui::draw_navbar(&self.nav());
        self.draw_content();
        self.draw_bottom();
    }

    fn redraw(&mut self) {
        tui::clear_screen();
        self.render();
    }

    /// Runs `action` on each target and reports how many failed.
    fn apply(&mut self, targets: &[TrashEntry], action: fn(&TrashEntry) -> Result<(), String>) {
        let errors: Vec<String> = targets.iter().filter_map(|t| action(t).err()).collect();
        self.selected.clear();
        self.reload();
        self.status = errors.first().map(|first| {
            let msg = if errors.len() == 1 {
                format!("  Error: {}", first)
            } else {
                format!("  {} errors, first: {}", errors.len(), first)
            };
            (sty("31", &msg), Instant::now() + STATUS_TIME)
        });
    }

    fn confirm_delete(&mut self, targets: &[TrashEntry]) {
        let title = if targets.len() > 1 {
            format!("DELETE {} ITEMS FOREVER?", targets.len())
        } else {
            "DELETE FOREVER?".to_string()
        };
        tui::clear_screen();
        if tui::popup_input(&title, None, &[], &mut |_| self.render()).is_some() {
            self.apply(targets, trash::delete);
        }
    }

    /// Shows what is inside a trashed item, with restore and delete at hand.
    fn preview(&mut self, entry: &TrashEntry) {
        let src = trash::item_path(entry);
        let mut nav_items = vec![nav("Esc", "Back"), nav("R", "Restore"), nav("X", "Delete Forever")];
        if entry.is_dir {
            nav_items.push(nav("O", "Browse Dir"));
        }
        let children = if entry.is_dir { preview::list_dir(&src) } else { Vec::new() };
        let text = if entry.is_dir { None } else { preview::read_text_lines(&src) };

        loop {
            let avail = tui::rows().saturating_sub(3).max(1);
            let room = avail.saturating_sub(3);
            let mut lines = vec![
                sty(
                    "1",
                    &format!(
                        "  {}{}{}",
                        if entry.is_dir { "dir  " } else { "file " },
                        entry.name,
                        if entry.is_dir { "/" } else { "" }
                    ),
                ),
                rule(),
            ];
            if entry.is_dir {
                if children.is_empty() {
                    lines.push(sty("90", "  (empty directory)"));
                }
                lines.extend(children.iter().take(room).map(dir_line));
                if children.len() > room {
                    lines.push(sty("90", &format!("  ... and {} more", children.len() - room)));
                }
            } else {
                match &text {
                    None => lines.push(sty("90", "  (binary file)")),
                    Some(l) => {
                        lines.extend(l.iter().take(room).map(|s| text_line(s)));
                        if l.len() > room {
                            lines.push(sty("90", &format!("  ... {} more lines", l.len() - room)));
                        }
                    }
                }
            }
            tui::clear_screen();
            tui::draw_navbar(&[nav_items.clone()]);
            draw_lines(3, avail, &lines);
            tui::draw_bottom_bar(&entry.name, "");

            match read_key() {
                Key::Esc | Key::Ctrl('c') | Key::Eof => return,
                Key::Char('r') => {
                    self.apply(std::slice::from_ref(entry), trash::restore);
                    return;
                }
                Key::Char('x') => {
                    self.confirm_delete(std::slice::from_ref(entry));
                    return;
                }
                Key::Char('o') if entry.is_dir => browse_dir(&src, &entry.name),
                _ => {}
            }
        }
    }

    fn next_key(&mut self) -> Key {
        loop {
            let Some((_, until)) = &self.status else {
                return read_key();
            };
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.status = None;
                self.draw_bottom();
                continue;
            }
            if let Some(key) = read_key_timeout(left.as_millis() as i32 + 1) {
                return key;
            }
        }
    }

    fn run(&mut self) {
        self.redraw();
        loop {
            match self.next_key() {
                Key::Ctrl('c') | Key::Eof => return,
                Key::Esc => {
                    if self.selected.is_empty() {
                        return;
                    }
                    self.selected.clear();
                }
                Key::Up => self.sel = self.sel.saturating_sub(1),
                Key::Down => self.sel = (self.sel + 1).min(self.entries.len().saturating_sub(1)),
                Key::PageUp => self.sel = self.sel.saturating_sub(self.vis()),
                Key::PageDown => self.sel = (self.sel + self.vis()).min(self.entries.len().saturating_sub(1)),
                Key::Home => self.sel = 0,
                Key::End => self.sel = self.entries.len().saturating_sub(1),
                Key::Char('s') => {
                    let anchor = tui::rows().saturating_sub(2);
                    if let Some(chosen) = sort::pick(&SORT_OPTIONS, self.sort, anchor) {
                        self.sort = chosen;
                        self.reload();
                    }
                }
                Key::Char(' ') => {
                    if let Some(e) = self.entries.get(self.sel) {
                        if !self.selected.remove(&e.id) {
                            self.selected.insert(e.id.clone());
                        }
                    }
                }
                Key::Char('a') => {
                    if self.selected.len() == self.entries.len() {
                        self.selected.clear();
                    } else {
                        self.selected = self.entries.iter().map(|e| e.id.clone()).collect();
                    }
                }
                Key::Enter => {
                    if let (true, Some(e)) = (self.selected.is_empty(), self.entries.get(self.sel).cloned()) {
                        self.preview(&e);
                    }
                }
                Key::Char('r') => {
                    let targets = self.targets();
                    self.apply(&targets, trash::restore);
                }
                Key::Char('x') => {
                    let targets = self.targets();
                    self.confirm_delete(&targets);
                }
                Key::Char('d') => {
                    tui::clear_screen();
                    if tui::popup_input("EMPTY TRASH?", None, &[], &mut |_| self.render()).is_some() {
                        match trash::delete_all() {
                            Ok(()) => return,
                            Err(e) => {
                                self.reload();
                                self.status =
                                    Some((sty("31", &format!("  Error: {}", e)), Instant::now() + STATUS_TIME));
                            }
                        }
                    }
                }
                Key::Resize => {}
                _ => continue,
            }
            // Nothing left to manage once the trash is empty.
            if self.entries.is_empty() && self.status.is_none() {
                return;
            }
            self.redraw();
        }
    }
}

/// Opens the trash manager. Returns false when the trash is empty.
pub fn show() -> bool {
    let mut view = View {
        entries: Vec::new(),
        sort: DEFAULT_SORT,
        sel: 0,
        scroll: 0,
        selected: HashSet::new(),
        status: None,
    };
    view.reload();
    if view.entries.is_empty() {
        return false;
    }
    let _screen = Screen::enter();
    view.run();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, at: u64, is_dir: bool) -> TrashEntry {
        TrashEntry {
            id: format!("{}_{}", at, name),
            name: name.to_string(),
            original_path: format!("/x/{}", name),
            trashed_at: at,
            is_dir,
        }
    }

    #[test]
    fn sort_orders() {
        let mut list = vec![entry("b", 1, false), entry("a", 3, true), entry("c", 2, false)];
        sort_entries(&mut list, DEFAULT_SORT);
        assert_eq!(list.iter().map(|e| e.trashed_at).collect::<Vec<_>>(), vec![3, 2, 1]);
        sort_entries(&mut list, TrashSort { key: TrashKey::Name, dir: SortDir::Asc });
        assert_eq!(list.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c"]);
        sort_entries(&mut list, TrashSort { key: TrashKey::Type, dir: SortDir::Asc });
        assert!(list[0].is_dir);
        assert_eq!(sort::label_of(&SORT_OPTIONS, DEFAULT_SORT).0, "Date newest");
    }
}
