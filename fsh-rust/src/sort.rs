//! Sort orders and the "Sort by" picker (port of sort.ts).
//!
//! The label shown next to `[S] Sort:` is the picker's own label for the
//! current order. The TypeScript version built it separately and got several
//! of them backwards ("Date newest" for oldest-first, "Size A>Z").

use crate::keys::{read_key, Key};
use crate::tui::{self, at, dim, fg, sty, ACTIVE, CLR};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LsKey {
    Name,
    Type,
    Size,
    Date,
    Hidden,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LsSort {
    pub key: LsKey,
    pub dir: SortDir,
}

pub const DEFAULT_LS_SORT: LsSort = LsSort { key: LsKey::Type, dir: SortDir::Asc };

pub const LS_OPTIONS: [(&str, LsSort); 8] = [
    ("Name A>Z", LsSort { key: LsKey::Name, dir: SortDir::Asc }),
    ("Name Z>A", LsSort { key: LsKey::Name, dir: SortDir::Desc }),
    ("Type", LsSort { key: LsKey::Type, dir: SortDir::Asc }),
    ("Size large", LsSort { key: LsKey::Size, dir: SortDir::Desc }),
    ("Size small", LsSort { key: LsKey::Size, dir: SortDir::Asc }),
    ("Date newest", LsSort { key: LsKey::Date, dir: SortDir::Desc }),
    ("Date oldest", LsSort { key: LsKey::Date, dir: SortDir::Asc }),
    ("Hidden last", LsSort { key: LsKey::Hidden, dir: SortDir::Asc }),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LogKey {
    Date,
    Kind,
    Status,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LogSort {
    pub key: LogKey,
    pub dir: SortDir,
}

pub const DEFAULT_LOG_SORT: LogSort = LogSort { key: LogKey::Date, dir: SortDir::Desc };

pub const LOG_OPTIONS: [(&str, LogSort); 6] = [
    ("Date newest", LogSort { key: LogKey::Date, dir: SortDir::Desc }),
    ("Date oldest", LogSort { key: LogKey::Date, dir: SortDir::Asc }),
    ("Kind A>Z", LogSort { key: LogKey::Kind, dir: SortDir::Asc }),
    ("Kind Z>A", LogSort { key: LogKey::Kind, dir: SortDir::Desc }),
    ("Status done", LogSort { key: LogKey::Status, dir: SortDir::Asc }),
    ("Status err", LogSort { key: LogKey::Status, dir: SortDir::Desc }),
];

/// The picker's label for `current`, and its position in `options`.
pub fn label_of<T: PartialEq + Copy>(options: &[(&'static str, T)], current: T) -> (&'static str, Option<usize>) {
    match options.iter().position(|(_, value)| *value == current) {
        Some(idx) => (options[idx].0, Some(idx)),
        None => ("Custom", None),
    }
}

const COLS_PER_ROW: usize = 4;

/// Shows the sort picker just above `anchor_row` and returns the option the
/// user chose, or None when cancelled. The caller redraws its screen after.
pub fn pick<T: PartialEq + Copy>(options: &[(&'static str, T)], current: T, anchor_row: usize) -> Option<T> {
    let active = label_of(options, current).1;
    let mut sel = active.unwrap_or(0);

    let col_w = options.iter().map(|(label, _)| label.chars().count()).max().unwrap_or(0) + 5;
    let grid_rows = options.len().div_ceil(COLS_PER_ROW);
    let inner_w = COLS_PER_ROW * col_w;
    let box_h = grid_rows + 2;
    let start_row = anchor_row.saturating_sub(box_h).max(1);
    let header = " Sort by ";

    loop {
        let mut out = String::new();
        let right_dash = inner_w.saturating_sub(header.len() + 1);
        out.push_str(&format!(
            "{}{}\x1b[0m{}",
            at(start_row, 1),
            CLR,
            dim(&format!("┌─{}{}┐", header, "─".repeat(right_dash)))
        ));
        for r in 0..grid_rows {
            let mut row = String::new();
            for c in 0..COLS_PER_ROW {
                let i = r * COLS_PER_ROW + c;
                let Some((label, _)) = options.get(i) else {
                    row.push_str(&" ".repeat(col_w));
                    continue;
                };
                let is_active = active == Some(i);
                let bullet = if is_active { "●" } else { "○" };
                let padding = col_w.saturating_sub(3 + label.chars().count());
                if i == sel {
                    row.push_str(&sty(ACTIVE, &format!(" {} {}{}", bullet, label, " ".repeat(padding))));
                } else if is_active {
                    row.push_str(&format!("{}{}{}", fg("36", " ● "), sty("37", label), " ".repeat(padding)));
                } else {
                    row.push_str(&format!("{}{}", dim(&format!(" ○ {}", label)), " ".repeat(padding)));
                }
            }
            out.push_str(&format!(
                "{}{}\x1b[0m{}{}{}",
                at(start_row + 1 + r, 1),
                CLR,
                dim("│"),
                row,
                dim("│")
            ));
        }
        out.push_str(&format!(
            "{}{}\x1b[0m{}",
            at(start_row + box_h - 1, 1),
            CLR,
            dim(&format!("└{}┘", "─".repeat(inner_w)))
        ));
        tui::w(&out);

        match read_key() {
            Key::Ctrl('c') | Key::Esc | Key::Eof => return None,
            Key::Enter => return Some(options[sel].1),
            Key::Right => sel = (sel + 1).min(options.len() - 1),
            Key::Left => sel = sel.saturating_sub(1),
            Key::Down => sel = (sel + COLS_PER_ROW).min(options.len() - 1),
            Key::Up => sel = sel.saturating_sub(COLS_PER_ROW),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_match_the_picker() {
        assert_eq!(label_of(&LS_OPTIONS, DEFAULT_LS_SORT), ("Type", Some(2)));
        assert_eq!(label_of(&LOG_OPTIONS, DEFAULT_LOG_SORT), ("Date newest", Some(0)));
        let oldest = LogSort { key: LogKey::Date, dir: SortDir::Asc };
        assert_eq!(label_of(&LOG_OPTIONS, oldest).0, "Date oldest");
    }
}
