//! Full-screen drawing helpers shared by every TUI screen (port of tui.ts and
//! of `showPopupInput` from interactiveLs.ts).

use crate::keys::{read_key, Key};
use crate::term::{self, RawMode};
use std::io::Write;
use unicode_width::UnicodeWidthChar;

pub fn w(s: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(s.as_bytes());
    let _ = out.flush();
}

/// Cursor to row `r`, column `c` (both 1-based).
pub fn at(r: usize, c: usize) -> String {
    format!("\x1b[{};{}H", r, c)
}

/// Erases the current line.
pub const CLR: &str = "\x1b[2K";

pub fn cols() -> usize {
    term::size().0
}

pub fn rows() -> usize {
    term::size().1
}

pub fn clear_screen() {
    w("\x1b[2J");
}

/// Wraps `s` in the given SGR codes and resets all attributes afterwards.
pub fn sty(codes: &str, s: &str) -> String {
    format!("\x1b[{}m{}\x1b[0m", codes, s)
}

/// Colours `s` and restores only the foreground colour afterwards, so it can
/// sit inside text that carries another attribute such as dim.
pub fn fg(code: &str, s: &str) -> String {
    format!("\x1b[{}m{}\x1b[39m", code, s)
}

/// SGR parameters for a `#RRGGBB` foreground colour.
pub fn hex_code(color: &str) -> String {
    let c = color.trim_start_matches('#');
    let part = |i: usize| u8::from_str_radix(c.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255);
    format!("38;2;{};{};{}", part(0), part(2), part(4))
}

pub fn hex(color: &str, s: &str) -> String {
    sty(&hex_code(color), s)
}

pub fn dim(s: &str) -> String {
    sty("2", s)
}

// Style shorthands matching the chalk chains used in the TypeScript screens.
pub const ACTIVE: &str = "47;30;1"; // bgWhite.black.bold
pub const ACTIVE_SEL: &str = "45;37;1"; // bgMagenta.white.bold
pub const SEL: &str = "35;1"; // magenta.bold

pub fn char_width(c: char) -> usize {
    UnicodeWidthChar::width(c).unwrap_or(0)
}

/// Removes every CSI escape sequence.
pub fn strip_csi(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\x1b' && chars.get(i + 1) == Some(&'[') {
            let mut j = i + 2;
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == ';' || chars[j] == '?') {
                j += 1;
            }
            if j < chars.len() && ('\x40'..='\x7e').contains(&chars[j]) {
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Width of `s` on screen, ignoring escape sequences.
pub fn visible_len(s: &str) -> usize {
    strip_csi(s).chars().map(char_width).sum()
}

/// Plain-text width (no escape sequences expected).
pub fn text_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// Shortens plain text to at most `max` columns, ending in "…" when cut.
pub fn truncate(s: &str, max: usize) -> String {
    if text_width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    let limit = max.saturating_sub(1);
    for c in s.chars() {
        let cw = char_width(c);
        if used + cw > limit {
            break;
        }
        out.push(c);
        used += cw;
    }
    out.push('…');
    out
}

/// Pads plain text with spaces up to `width` columns.
pub fn pad_end(s: &str, width: usize) -> String {
    let used = text_width(s);
    if used >= width {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(width - used))
    }
}

/// Pads `s` to `width` columns, or cuts it when longer. Escape sequences in
/// `s` are kept and do not count towards the width.
pub fn pad_or_trim(s: &str, width: usize) -> String {
    let vlen = visible_len(s);
    if vlen < width {
        return format!("{}{}", s, " ".repeat(width - vlen));
    }
    if vlen == width {
        return s.to_string();
    }

    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut count = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\x1b' {
            if let Some(end) = chars[i..].iter().position(|&c| c == 'm') {
                out.extend(&chars[i..=i + end]);
                i += end + 1;
                continue;
            }
        }
        let cw = char_width(chars[i]);
        if count + cw > width {
            break;
        }
        out.push(chars[i]);
        count += cw;
        i += 1;
    }
    out.push_str(&" ".repeat(width.saturating_sub(count)));
    out.push_str("\x1b[0m");
    out
}

#[derive(Clone, Copy, PartialEq)]
// Not every colour is used by a screen yet.
#[allow(dead_code)]
pub enum NavColor {
    Default,
    Green,
    Yellow,
    Red,
    Cyan,
}

#[derive(Clone)]
pub struct NavItem {
    pub key: String,
    pub label: String,
    pub color: NavColor,
}

pub fn nav(key: &str, label: &str) -> NavItem {
    NavItem {
        key: key.to_string(),
        label: label.to_string(),
        color: NavColor::Default,
    }
}

pub fn nav_colored(key: &str, label: &str, color: NavColor) -> NavItem {
    NavItem {
        key: key.to_string(),
        label: label.to_string(),
        color,
    }
}

fn key_block(key: &str, color: NavColor) -> String {
    let codes = match color {
        NavColor::Green => "42;30;1",
        NavColor::Yellow => "43;30;1",
        NavColor::Red => "41;37;1",
        NavColor::Cyan => "46;30;1",
        NavColor::Default => "47;30;1",
    };
    sty(codes, &format!(" {} ", key))
}

fn nav_key_w(items: &[NavItem]) -> usize {
    items.iter().map(|it| text_width(&it.key)).max().unwrap_or(0).max(3)
}

/// Columns a hint needs to show its label whole: key block, space, label.
fn nav_need(items: &[NavItem]) -> Vec<usize> {
    let key_block_w = nav_key_w(items) + 2;
    items.iter().map(|it| key_block_w + 1 + text_width(&it.label)).collect()
}

fn equal_slots(n: usize, cols: usize) -> Vec<usize> {
    let slot = cols / n;
    let mut v = vec![slot; n];
    v[n - 1] = cols - slot * (n - 1);
    v
}

/// Widths that fit `need`, with the spare columns shared out evenly.
fn spread_slots(need: &[usize], cols: usize) -> Vec<usize> {
    let n = need.len();
    let extra = cols - need.iter().sum::<usize>();
    let mut v: Vec<usize> = need.iter().map(|w| w + extra / n).collect();
    v[n - 1] += extra % n;
    v
}

/// Slot widths for every hint row. Equal slots when every label fits in
/// them; otherwise slots sized to the labels, kept in columns when the rows
/// have the same number of hints, so a narrow terminal shows "Navigate"
/// instead of "Naviga". Labels are cut only when even that does not fit.
fn nav_slots(rows: &[Vec<NavItem>], cols: usize) -> Vec<Vec<usize>> {
    let needs: Vec<Vec<usize>> = rows.iter().map(|r| nav_need(r)).collect();
    let fits = |need: &[usize], slots: &[usize]| need.iter().zip(slots).all(|(n, s)| n <= s);
    let n = rows.first().map_or(0, |r| r.len());

    if n > 0 && rows.iter().all(|r| r.len() == n) {
        let eq = equal_slots(n, cols);
        if needs.iter().all(|need| fits(need, &eq)) {
            return vec![eq; rows.len()];
        }
        let col_need: Vec<usize> = (0..n).map(|i| needs.iter().map(|need| need[i]).max().unwrap_or(0)).collect();
        if col_need.iter().sum::<usize>() <= cols {
            return vec![spread_slots(&col_need, cols); rows.len()];
        }
    }

    needs
        .iter()
        .map(|need| {
            if need.is_empty() {
                return Vec::new();
            }
            let eq = equal_slots(need.len(), cols);
            if !fits(need, &eq) && need.iter().sum::<usize>() <= cols {
                spread_slots(need, cols)
            } else {
                eq
            }
        })
        .collect()
}

fn render_nav_row(items: &[NavItem], slots: &[usize], cols: usize) -> String {
    if items.is_empty() {
        return sty("40", &" ".repeat(cols));
    }

    let key_w = nav_key_w(items);
    let key_block_w = key_w + 2;
    let mut out = String::new();

    for (item, &slot) in items.iter().zip(slots) {
        let key_pad = key_w.saturating_sub(text_width(&item.key));
        let left = key_pad / 2;
        let key_str = format!("{}{}{}", " ".repeat(left), item.key, " ".repeat(key_pad - left));
        let lab_avail = slot.saturating_sub(key_block_w + 1);
        let label = truncate(&item.label, lab_avail);
        let fill = lab_avail.saturating_sub(text_width(&label));
        out.push_str(&key_block(&key_str, item.color));
        out.push_str(&sty("40;37", &format!(" {}{}", label, " ".repeat(fill))));
    }

    out
}

const MAX_NAV_ROWS: usize = 2;

/// Draws the key-hint bar at the top of the screen, followed by a rule.
pub fn draw_navbar(nav_rows: &[Vec<NavItem>]) {
    let cols = cols();
    let mut out = String::new();

    if nav_rows.is_empty() {
        out.push_str(&format!("{}{}{}", at(1, 1), CLR, sty("40", &" ".repeat(cols))));
        out.push_str(&format!("{}{}{}", at(2, 1), CLR, dim(&"─".repeat(cols))));
        for r in 3..=MAX_NAV_ROWS + 1 {
            out.push_str(&format!("{}{}", at(r, 1), CLR));
        }
        w(&out);
        return;
    }

    let slots = nav_slots(nav_rows, cols);
    for (r, row) in nav_rows.iter().enumerate() {
        out.push_str(&format!("{}{}{}", at(r + 1, 1), CLR, render_nav_row(row, &slots[r], cols)));
    }
    out.push_str(&format!("{}{}{}", at(nav_rows.len() + 1, 1), CLR, dim(&"─".repeat(cols))));
    for r in nav_rows.len() + 2..=MAX_NAV_ROWS + 1 {
        out.push_str(&format!("{}{}", at(r, 1), CLR));
    }

    w(&out);
}

/// Draws the dim status line on the last row.
pub fn draw_bottom_bar(left: &str, right: &str) {
    let cols = cols();
    let ls = if left.is_empty() { String::new() } else { format!("  {}", left) };
    let rs = if right.is_empty() { String::new() } else { format!("{}  ", right) };
    let gap = cols.saturating_sub(visible_len(&ls) + visible_len(&rs));
    w(&format!(
        "{}{}\x1b[2m{}\x1b[22m{}\x1b[2m{}\x1b[0m",
        at(rows(), 1),
        CLR,
        ls,
        " ".repeat(gap),
        rs
    ));
}

/// "↓ N more" / "end" for a list of `total` rows, or "" when it all fits.
pub fn scroll_hint(total: usize, scroll_top: usize, vis: usize) -> String {
    if total <= vis {
        return String::new();
    }
    let shown = scroll_top + vis;
    if total > shown {
        format!("↓ {} more", total - shown)
    } else {
        "end".to_string()
    }
}

/// Keeps `sel` inside the visible window by moving `scroll`.
pub fn adjust_scroll(sel: usize, scroll: &mut usize, vis: usize) {
    if sel < *scroll {
        *scroll = sel;
    }
    if sel >= *scroll + vis {
        *scroll = sel + 1 - vis;
    }
}

/// The alternate screen in raw mode. Dropping it returns to the normal screen.
pub struct Screen {
    _raw: Option<RawMode>,
}

impl Screen {
    pub fn enter() -> Screen {
        let raw = RawMode::enable();
        w("\x1b[?1049h\x1b[?25l");
        Screen { _raw: raw }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        w("\x1b[2J\x1b[?25h\x1b[?1049l\x1b[0m");
    }
}

/// Switches back to the alternate screen after a nested view left it.
pub fn reenter_alt() {
    w("\x1b[?1049h\x1b[?25l\x1b[2J");
}

#[derive(PartialEq, Clone, Copy)]
enum Focus {
    Input,
    Yes,
    No,
}

/// A centred popup. With `def_val` it is a text prompt; without it, a Yes/No
/// confirmation. `render_bg` redraws the screen behind the popup and receives
/// the current input text, so a caller can filter live while the user types.
///
/// Returns the trimmed text (empty for a confirmation) on submit, or None when
/// cancelled.
pub fn popup_input(
    label: &str,
    def_val: Option<&str>,
    body_lines: &[String],
    render_bg: &mut dyn FnMut(&str),
) -> Option<String> {
    let has_input = def_val.is_some();
    let mut value: Vec<char> = def_val.unwrap_or("").chars().collect();
    let mut cursor = value.len();
    let mut focus = if has_input { Focus::Input } else { Focus::Yes };

    let result = loop {
        let text: String = value.iter().collect();
        render_bg(&text);
        draw_popup(label, has_input, body_lines, &value, cursor, focus);

        let key = read_key();
        if key == Key::Ctrl('c') || key == Key::Eof {
            break None;
        }

        if focus == Focus::Input {
            match key {
                Key::Enter => break Some(text.trim().to_string()),
                Key::Esc => break None,
                Key::Tab | Key::Down => focus = Focus::Yes,
                Key::Right => cursor = (cursor + 1).min(value.len()),
                Key::Left => cursor = cursor.saturating_sub(1),
                Key::Home | Key::Ctrl('a') => cursor = 0,
                Key::End | Key::Ctrl('e') => cursor = value.len(),
                Key::Delete => {
                    if cursor < value.len() {
                        value.remove(cursor);
                    }
                }
                Key::Backspace | Key::Ctrl('h') => {
                    if cursor > 0 {
                        cursor -= 1;
                        value.remove(cursor);
                    }
                }
                Key::Char(c) => {
                    value.insert(cursor, c);
                    cursor += 1;
                }
                _ => {}
            }
        } else {
            match key {
                Key::Enter => {
                    break if focus == Focus::Yes {
                        Some(text.trim().to_string())
                    } else {
                        None
                    }
                }
                Key::Tab => {
                    focus = match (focus, has_input) {
                        (Focus::Yes, _) => Focus::No,
                        (_, true) => Focus::Input,
                        (_, false) => Focus::Yes,
                    }
                }
                Key::Right => focus = Focus::No,
                Key::Left => focus = Focus::Yes,
                Key::Up if has_input => focus = Focus::Input,
                Key::Char('y') | Key::Char('Y') => break Some(text.trim().to_string()),
                Key::Char('n') | Key::Char('N') | Key::Esc => break None,
                _ => {}
            }
        }
    };

    w("\x1b[?25l");
    result
}

fn draw_popup(
    label: &str,
    has_input: bool,
    body_lines: &[String],
    value: &[char],
    cursor: usize,
    focus: Focus,
) {
    let (cols, rows) = term::size();
    let popup_w = cols.saturating_sub(10).min(48).max(20);
    let body_h = body_lines.len();
    let popup_h = 8 + body_h;
    let start_y = (rows.saturating_sub(popup_h) / 2).max(1);
    let start_x = (cols.saturating_sub(popup_w) / 2).max(1);
    let inner = popup_w - 2;
    let extra = if body_h > 0 { body_h + 1 } else { 0 };

    let mut out = String::new();
    out.push_str(&at(start_y, start_x));
    out.push_str(&sty("90", &format!("┏{}┓", "━".repeat(inner))));
    for i in 1..popup_h - 1 {
        out.push_str(&at(start_y + i, start_x));
        out.push_str(&sty("90", "┃"));
        out.push_str(&" ".repeat(inner));
        out.push_str(&sty("90", "┃"));
    }
    out.push_str(&at(start_y + popup_h - 1, start_x));
    out.push_str(&sty("90", &format!("┗{}┛", "━".repeat(inner))));

    let header = truncate(&format!(" {} ", label.to_uppercase()), inner);
    let header_x = start_x + popup_w.saturating_sub(text_width(&header)) / 2;
    out.push_str(&at(start_y + 1, header_x));
    out.push_str(&sty("1;37", &header));
    out.push_str(&at(start_y + 2, start_x + 2));
    out.push_str(&dim(&"─".repeat(popup_w - 4)));

    if body_h > 0 {
        for (i, line) in body_lines.iter().enumerate() {
            out.push_str(&at(start_y + 3 + i, start_x + 3));
            out.push_str(&pad_or_trim(line, popup_w - 6));
        }
        out.push_str(&at(start_y + 3 + body_h, start_x + 2));
        out.push_str(&dim(&"─".repeat(popup_w - 4)));
    }

    let input_w = popup_w - 8;
    let input_y = start_y + 4 + extra;
    let mut disp_cursor = cursor;

    if has_input {
        // Scroll the text horizontally so the cursor stays visible.
        let mut disp: Vec<char> = value.to_vec();
        if value.len() > input_w {
            let start = cursor.saturating_sub(input_w / 2).min(value.len() - input_w);
            disp = value[start..start + input_w].to_vec();
            disp_cursor = cursor - start;
            if start > 0 {
                disp[0] = '…';
            }
            if start + input_w < value.len() {
                let last = disp.len() - 1;
                disp[last] = '…';
            }
        }
        let shown: String = disp.iter().collect();
        let padded = pad_end(&shown, input_w);
        out.push_str(&at(input_y, start_x + 3));
        if focus == Focus::Input {
            out.push_str(&sty("36;1", "> "));
            out.push_str(&sty("37", &padded));
        } else {
            out.push_str(&dim("> "));
            out.push_str(&sty("90", &padded));
        }
        // Column of the cursor, allowing for wide characters before it.
        disp_cursor = disp.iter().take(disp_cursor).map(|&c| char_width(c)).sum();
    }

    let yes = if focus == Focus::Yes { sty(ACTIVE, "  Yes  ") } else { sty("32", "  Yes  ") };
    let no = if focus == Focus::No { sty(ACTIVE, "  No  ") } else { sty("31", "  No  ") };
    let footer = format!("{}     {}", yes, no);
    let footer_y = start_y + 6 + extra;
    out.push_str(&at(footer_y, start_x + popup_w.saturating_sub(visible_len(&footer)) / 2));
    out.push_str(&footer);

    if focus == Focus::Input {
        out.push_str(&format!("\x1b[{};{}H\x1b[?25h", input_y, start_x + 5 + disp_cursor));
    } else {
        out.push_str("\x1b[?25l");
    }
    w(&out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_len_ignores_escapes() {
        assert_eq!(visible_len("\x1b[1;31mab\x1b[0mc"), 3);
        assert_eq!(visible_len("日本"), 4);
    }

    #[test]
    fn truncate_adds_ellipsis() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
    }

    #[test]
    fn pad_or_trim_keeps_exact_width() {
        assert_eq!(visible_len(&pad_or_trim("abc", 6)), 6);
        assert_eq!(visible_len(&pad_or_trim("abcdefgh", 6)), 6);
        assert_eq!(visible_len(&pad_or_trim("\x1b[31mabcdefgh\x1b[0m", 4)), 4);
    }

    #[test]
    fn hex_colour_codes() {
        assert_eq!(hex_code("#FF8000"), "38;2;255;128;0");
    }

    fn browser_rows() -> Vec<Vec<NavItem>> {
        let row = |items: &[(&str, &str)]| items.iter().map(|(k, l)| nav(k, l)).collect::<Vec<_>>();
        vec![
            row(&[("Nav", "Navigate"), ("Spc", "Select"), ("A", "All"), ("Ent", "Enter"),
                  ("Tab", "Parent"), ("O", "Preview"), ("P", "Overlay"), ("Esc", "Deselect")]),
            row(&[("C", "Copy"), ("X", "Cut"), ("V", "Paste"), ("R", "Rename"),
                  ("M", "Move"), ("D", "Delete"), ("H", "History"), (".", "Hide Hidden")]),
        ]
    }

    #[test]
    fn nav_slots_stay_equal_when_labels_fit() {
        let rows = browser_rows();
        let slots = nav_slots(&rows, 150);
        assert_eq!(slots[0], equal_slots(8, 150));
        assert_eq!(slots[1], equal_slots(8, 150));
    }

    #[test]
    fn nav_slots_keep_labels_whole_in_a_narrow_terminal() {
        let rows = browser_rows();
        let slots = nav_slots(&rows, 109);
        // Same columns on both rows, filling the width, every label whole.
        assert_eq!(slots[0], slots[1]);
        assert_eq!(slots[0].iter().sum::<usize>(), 109);
        for (row, s) in rows.iter().zip(&slots) {
            for (need, slot) in nav_need(row).iter().zip(s) {
                assert!(need <= slot);
            }
            assert_eq!(visible_len(&render_nav_row(row, s, 109)), 109);
        }
    }

    #[test]
    fn nav_slots_fall_back_to_equal_when_nothing_fits() {
        let rows = browser_rows();
        assert_eq!(nav_slots(&rows, 60)[0], equal_slots(8, 60));
    }

    #[test]
    fn scroll_keeps_selection_visible() {
        let mut scroll = 0;
        adjust_scroll(12, &mut scroll, 10);
        assert_eq!(scroll, 3);
        adjust_scroll(1, &mut scroll, 10);
        assert_eq!(scroll, 1);
    }
}
