//! General history viewer (port of `showGeneralHistory` in generalHistory.ts).
//! Opened with Ctrl+H at the prompt or the `history` builtin.
//!
//! One change from the TypeScript version: in the Commands list, Enter ("Use")
//! puts the command on the prompt. In TypeScript it only closed the list.

use crate::activity::{self, Category, Event, CATEGORIES};
use crate::history;
use crate::keys::{read_key, Key};
use crate::tui::{self, at, dim, fg, nav, sty, Screen, ACTIVE, ACTIVE_SEL, CLR, SEL};
use crate::util::local_hm;

const NAV_ROWS: usize = 2;
const PREVIEW_COUNT: usize = 5;
const START: usize = NAV_ROWS + 2;

fn vis() -> usize {
    tui::rows().saturating_sub(NAV_ROWS + 2).max(1)
}

fn kind_tag(kind: &str) -> &'static str {
    match kind {
        "copy" => "copy   ",
        "move" => "move   ",
        "rename" => "rename ",
        "archive" => "archive",
        "extract" => "extract",
        "trash" => "trash  ",
        "restore" => "restore",
        "delete" => "delete ",
        "empty_trash" => "empty  ",
        _ => "",
    }
}

fn kind_tag_colored(kind: &str) -> String {
    let code = match kind {
        "copy" => "36",
        "move" => "35",
        "rename" => "34",
        "archive" => "36",
        "extract" => "32",
        "trash" => "33",
        "restore" => "32",
        "delete" | "empty_trash" => "31",
        _ => return String::new(),
    };
    sty(code, kind_tag(kind))
}

enum Row {
    Header { cat: Category, count: usize, expanded: bool },
    Entry { event: Event, cat: Category },
    ShowMore { cat: Category, remaining: usize },
    Empty { cat: Category },
}

fn build_rows(events: &[Event], expanded: &[bool; 3]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (ci, &cat) in CATEGORIES.iter().enumerate() {
        let items: Vec<&Event> = events.iter().filter(|e| Category::of(&e.kind) == cat).collect();
        rows.push(Row::Header {
            cat,
            count: items.len(),
            expanded: expanded[ci],
        });
        if items.is_empty() {
            rows.push(Row::Empty { cat });
            continue;
        }
        let shown = if expanded[ci] { items.len() } else { items.len().min(PREVIEW_COUNT) };
        for item in &items[..shown] {
            rows.push(Row::Entry {
                event: (*item).clone(),
                cat,
            });
        }
        if items.len() > shown {
            rows.push(Row::ShowMore {
                cat,
                remaining: items.len() - shown,
            });
        }
    }
    rows
}

/// One list line: label on the left, time on the right.
fn entry_line(left_plain: &str, left_colored: &str, time: &str, cols: usize, active: bool, selected: bool) -> String {
    let left_w = cols.saturating_sub(tui::text_width(time) + 2);
    let padded = format!("{}  ", tui::pad_or_trim(left_plain, left_w));
    match (active, selected) {
        (true, true) => sty(ACTIVE_SEL, &format!("{}{}", padded, time)),
        (true, false) => sty(ACTIVE, &format!("{}{}", padded, time)),
        (false, true) => sty(SEL, &format!("{}{}", padded, time)),
        (false, false) => {
            let gap = left_w.saturating_sub(tui::text_width(left_plain)).max(1);
            format!("{}{}  {}", left_colored, " ".repeat(gap), dim(time))
        }
    }
}

fn draw_main(rows: &[Row], sel: usize, scroll: usize, total_events: usize) {
    let enter_label = match rows.get(sel) {
        Some(Row::Entry { .. }) => "Detail",
        _ => "Expand",
    };
    tui::draw_navbar(&[vec![nav("Nav", "Navigate"), nav("Ent", enter_label), nav("Esc", "Back")]]);

    let cols = tui::cols();
    let v = vis();
    let mut out = String::new();

    for i in 0..v {
        out.push_str(&format!("{}{}", at(START + i, 1), CLR));
        let row = match rows.get(scroll + i) {
            Some(r) => r,
            None => continue,
        };
        let active = scroll + i == sel;

        let (raw, style) = match row {
            Row::Header { cat, count, expanded } => {
                let arrow = if *expanded { "▾ " } else { "▸ " };
                let count_str = if *count > 0 { format!("  ({})", count) } else { "  (empty)".to_string() };
                (format!("{}{}{}", arrow, cat.label(), count_str), format!("{};1", cat.color()))
            }
            Row::Empty { cat } => (format!("    {}", cat.empty_text()), "2".to_string()),
            Row::ShowMore { cat, remaining } => (
                format!("    ↓ {} more — press enter to show", remaining),
                format!("{};1", cat.color()),
            ),
            Row::Entry { event, cat } => {
                let tag = kind_tag(&event.kind);
                let time = local_hm(event.ts);
                let left_w = cols.saturating_sub(tui::text_width(&time) + 2);
                let max_lbl = left_w.saturating_sub(4 + tag.len() + 1).max(8);
                let plain = format!("    {}{}", tag, tui::truncate(&event.label, max_lbl));
                let colored = sty(cat.color(), &plain);
                out.push_str(&entry_line(&plain, &colored, &time, cols, active, false));
                continue;
            }
        };

        if active {
            out.push_str(&sty(ACTIVE, &tui::pad_or_trim(&raw, cols)));
        } else {
            out.push_str(&sty(&style, &raw));
        }
    }
    tui::w(&out);

    let left = if total_events > 0 {
        format!("Activity  {} event{}", total_events, if total_events == 1 { "" } else { "s" })
    } else {
        "Activity  (no events yet)".to_string()
    };
    tui::draw_bottom_bar(&left, &tui::scroll_hint(rows.len(), scroll, v));
}

fn draw_detail(e: &Event) {
    tui::clear_screen();
    tui::draw_navbar(&[vec![nav("Esc", "Back")]]);

    let cat = Category::of(&e.kind);
    let mut lines: Vec<String> = vec![
        String::new(),
        format!(
            "  {}{}{}  {}",
            sty(&format!("{};1", cat.color()), cat.label()),
            dim("  ·  "),
            kind_tag_colored(&e.kind).trim_end(),
            dim(&local_hm(e.ts))
        ),
        format!("  {}", dim(&format!("id: {}", e.id))),
        String::new(),
        format!("  {}", dim("what")),
        format!("  {}", sty("37", &e.label)),
    ];
    if !e.detail.is_empty() {
        lines.push(String::new());
        lines.push(format!("  {}", dim("detail")));
        for dl in e.detail.split('\n') {
            lines.push(format!("  {}", sty("37", dl)));
        }
    }

    let v = vis();
    let mut out = String::new();
    for i in 0..v {
        out.push_str(&format!("{}{}", at(START + i, 1), CLR));
        if let Some(line) = lines.get(i) {
            out.push_str(line);
        }
    }
    tui::w(&out);
    let short: String = e.label.chars().take(40).collect();
    tui::draw_bottom_bar(&short, "");
}

/// Shows one event. Returns true when the whole viewer should close (Ctrl+C).
fn show_detail(e: &Event) -> bool {
    draw_detail(e);
    loop {
        match read_key() {
            Key::Ctrl('c') | Key::Eof => return true,
            Key::Esc | Key::Char('q') => {
                tui::clear_screen();
                return false;
            }
            Key::Resize => draw_detail(e),
            _ => {}
        }
    }
}

enum EditOutcome {
    Back,
    CloseAll,
    Use(String),
}

struct Editor {
    cat: Category,
    events: Vec<Event>,
    sel: usize,
    scroll: usize,
    selected: Vec<String>,
}

impl Editor {
    fn is_cmd(&self) -> bool {
        self.cat == Category::Commands
    }

    fn reload(&mut self) {
        self.events = activity::load()
            .into_iter()
            .filter(|e| Category::of(&e.kind) == self.cat)
            .collect();
        self.sel = self.sel.min(self.events.len().saturating_sub(1));
    }

    fn draw(&mut self) {
        let v = vis();
        tui::adjust_scroll(self.sel, &mut self.scroll, v);
        let is_cmd = self.is_cmd();

        tui::draw_navbar(&[vec![
            nav("Nav", "Navigate"),
            nav("Spc", "Select"),
            nav("A", "Select All"),
            nav("Ent", if is_cmd { "Use" } else { "Detail" }),
            nav("X", "Delete"),
            nav("D", "Delete All"),
            nav("Esc", if self.selected.is_empty() { "Back" } else { "Deselect" }),
        ]]);

        let cols = tui::cols();
        let mut out = String::new();

        if self.events.is_empty() {
            out.push_str(&format!(
                "{}{}{}",
                at(START, 1),
                CLR,
                dim(&format!("  ({})", self.cat.empty_text()))
            ));
            for i in 1..v {
                out.push_str(&format!("{}{}", at(START + i, 1), CLR));
            }
        } else {
            for i in 0..v {
                out.push_str(&format!("{}{}", at(START + i, 1), CLR));
                let e = match self.events.get(self.scroll + i) {
                    Some(e) => e,
                    None => continue,
                };
                let active = self.scroll + i == self.sel;
                let is_sel = self.selected.contains(&e.id);
                let time = local_hm(e.ts);
                let left_w = cols.saturating_sub(tui::text_width(&time) + 2);
                let tag = if is_cmd { String::new() } else { format!("{} ", kind_tag(&e.kind)) };
                let lbl = tui::truncate(&e.label, left_w.saturating_sub(4 + tag.len()));
                let plain = format!("    {}{}", tag, lbl);
                let colored = if is_cmd {
                    sty(self.cat.color(), &plain)
                } else {
                    format!("    {} {}", kind_tag_colored(&e.kind), sty(self.cat.color(), &lbl))
                };
                out.push_str(&entry_line(&plain, &colored, &time, cols, active, is_sel));
            }
        }
        tui::w(&out);

        let mut left = format!("{}  {}", self.cat.label(), self.events.len());
        if !self.selected.is_empty() {
            left.push_str(&fg("35", &format!("  {} sel", self.selected.len())));
        }
        tui::draw_bottom_bar(&left, &tui::scroll_hint(self.events.len(), self.scroll, v));
    }

    fn run(&mut self) -> EditOutcome {
        tui::clear_screen();
        self.draw();

        loop {
            match read_key() {
                Key::Up => self.sel = self.sel.saturating_sub(1),
                Key::Down => {
                    if self.sel + 1 < self.events.len() {
                        self.sel += 1;
                    }
                }
                Key::Esc | Key::Ctrl('c') => {
                    if self.selected.is_empty() {
                        return EditOutcome::Back;
                    }
                    self.selected.clear();
                }
                Key::Eof => return EditOutcome::CloseAll,
                Key::Char(' ') => {
                    if let Some(e) = self.events.get(self.sel) {
                        let id = e.id.clone();
                        if self.selected.contains(&id) {
                            self.selected.retain(|s| s != &id);
                        } else {
                            self.selected.push(id);
                        }
                    }
                }
                Key::Char('a') => {
                    if self.selected.len() == self.events.len() {
                        self.selected.clear();
                    } else {
                        self.selected = self.events.iter().map(|e| e.id.clone()).collect();
                    }
                }
                Key::Enter => {
                    let event = match self.events.get(self.sel) {
                        Some(e) => e.clone(),
                        None => continue,
                    };
                    if self.is_cmd() {
                        return EditOutcome::Use(event.label);
                    }
                    if show_detail(&event) {
                        return EditOutcome::CloseAll;
                    }
                }
                Key::Char('x') | Key::Backspace => {
                    let targets: Vec<String> = if !self.selected.is_empty() {
                        self.selected.clone()
                    } else {
                        self.events.get(self.sel).map(|e| vec![e.id.clone()]).unwrap_or_default()
                    };
                    if targets.is_empty() {
                        continue;
                    }
                    let title = if self.selected.is_empty() {
                        "DELETE EVENT?".to_string()
                    } else {
                        format!("DELETE {} ITEMS?", self.selected.len())
                    };
                    let confirmed = tui::popup_input(&title, None, &[], &mut |_| self.draw()).is_some();
                    tui::clear_screen();
                    if confirmed {
                        activity::delete_by_ids(&targets);
                        self.selected.clear();
                        self.reload();
                        if self.events.is_empty() {
                            return EditOutcome::Back;
                        }
                    }
                }
                Key::Char('d') => {
                    if self.events.is_empty() {
                        continue;
                    }
                    let title = format!("DELETE ALL {}?", self.cat.label().to_uppercase());
                    let confirmed = tui::popup_input(&title, None, &[], &mut |_| self.draw()).is_some();
                    tui::clear_screen();
                    if confirmed {
                        activity::delete_category(self.cat);
                        return EditOutcome::Back;
                    }
                }
                Key::Resize => tui::clear_screen(),
                _ => continue,
            }
            self.draw();
        }
    }
}

/// Shows the viewer. Returns a command to put on the prompt when the user
/// chose "Use" on one.
pub fn show() -> Option<String> {
    // Command events whose command has since been removed from the shell
    // history are dropped, so the two lists stay in step.
    let live = history::load();
    let live_cmds: Vec<&str> = live.iter().map(|e| e.cmd.as_str()).collect();
    let mut events = activity::prune_commands(&live_cmds);

    let mut expanded = [false; 3];
    let mut rows = build_rows(&events, &expanded);
    let mut sel = 0usize;
    let mut scroll = 0usize;

    let _screen = Screen::enter();
    tui::clear_screen();
    draw_main(&rows, sel, scroll, events.len());

    loop {
        match read_key() {
            Key::Up => sel = sel.saturating_sub(1),
            Key::Down => {
                if sel + 1 < rows.len() {
                    sel += 1;
                }
            }
            Key::Ctrl('c') | Key::Esc | Key::Char('q') | Key::Eof => return None,
            Key::Enter => match rows.get(sel) {
                Some(Row::Header { cat, .. }) => {
                    let mut editor = Editor {
                        cat: *cat,
                        events: Vec::new(),
                        sel: 0,
                        scroll: 0,
                        selected: Vec::new(),
                    };
                    editor.reload();
                    match editor.run() {
                        EditOutcome::CloseAll => return None,
                        EditOutcome::Use(cmd) => return Some(cmd),
                        EditOutcome::Back => {}
                    }
                    events = activity::load();
                    tui::clear_screen();
                }
                Some(Row::ShowMore { cat, .. }) => {
                    if let Some(ci) = CATEGORIES.iter().position(|c| c == cat) {
                        expanded[ci] = true;
                    }
                }
                Some(Row::Entry { event, .. }) => {
                    if show_detail(event) {
                        return None;
                    }
                }
                _ => continue,
            },
            Key::Resize => tui::clear_screen(),
            _ => continue,
        }

        rows = build_rows(&events, &expanded);
        sel = sel.min(rows.len().saturating_sub(1));
        tui::adjust_scroll(sel, &mut scroll, vis());
        draw_main(&rows, sel, scroll, events.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, label: &str) -> Event {
        Event {
            id: label.to_string(),
            kind: kind.to_string(),
            label: label.to_string(),
            detail: String::new(),
            ts: 1,
        }
    }

    #[test]
    fn collapsed_category_shows_five_then_a_more_row() {
        let events: Vec<Event> = (0..8).map(|i| event("command", &format!("c{}", i))).collect();
        let rows = build_rows(&events, &[false; 3]);
        // header + 5 entries + "more", then two empty categories (header + empty).
        assert_eq!(rows.len(), 7 + 4);
        assert!(matches!(rows[6], Row::ShowMore { remaining: 3, .. }));

        let rows = build_rows(&events, &[true, false, false]);
        assert_eq!(rows.len(), 9 + 4);
    }

    #[test]
    fn events_land_in_their_category() {
        let events = vec![event("trash", "t"), event("rename", "r")];
        let rows = build_rows(&events, &[false; 3]);
        assert!(matches!(rows[0], Row::Header { count: 0, .. }));
        assert!(matches!(rows[2], Row::Header { count: 1, .. }));
        assert!(matches!(rows[4], Row::Header { count: 1, .. }));
    }
}
