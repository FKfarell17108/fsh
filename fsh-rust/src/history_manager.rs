//! Command history manager screen (port of `showHistoryManager` in
//! historyManager.ts). Opened with Tab on an empty prompt.

use crate::activity;
use crate::history::HistoryEntry;
use crate::keys::{read_key, Key};
use crate::tui::{self, at, dim, fg, nav, sty, Screen, ACTIVE, ACTIVE_SEL, CLR, SEL};
use crate::util::{local_hm, now_ms, today_midnight_ms};

const NAV_ROWS: usize = 2;
const DAY_MS: u64 = 86_400_000;
const HOUR_MS: u64 = 3_600_000;

struct Bucket {
    label: &'static str,
    entries: Vec<HistoryEntry>,
}

/// Groups entries (newest first) into Last hour / Today / Yesterday /
/// This week / Older, dropping empty groups.
fn group_by_time(entries: &[HistoryEntry], now: u64, today: u64) -> Vec<Bucket> {
    let yesterday = today.saturating_sub(DAY_MS);
    let week = today.saturating_sub(7 * DAY_MS);
    let labels = ["Last hour", "Today", "Yesterday", "This week", "Older"];
    let mut buckets: Vec<Bucket> = labels
        .iter()
        .map(|label| Bucket {
            label,
            entries: Vec::new(),
        })
        .collect();

    for e in entries {
        let idx = if e.ts == 0 || e.ts < week {
            4
        } else if e.ts < yesterday {
            3
        } else if e.ts < today {
            2
        } else if now.saturating_sub(e.ts) < HOUR_MS {
            0
        } else {
            1
        };
        buckets[idx].entries.push(e.clone());
    }

    buckets.retain(|b| !b.entries.is_empty());
    buckets
}

#[derive(Clone, Copy)]
enum Row {
    Header(usize),
    Entry(usize, usize),
}

struct Manager {
    buckets: Vec<Bucket>,
    rows: Vec<Row>,
    selected: Vec<String>,
    cursor: usize,
    scroll: usize,
}

impl Manager {
    fn build_rows(&mut self) {
        self.rows.clear();
        for (bi, b) in self.buckets.iter().enumerate() {
            if b.entries.is_empty() {
                continue;
            }
            self.rows.push(Row::Header(bi));
            for ei in 0..b.entries.len() {
                self.rows.push(Row::Entry(bi, ei));
            }
        }
    }

    fn vis(&self) -> usize {
        tui::rows().saturating_sub(NAV_ROWS + 2).max(1)
    }

    fn total(&self) -> usize {
        self.buckets.iter().map(|b| b.entries.len()).sum()
    }

    fn is_selected(&self, cmd: &str) -> bool {
        self.selected.iter().any(|s| s == cmd)
    }

    fn bucket_all_selected(&self, bi: usize) -> bool {
        let b = &self.buckets[bi];
        !b.entries.is_empty() && b.entries.iter().all(|e| self.is_selected(&e.cmd))
    }

    fn remaining(&self) -> Vec<HistoryEntry> {
        self.buckets.iter().flat_map(|b| b.entries.iter().cloned()).collect()
    }

    fn toggle_select(&mut self) {
        match self.rows.get(self.cursor).copied() {
            Some(Row::Header(bi)) => {
                let cmds: Vec<String> = self.buckets[bi].entries.iter().map(|e| e.cmd.clone()).collect();
                if self.bucket_all_selected(bi) {
                    self.selected.retain(|s| !cmds.contains(s));
                } else {
                    for cmd in cmds {
                        if !self.is_selected(&cmd) {
                            self.selected.push(cmd);
                        }
                    }
                }
            }
            Some(Row::Entry(bi, ei)) => {
                let cmd = self.buckets[bi].entries[ei].cmd.clone();
                if self.is_selected(&cmd) {
                    self.selected.retain(|s| s != &cmd);
                } else {
                    self.selected.push(cmd);
                }
            }
            None => {}
        }
    }

    fn select_all(&mut self) {
        if self.selected.len() == self.total() {
            self.selected.clear();
        } else {
            self.selected = self.remaining().into_iter().map(|e| e.cmd).collect();
        }
    }

    /// Commands the delete key would remove right now.
    fn delete_targets(&self) -> Vec<String> {
        if !self.selected.is_empty() {
            return self.selected.clone();
        }
        match self.rows.get(self.cursor).copied() {
            Some(Row::Header(bi)) => self.buckets[bi].entries.iter().map(|e| e.cmd.clone()).collect(),
            Some(Row::Entry(bi, ei)) => vec![self.buckets[bi].entries[ei].cmd.clone()],
            None => Vec::new(),
        }
    }

    fn delete(&mut self, targets: &[String]) {
        for b in &mut self.buckets {
            b.entries.retain(|e| !targets.contains(&e.cmd));
        }
        self.selected.clear();
        activity::delete_command_events(targets);
        self.build_rows();
        self.cursor = self.cursor.min(self.rows.len().saturating_sub(1));
    }

    fn render(&mut self) {
        let vis = self.vis();
        tui::adjust_scroll(self.cursor, &mut self.scroll, vis);

        tui::draw_navbar(&[vec![
            nav("Nav", "Navigate"),
            nav("Spc", "Select"),
            nav("A", "Select All"),
            nav("Ent", "Use Command"),
            nav("X", "Delete"),
            nav("D", "Delete All"),
            nav("Esc", if self.selected.is_empty() { "Close" } else { "Deselect" }),
        ]]);

        let start = NAV_ROWS + 2;
        let cols = tui::cols();
        let mut out = String::new();

        for i in 0..vis {
            out.push_str(&format!("{}{}", at(start + i, 1), CLR));
            let row = match self.rows.get(self.scroll + i) {
                Some(r) => *r,
                None => continue,
            };
            let active = self.scroll + i == self.cursor;

            match row {
                Row::Header(bi) => {
                    let b = &self.buckets[bi];
                    let all_sel = self.bucket_all_selected(bi);
                    let raw = format!("    {}  ({} commands)", b.label, b.entries.len());
                    let styled = match (active, all_sel) {
                        (true, true) => sty(ACTIVE_SEL, &tui::pad_or_trim(&raw, cols)),
                        (true, false) => sty("43;30;1", &tui::pad_or_trim(&raw, cols)),
                        (false, true) => sty(SEL, &raw),
                        (false, false) => sty("33;1", &raw),
                    };
                    out.push_str(&styled);
                }
                Row::Entry(bi, ei) => {
                    let e = &self.buckets[bi].entries[ei];
                    let is_sel = self.is_selected(&e.cmd);
                    let time = if e.ts > 0 { local_hm(e.ts) } else { "     ".to_string() };
                    let left_w = cols.saturating_sub(tui::text_width(&time) + 2);
                    let display = tui::truncate(&e.cmd, left_w.saturating_sub(4));
                    let raw_left = format!("    {}", display);
                    let padded = format!("{}  ", tui::pad_or_trim(&raw_left, left_w));

                    let styled = match (active, is_sel) {
                        (true, true) => sty(ACTIVE_SEL, &format!("{}{}", padded, time)),
                        (true, false) => sty(ACTIVE, &format!("{}{}", padded, time)),
                        (false, true) => sty(SEL, &format!("{}{}", padded, time)),
                        (false, false) => format!("{}{}", sty("37", &padded), dim(&time)),
                    };
                    out.push_str(&styled);
                }
            }
        }
        tui::w(&out);

        let n = self.total();
        let mut left = format!("History  {} command{}", n, if n == 1 { "" } else { "s" });
        if !self.selected.is_empty() {
            left.push_str(&fg("35", &format!("  {} sel", self.selected.len())));
        }
        tui::draw_bottom_bar(&left, &tui::scroll_hint(self.rows.len(), self.scroll, vis));
    }
}

/// Shows the history manager. `entries` is updated with whatever is left
/// after deletions. Returns the command the user picked, if any.
pub fn show(entries: &mut Vec<HistoryEntry>) -> Option<String> {
    let mut m = Manager {
        buckets: group_by_time(entries, now_ms(), today_midnight_ms()),
        rows: Vec::new(),
        selected: Vec::new(),
        cursor: 0,
        scroll: 0,
    };
    m.build_rows();

    let _screen = Screen::enter();
    tui::clear_screen();
    m.render();

    let picked = loop {
        match read_key() {
            Key::Up => m.cursor = m.cursor.saturating_sub(1),
            Key::Down => {
                if m.cursor + 1 < m.rows.len() {
                    m.cursor += 1;
                }
            }
            Key::Esc | Key::Ctrl('c') | Key::Char('q') => {
                if m.selected.is_empty() {
                    break None;
                }
                m.selected.clear();
            }
            Key::Eof => break None,
            Key::Char(' ') => m.toggle_select(),
            Key::Char('a') => m.select_all(),
            Key::Char('d') => {
                let confirmed =
                    tui::popup_input("DELETE ALL HISTORY?", None, &[], &mut |_| m.render()).is_some();
                tui::clear_screen();
                if confirmed {
                    for b in &mut m.buckets {
                        b.entries.clear();
                    }
                    activity::delete_all_command_events();
                    break None;
                }
            }
            Key::Char('x') | Key::Backspace => {
                let targets = m.delete_targets();
                if targets.is_empty() {
                    continue;
                }
                let title = if !m.selected.is_empty() {
                    format!("DELETE {} ITEMS?", m.selected.len())
                } else if matches!(m.rows.get(m.cursor), Some(Row::Header(_))) {
                    "DELETE BUCKET?".to_string()
                } else {
                    "DELETE COMMAND?".to_string()
                };
                let confirmed = tui::popup_input(&title, None, &[], &mut |_| m.render()).is_some();
                tui::clear_screen();
                if confirmed {
                    m.delete(&targets);
                    if m.rows.is_empty() {
                        break None;
                    }
                }
            }
            Key::Enter => {
                if let Some(Row::Entry(bi, ei)) = m.rows.get(m.cursor).copied() {
                    break Some(m.buckets[bi].entries[ei].cmd.clone());
                }
                continue;
            }
            Key::Resize => tui::clear_screen(),
            _ => continue,
        }
        m.render();
    };

    *entries = m.remaining();
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(cmd: &str, ts: u64) -> HistoryEntry {
        HistoryEntry {
            cmd: cmd.to_string(),
            ts,
        }
    }

    #[test]
    fn buckets_by_age() {
        let today = 100 * DAY_MS;
        let now = today + 5 * HOUR_MS;
        let entries = vec![
            entry("recent", now - 60_000),
            entry("this-morning", today + 60_000),
            entry("yesterday", today - HOUR_MS),
            entry("this-week", today - 3 * DAY_MS),
            entry("old", today - 30 * DAY_MS),
            entry("no-timestamp", 0),
        ];
        let buckets = group_by_time(&entries, now, today);
        let labels: Vec<&str> = buckets.iter().map(|b| b.label).collect();
        assert_eq!(labels, ["Last hour", "Today", "Yesterday", "This week", "Older"]);
        assert_eq!(buckets[4].entries.len(), 2);
    }

    #[test]
    fn empty_buckets_are_dropped() {
        let today = 100 * DAY_MS;
        let buckets = group_by_time(&[entry("x", today + 1)], today + 2, today);
        assert_eq!(buckets.len(), 1);
        assert_eq!(buckets[0].label, "Last hour");
    }
}
