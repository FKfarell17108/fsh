//! Full-screen completion picker (port of `showPicker` in completion.ts).

use crate::keys::{read_key, Key};
use crate::tui::{self, at, dim, nav, sty, Screen, ACTIVE, CLR};

pub enum PickerResult {
    Selected(String),
    Cancelled,
    /// Tab was pressed: switch to the history manager.
    History,
}

const NAV_ROWS: usize = 2;

struct Picker<'a> {
    candidates: &'a [String],
    sel: usize,
    scroll: usize,
}

impl<'a> Picker<'a> {
    fn col_width(&self) -> usize {
        let longest = self.candidates.iter().map(|c| tui::text_width(c)).max().unwrap_or(0);
        (longest + 2).max(16)
    }

    fn per_row(&self) -> usize {
        (tui::cols() / self.col_width()).max(1)
    }

    fn total_rows(&self) -> usize {
        self.candidates.len().div_ceil(self.per_row())
    }

    fn vis(&self) -> usize {
        tui::rows().saturating_sub(NAV_ROWS + 2).max(1)
    }

    fn adjust_scroll(&mut self) {
        let row = self.sel / self.per_row();
        let vis = self.vis();
        tui::adjust_scroll(row, &mut self.scroll, vis);
    }

    fn left_text(&self) -> String {
        let dirs = self.candidates.iter().filter(|c| c.ends_with('/')).count();
        let others = self.candidates.len() - dirs;
        let mut parts = Vec::new();
        if dirs > 0 {
            parts.push(format!("{}d", dirs));
        }
        if others > 0 {
            parts.push(format!("{} item{}", others, if others == 1 { "" } else { "s" }));
        }
        parts.join("  ")
    }

    fn draw(&self) {
        tui::draw_navbar(&[vec![
            nav("Nav", "Navigate"),
            nav("Ent", "Select"),
            nav("Esc", "Cancel"),
            nav("Tab", "History"),
        ]]);

        let start = NAV_ROWS + 2;
        let per_row = self.per_row();
        let width = self.col_width();
        let mut out = String::new();

        for row in 0..self.vis() {
            out.push_str(&format!("{}{} ", at(start + row, 1), CLR));
            for col in 0..per_row {
                let i = (self.scroll + row) * per_row + col;
                let name = match self.candidates.get(i) {
                    Some(n) => n,
                    None => break,
                };
                let padded = tui::pad_end(name, width);
                let hidden = name.starts_with('.');
                let styled = if i == self.sel {
                    sty(ACTIVE, &padded)
                } else if name.ends_with('/') {
                    sty(if hidden { "36" } else { "34;1" }, &padded)
                } else {
                    sty(if hidden { "90" } else { "37" }, &padded)
                };
                out.push_str(&styled);
            }
        }
        if self.candidates.is_empty() {
            out.push_str(&format!("{}{}{}", at(start, 1), CLR, dim("  (no matches)")));
        }
        tui::w(&out);

        tui::draw_bottom_bar(
            &self.left_text(),
            &tui::scroll_hint(self.total_rows(), self.scroll, self.vis()),
        );
    }
}

pub fn show(candidates: &[String]) -> PickerResult {
    if candidates.is_empty() {
        return PickerResult::Cancelled;
    }
    let mut p = Picker {
        candidates,
        sel: 0,
        scroll: 0,
    };

    let _screen = Screen::enter();
    tui::clear_screen();
    p.draw();

    loop {
        let per_row = p.per_row() as isize;
        let last = candidates.len() as isize - 1;
        let mut idx = p.sel as isize;

        match read_key() {
            Key::Ctrl('c') | Key::Esc | Key::Eof => return PickerResult::Cancelled,
            Key::Tab => return PickerResult::History,
            Key::Enter => return PickerResult::Selected(candidates[p.sel].clone()),
            Key::Up => idx -= per_row,
            Key::Down => idx += per_row,
            Key::Right => idx += 1,
            Key::Left => idx -= 1,
            Key::Home => idx = 0,
            Key::End => idx = last,
            Key::Resize => tui::clear_screen(),
            _ => continue,
        }

        p.sel = idx.clamp(0, last) as usize;
        p.adjust_scroll();
        p.draw();
    }
}
