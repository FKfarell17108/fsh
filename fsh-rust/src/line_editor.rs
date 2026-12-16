//! Interactive line editor.
//!
//! The TypeScript version gets its editing keys from Node's readline; this is
//! a native replacement with the same keys: arrows, Home/End, Delete,
//! Ctrl+A/E/F, Ctrl+U/K/W, Ctrl+L, Ctrl+P/N, Alt+B/F/D, Ctrl+Left/Right,
//! history with Up/Down, and Tab completion. Input is UTF-8 aware, long lines
//! wrap, and the line is syntax-coloured as it is typed.
//!
//! Two things Node's readline does not have: Up and Down only walk through
//! the commands that start with what is already typed, and the newest such
//! command is shown in grey after the cursor as a suggestion. Right or End
//! takes all of it, Ctrl+Right or Alt+F takes one word.
//!
//! Text removed with Ctrl+U, Ctrl+K, Ctrl+W or Alt+D is kept and Ctrl+Y puts
//! it back. Alt+. inserts the last word of the previous command; pressed
//! again it goes one command further back.
//!
//! Pasted text is put on the line and never run by itself (bracketed paste):
//! Node's readline runs every pasted line as soon as it arrives.
//!
//! Keys that open a full-screen view (Ctrl+B bookmarks, Ctrl+H activity,
//! Tab pickers) end the read with `ReadResult::Hotkey`; the caller shows the
//! view and starts a new read with whatever text should be on the line.

use crate::completion;
use crate::desktop;
use crate::highlight;
use crate::history::HistoryEntry;
use crate::keys::{read_key, read_paste, Key};
use crate::parser::comment_start;
use crate::shell::Shell;
use crate::term::{self, RawMode, WINCH};
use std::io::Write;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use unicode_width::UnicodeWidthChar;

pub enum Hotkey {
    Bookmarks,
    Activity,
    Search,
    /// Tab on an empty line.
    HistoryManager,
    /// Alt+Left and Alt+Right on an empty line: the folder before, and
    /// forward again.
    FolderBack,
    FolderForward,
    /// Tab with more than one completion.
    Complete { candidates: Vec<String>, partial: String },
}

pub enum ReadResult {
    Line(String),
    Eof,
    Interrupted,
    /// A view was requested; the string is the text currently on the line.
    Hotkey(Hotkey, String),
}

fn char_width(c: char) -> usize {
    UnicodeWidthChar::width(c).unwrap_or(0)
}

/// Screen position tracker that wraps the way a terminal does.
struct Layout {
    cols: usize,
    row: usize,
    col: usize,
}

impl Layout {
    fn advance(&mut self, width: usize) {
        if width == 0 {
            return;
        }
        if self.col + width > self.cols {
            self.row += 1;
            self.col = 0;
        }
        self.col += width;
    }

    /// Position with a full row rolled over to the start of the next one.
    fn position(&self) -> (usize, usize) {
        if self.col >= self.cols {
            (self.row + 1, 0)
        } else {
            (self.row, self.col)
        }
    }
}

struct Editor<'a> {
    prompt: &'a str,
    sh: &'a Shell,
    buf: Vec<char>,
    pos: usize,
    /// Row of the cursor, relative to the first prompt row, after the last draw.
    cursor_row: usize,
    hist_index: Option<usize>,
    saved: Vec<char>,
    /// False once the line is final, so no suggestion is left on the screen.
    suggesting: bool,
    /// While Alt+. is being pressed: the history entry the inserted word
    /// came from and how many characters it is.
    last_arg: Option<(usize, usize)>,
}

/// The text last removed with a kill key, for Ctrl+Y. It outlives the line
/// it was cut from, so it can be put back on a later one.
static KILLED: Mutex<Vec<char>> = Mutex::new(Vec::new());

fn remember_killed(text: Vec<char>) {
    if text.is_empty() {
        return;
    }
    if let Ok(mut slot) = KILLED.lock() {
        *slot = text;
    }
}

/// The last word of a command line, quotes and backslashes kept so that it
/// can be put on another line as it is.
fn last_word(cmd: &str) -> Option<&str> {
    let cmd = cmd.trim_end();
    let mut start = 0;
    let mut quote: Option<char> = None;
    let mut chars = cmd.char_indices();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('"') if c == '\\' => {
                chars.next();
            }
            Some(_) => {}
            None if c == '\\' => {
                chars.next();
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c.is_whitespace() => start = i + c.len_utf8(),
            None => {}
        }
    }
    let word = &cmd[start..];
    (!word.is_empty()).then_some(word)
}

/// The rest of the newest history command that starts with `line` and whose
/// command name `runs`. The history also holds mistyped commands (so that Up
/// can bring one back to be corrected); those are not worth suggesting.
fn suggest<'h>(history: &'h [HistoryEntry], line: &str, runs: impl Fn(&str) -> bool) -> Option<&'h str> {
    if line.trim().is_empty() {
        return None;
    }
    history
        .iter()
        .filter(|e| e.cmd.len() > line.len() && e.cmd.starts_with(line))
        .find(|e| {
            let name = e.cmd.split_whitespace().next().unwrap_or("");
            // `NAME=value command` cannot be judged by its first word.
            name.contains('=') || runs(name)
        })
        .map(|e| &e.cmd[line.len()..])
}

/// Index of the next older (`older`) or newer command after `from` that
/// starts with `prefix` and is not `current`, the text already on the line.
fn history_step(
    history: &[HistoryEntry],
    from: Option<usize>,
    older: bool,
    prefix: &str,
    current: &str,
) -> Option<usize> {
    let fits = |i: &usize| history[*i].cmd.starts_with(prefix) && history[*i].cmd != current;
    if older {
        let start = from.map_or(0, |i| i + 1);
        (start..history.len()).find(fits)
    } else {
        (0..from?).rev().find(fits)
    }
}

impl<'a> Editor<'a> {
    fn refresh(&mut self) {
        let (cols, _) = term::size();
        let cols = cols.max(1);
        let mut out = String::new();

        if self.cursor_row > 0 {
            out.push_str(&format!("\x1b[{}A", self.cursor_row));
        }
        out.push_str("\r\x1b[J");
        out.push_str(self.prompt);

        let mut layout = Layout { cols, row: 0, col: 0 };
        for c in term::strip_ansi(self.prompt).chars() {
            layout.advance(char_width(c));
        }

        let mut cursor = layout.position();
        for (i, &c) in self.buf.iter().enumerate() {
            if i == self.pos {
                cursor = layout.position();
            }
            layout.advance(char_width(c));
        }
        out.push_str(&highlight::highlight(&self.line(), self.sh));
        let typed_end = layout.position();
        if let Some(rest) = self.suggestion() {
            for c in rest.chars() {
                layout.advance(char_width(c));
            }
            out.push_str(&term::gray(&rest));
        }
        if layout.col >= cols {
            // The row is exactly full: move to the next one explicitly so the
            // terminal and our bookkeeping agree on where the cursor is.
            out.push_str("\r\n");
        }
        let end = layout.position();
        if self.pos >= self.buf.len() {
            cursor = typed_end;
        }

        if end.0 > cursor.0 {
            out.push_str(&format!("\x1b[{}A", end.0 - cursor.0));
        }
        out.push('\r');
        if cursor.1 > 0 {
            out.push_str(&format!("\x1b[{}C", cursor.1));
        }

        self.cursor_row = cursor.0;
        write_out(&out);
    }

    /// Moves below the edited line, ready for command output. `runs` is
    /// true when the line is about to be run, which the terminal is told.
    fn finish(&mut self, runs: bool) {
        self.suggesting = false;
        self.pos = self.buf.len();
        self.refresh();
        let mark = if runs && desktop::marks_enabled() && !self.line().trim().is_empty() {
            desktop::OUTPUT_START
        } else {
            ""
        };
        write_out(&format!("{}{}\r\n", PASTE_OFF, mark));
    }

    /// Removes the prompt and the line from the screen.
    fn erase(&mut self) {
        let mut out = String::new();
        if self.cursor_row > 0 {
            out.push_str(&format!("\x1b[{}A", self.cursor_row));
        }
        out.push_str("\r\x1b[J");
        out.push_str(PASTE_OFF);
        self.cursor_row = 0;
        write_out(&out);
    }

    fn line(&self) -> String {
        self.buf.iter().collect()
    }

    fn set_line(&mut self, s: &str) {
        self.buf = s.chars().collect();
        self.pos = self.buf.len();
    }

    fn word_left(&self) -> usize {
        let mut p = self.pos;
        while p > 0 && self.buf[p - 1].is_whitespace() {
            p -= 1;
        }
        while p > 0 && !self.buf[p - 1].is_whitespace() {
            p -= 1;
        }
        p
    }

    fn word_right(&self) -> usize {
        let n = self.buf.len();
        let mut p = self.pos;
        while p < n && self.buf[p].is_whitespace() {
            p += 1;
        }
        while p < n && !self.buf[p].is_whitespace() {
            p += 1;
        }
        p
    }

    /// The grey text after the cursor, when there is one to show: only at
    /// the end of a line that is being typed, not while walking the history.
    fn suggestion(&self) -> Option<String> {
        if !self.suggesting || self.hist_index.is_some() || self.pos < self.buf.len() {
            return None;
        }
        suggest(&self.sh.history, &self.line(), |name| highlight::command_exists(name, self.sh)).map(str::to_string)
    }

    /// Takes the suggestion onto the line: all of it, or its first word.
    /// Returns false when there was nothing to take.
    fn accept_suggestion(&mut self, word_only: bool) -> bool {
        let Some(rest) = self.suggestion() else {
            return false;
        };
        let mut take = rest.len();
        if word_only {
            let lead = rest.len() - rest.trim_start().len();
            take = rest[lead..].find(char::is_whitespace).map_or(rest.len(), |i| lead + i);
        }
        self.buf.extend(rest[..take].chars());
        self.pos = self.buf.len();
        true
    }

    /// Alt+.: puts the last word of the previous command at the cursor, and
    /// on the next press replaces it with the one from the command before.
    fn insert_last_arg(&mut self) {
        let from = self.last_arg.map_or(0, |(index, _)| index + 1);
        let found = (from..self.sh.history.len())
            .find_map(|i| last_word(&self.sh.history[i].cmd).map(|word| (i, word.to_string())));
        let Some((index, word)) = found else {
            return;
        };
        if let Some((_, len)) = self.last_arg {
            self.buf.drain(self.pos - len..self.pos);
            self.pos -= len;
        }
        let word: Vec<char> = word.chars().collect();
        let len = word.len();
        self.buf.splice(self.pos..self.pos, word);
        self.pos += len;
        self.last_arg = Some((index, len));
    }

    /// Up: the next older command that starts with what was typed.
    fn history_prev(&mut self) {
        let prefix: String = match self.hist_index {
            None => self.line(),
            Some(_) => self.saved.iter().collect(),
        };
        let Some(next) = history_step(&self.sh.history, self.hist_index, true, &prefix, &self.line()) else {
            return;
        };
        if self.hist_index.is_none() {
            self.saved = self.buf.clone();
        }
        self.hist_index = Some(next);
        let cmd = self.sh.history[next].cmd.clone();
        self.set_line(&cmd);
    }

    /// Down: the next newer one, and at the end back to what was typed.
    fn history_next(&mut self) {
        if self.hist_index.is_none() {
            return;
        }
        let prefix: String = self.saved.iter().collect();
        match history_step(&self.sh.history, self.hist_index, false, &prefix, &self.line()) {
            Some(i) => {
                self.hist_index = Some(i);
                let cmd = self.sh.history[i].cmd.clone();
                self.set_line(&cmd);
            }
            None => {
                self.hist_index = None;
                self.buf = std::mem::take(&mut self.saved);
                self.pos = self.buf.len();
            }
        }
    }

    /// Handles Tab. Returns a hotkey when a full-screen view is needed.
    fn complete(&mut self) -> Option<Hotkey> {
        let line = self.line();
        if line.trim().is_empty() {
            return Some(Hotkey::HistoryManager);
        }

        let completion::Completion { candidates, partial, extends } = completion::complete(&line, self.sh);
        if candidates.is_empty() {
            return None;
        }
        let head = &line[..line.len() - partial.len()];

        if candidates.len() == 1 {
            self.set_line(&format!("{}{}", head, candidates[0]));
            return None;
        }

        let prefix = completion::common_prefix(&candidates);
        if extends && prefix.len() > partial.len() {
            self.set_line(&format!("{}{}", head, prefix));
            return None;
        }

        Some(Hotkey::Complete { candidates, partial })
    }
}

/// Asks the terminal to mark pasted text, and to stop doing so. It is only on
/// while the prompt is reading: programs set it up for themselves.
const PASTE_ON: &str = "\x1b[?2004h";
const PASTE_OFF: &str = "\x1b[?2004l";

/// Turns pasted text into something that fits on one command line. Nothing
/// is run: the result is only put on the line.
///
/// Lines become commands separated by `;`. A line that ends with `\\`, `|`,
/// `&&` or `||` continues on the next one, comments are dropped (a `#` would
/// swallow everything after it once the lines are joined), and control
/// characters are removed.
fn clean_paste(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    // True when the previous line asked to be continued.
    let mut joined = true;

    for raw in text.split('\n') {
        let line: String = raw
            .chars()
            .map(|c| if c == '\t' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        let line = match comment_start(&line) {
            Some(at) => &line[..at],
            None => &line[..],
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !joined {
            out.push_str("; ");
        }
        match line.strip_suffix('\\') {
            // A backslash at the end joins the next line straight on.
            Some(rest) if !rest.ends_with('\\') => {
                out.push_str(rest);
                joined = true;
            }
            _ => {
                out.push_str(line);
                joined = line.ends_with('|') || line.ends_with("&&");
                if joined {
                    out.push(' ');
                }
            }
        }
    }
    out
}

fn write_out(s: &str) {
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(s.as_bytes());
    let _ = stdout.flush();
}

/// Reads one line from the terminal with editing, history and completion.
/// `initial` is text to start the line with.
pub fn read_line(prompt: &str, sh: &Shell, initial: &str) -> ReadResult {
    let _raw = match RawMode::enable() {
        Some(raw) => raw,
        None => return ReadResult::Eof,
    };

    let mut ed = Editor {
        prompt,
        sh,
        buf: initial.chars().collect(),
        pos: initial.chars().count(),
        cursor_row: 0,
        hist_index: None,
        saved: Vec::new(),
        suggesting: true,
        last_arg: None,
    };
    WINCH.store(false, Ordering::Relaxed);
    write_out(PASTE_ON);
    ed.refresh();

    loop {
        let key = read_key();
        // A line that was changed by hand is a new line: Up and Down then
        // search for what it says now.
        if matches!(
            key,
            Key::Char(_)
                | Key::Paste
                | Key::Backspace
                | Key::Delete
                | Key::Ctrl('w' | 'u' | 'k' | 'd' | 'y')
                | Key::AltBackspace
                | Key::WordDelete
                | Key::Alt('d' | '.')
        ) {
            ed.hist_index = None;
        }
        // Alt+. only goes further back while nothing else is pressed.
        if key != Key::Alt('.') {
            ed.last_arg = None;
        }
        let hotkey = match key {
            Key::Resize => None,
            Key::Eof => {
                ed.finish(false);
                return ReadResult::Eof;
            }
            Key::Enter => {
                ed.finish(true);
                return ReadResult::Line(ed.line());
            }
            Key::Ctrl('c') => {
                ed.finish(false);
                return ReadResult::Interrupted;
            }
            Key::Ctrl('d') => {
                if ed.buf.is_empty() {
                    ed.finish(false);
                    return ReadResult::Eof;
                }
                if ed.pos < ed.buf.len() {
                    ed.buf.remove(ed.pos);
                }
                None
            }
            Key::Char(c) => {
                ed.buf.insert(ed.pos, c);
                ed.pos += 1;
                None
            }
            Key::Paste => {
                let text: Vec<char> = clean_paste(&read_paste()).chars().collect();
                let at = ed.pos;
                ed.pos += text.len();
                ed.buf.splice(at..at, text);
                None
            }
            Key::Backspace => {
                if ed.pos > 0 {
                    ed.pos -= 1;
                    ed.buf.remove(ed.pos);
                }
                None
            }
            Key::Delete => {
                if ed.pos < ed.buf.len() {
                    ed.buf.remove(ed.pos);
                }
                None
            }
            Key::Left => {
                ed.pos = ed.pos.saturating_sub(1);
                None
            }
            Key::Right | Key::Ctrl('f') => {
                if !ed.accept_suggestion(false) {
                    ed.pos = (ed.pos + 1).min(ed.buf.len());
                }
                None
            }
            Key::Home | Key::Ctrl('a') => {
                ed.pos = 0;
                None
            }
            Key::End | Key::Ctrl('e') => {
                if !ed.accept_suggestion(false) {
                    ed.pos = ed.buf.len();
                }
                None
            }
            Key::AltLeft if ed.buf.is_empty() => Some(Hotkey::FolderBack),
            Key::AltRight if ed.buf.is_empty() => Some(Hotkey::FolderForward),
            Key::WordLeft | Key::AltLeft | Key::Alt('b') => {
                ed.pos = ed.word_left();
                None
            }
            Key::WordRight | Key::AltRight | Key::Alt('f') => {
                if !ed.accept_suggestion(true) {
                    ed.pos = ed.word_right();
                }
                None
            }
            Key::Ctrl('w') | Key::AltBackspace => {
                let start = ed.word_left();
                remember_killed(ed.buf.drain(start..ed.pos).collect());
                ed.pos = start;
                None
            }
            Key::WordDelete | Key::Alt('d') => {
                let end = ed.word_right();
                remember_killed(ed.buf.drain(ed.pos..end).collect());
                None
            }
            Key::Ctrl('u') => {
                remember_killed(ed.buf.drain(..ed.pos).collect());
                ed.pos = 0;
                None
            }
            Key::Ctrl('k') => {
                remember_killed(ed.buf.drain(ed.pos..).collect());
                None
            }
            Key::Ctrl('y') => {
                let text = KILLED.lock().map(|slot| slot.clone()).unwrap_or_default();
                let at = ed.pos;
                ed.pos += text.len();
                ed.buf.splice(at..at, text);
                None
            }
            Key::Alt('.') => {
                ed.insert_last_arg();
                None
            }
            Key::Up | Key::Ctrl('p') => {
                ed.history_prev();
                None
            }
            Key::Down | Key::Ctrl('n') => {
                ed.history_next();
                None
            }
            Key::Ctrl('l') => {
                write_out("\x1b[H\x1b[2J");
                ed.cursor_row = 0;
                None
            }
            Key::Tab => ed.complete(),
            Key::Ctrl('b') => Some(Hotkey::Bookmarks),
            Key::Ctrl('h') => Some(Hotkey::Activity),
            Key::Ctrl('r') => Some(Hotkey::Search),
            _ => continue,
        };

        if let Some(hotkey) = hotkey {
            ed.erase();
            return ReadResult::Hotkey(hotkey, ed.line());
        }
        ed.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_wraps_at_terminal_width() {
        let mut l = Layout { cols: 5, row: 0, col: 0 };
        for _ in 0..5 {
            l.advance(1);
        }
        assert_eq!((l.row, l.col), (0, 5));
        assert_eq!(l.position(), (1, 0));
        l.advance(1);
        assert_eq!(l.position(), (1, 1));
    }

    fn entries(cmds: &[&str]) -> Vec<HistoryEntry> {
        cmds.iter().map(|c| HistoryEntry { cmd: c.to_string(), ts: 0 }).collect()
    }

    #[test]
    fn suggests_the_newest_command_with_the_same_start() {
        let h = entries(&["git status", "ls", "git stash pop", "git"]);
        let any = |_: &str| true;
        assert_eq!(suggest(&h, "git st", any), Some("atus"));
        assert_eq!(suggest(&h, "git sta", any), Some("tus"));
        assert_eq!(suggest(&h, "git stas", any), Some("h pop"));
        assert_eq!(suggest(&h, "git status", any), None);
        assert_eq!(suggest(&h, "x", any), None);
        assert_eq!(suggest(&h, "", any), None);
        assert_eq!(suggest(&h, "  ", any), None);
    }

    #[test]
    fn does_not_suggest_a_command_that_cannot_run() {
        let h = entries(&["gti status", "gto x", "git log", "GTI=1 make"]);
        let runs = |name: &str| name == "git";
        // The mistyped ones are passed over for an older one that runs.
        assert_eq!(suggest(&h, "g", runs), Some("it log"));
        assert_eq!(suggest(&h, "gt", runs), None);
        // A line that starts with an assignment is taken as it is.
        assert_eq!(suggest(&h, "GTI", runs), Some("=1 make"));
    }

    #[test]
    fn up_and_down_keep_to_what_was_typed() {
        let h = entries(&["git status", "ls", "git stash pop", "pwd", "git status"]);
        // Empty line: every command, newest first.
        assert_eq!(history_step(&h, None, true, "", ""), Some(0));
        assert_eq!(history_step(&h, Some(0), true, "", "git status"), Some(1));
        // With a start typed: only commands that begin with it, and never
        // the same text twice in a row.
        assert_eq!(history_step(&h, None, true, "git", "git"), Some(0));
        assert_eq!(history_step(&h, Some(0), true, "git", "git status"), Some(2));
        assert_eq!(history_step(&h, Some(2), true, "git", "git stash pop"), Some(4));
        assert_eq!(history_step(&h, Some(4), true, "git", "git status"), None);
        // Down walks back, and past the newest there is nothing.
        assert_eq!(history_step(&h, Some(2), false, "git", "git stash pop"), Some(0));
        assert_eq!(history_step(&h, Some(0), false, "git", "git status"), None);
        assert_eq!(history_step(&h, None, true, "zz", "zz"), None);
    }

    #[test]
    fn last_word_of_a_command() {
        assert_eq!(last_word("mkdir new-dir"), Some("new-dir"));
        assert_eq!(last_word("cp a.txt  b.txt  "), Some("b.txt"));
        assert_eq!(last_word("ls"), Some("ls"));
        assert_eq!(last_word("cat \"my file.txt\""), Some("\"my file.txt\""));
        assert_eq!(last_word("cat my\\ file.txt"), Some("my\\ file.txt"));
        assert_eq!(last_word("echo 'a b' c"), Some("c"));
        assert_eq!(last_word("   "), None);
    }

    #[test]
    fn pasted_lines_become_one_command_line() {
        assert_eq!(clean_paste("echo a\n"), "echo a");
        assert_eq!(clean_paste("echo a\r\necho b\n\n"), "echo a; echo b");
        assert_eq!(clean_paste("ls |\n  wc -l"), "ls | wc -l");
        assert_eq!(clean_paste("true &&\necho ok"), "true && echo ok");
        assert_eq!(clean_paste("echo a \\\n  b"), "echo a b");
        assert_eq!(clean_paste("# note\necho a # why\necho '#b'"), "echo a; echo '#b'");
        assert_eq!(clean_paste("a\tb\x1b[31m\x07"), "a b[31m");
    }

    #[test]
    fn wide_char_does_not_split_across_rows() {
        let mut l = Layout { cols: 5, row: 0, col: 4 };
        l.advance(2);
        assert_eq!(l.position(), (1, 2));
    }
}
