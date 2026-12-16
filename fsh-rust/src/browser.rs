//! The interactive file browser behind `ls` and `dir` (port of
//! interactiveLs.ts and interactiveDir.ts, which were near copies of each
//! other; here they are one browser with two modes).
//!
//! Differences from the TypeScript version, all deliberate:
//! - `dir` shows the "Move here" bar; it was missing there, so a move could
//!   not be confirmed with confidence. Moving into a directory without
//!   subdirectories no longer closes the browser and drops the move.
//! - Pasting a cut item, or confirming a move, in the directory the item is
//!   already in does nothing instead of renaming it to "name (1)".
//! - Rename in search results edits the file name, not the relative path.
//! - Move highlighting compares full paths, not bare names.
//! - After delete and paste the cursor stays where it was.
//! - PgUp/PgDn scroll the preview straight away.
//! - Search scans the tree once per search, not once per keystroke.
//! - Long names are cut to the cell, so columns stay aligned.

use crate::archive;
use crate::openwith;
use crate::bookmarks;
use crate::file_ops::{self, ClipItem, Clipboard};
use crate::file_ops_log;
use crate::git_status::{self, FileStatus};
use crate::keys::{read_key, read_key_timeout, Key};
use crate::preview::{self, Entry, Pref, State as PreviewState, OVERLAY_LINES, SPLIT_THRESHOLD};
use crate::sort::{self, LsKey, LsSort, SortDir, DEFAULT_LS_SORT, LS_OPTIONS};
use crate::tui::{self, at, dim, hex, hex_code, nav, sty, NavItem, Screen, ACTIVE, ACTIVE_SEL, SEL};
use crate::util::{self, homify, io_error_text, join_path, locale_cmp};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    /// Files and directories (`ls`).
    Ls,
    /// Directories only (`dir`).
    Dir,
}

pub enum Outcome {
    Quit,
    /// The user picked a file to edit.
    Open { editor: String, file: String },
}

const EDITOR_CANDIDATES: [&str; 10] = [
    "nvim", "vim", "vi", "nano", "emacs", "micro", "hx", "helix", "code", "gedit",
];

/// Directories the recursive search does not descend into.
const SEARCH_SKIP: [&str; 9] = [
    "node_modules", ".git", ".svn", "dist", "build", "out", ".next", "__pycache__", ".cache",
];
const SEARCH_DEPTH: usize = 4;
const SEARCH_SCAN_LIMIT: usize = 50_000;
const SEARCH_RESULTS: usize = 200;

const STATUS_TIME: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Copy,
    Cut,
    Move,
}

impl Action {
    fn color(self) -> &'static str {
        match self {
            Action::Copy => "#56D4D4",
            Action::Cut => "#FFD580",
            Action::Move => "#FFA878",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Action::Copy => "Copy: ",
            Action::Cut => "Cut: ",
            Action::Move => "Move: ",
        }
    }
}

struct MovePending {
    paths: Vec<String>,
    names: Vec<String>,
    label: String,
}

struct Frame {
    idx: usize,
    scroll_top: usize,
    path: String,
}

/// Which entry the cursor lands on after the list is rebuilt.
enum Keep {
    Top,
    Name(String),
    Index,
}

fn fuzzy_match(query: &str, target: &str) -> bool {
    let q = query.to_lowercase();
    let t = target.to_lowercase();
    if t.contains(&q) {
        return true;
    }
    let mut wanted = q.chars().peekable();
    for c in t.chars() {
        if wanted.peek() == Some(&c) {
            wanted.next();
        }
    }
    wanted.peek().is_none()
}

pub fn installed_editors() -> Vec<String> {
    let path = std::env::var("PATH").unwrap_or_default();
    EDITOR_CANDIDATES
        .iter()
        .filter(|name| {
            path.split(':')
                .filter(|dir| !dir.is_empty())
                .any(|dir| crate::exec_cache::is_executable(&std::path::Path::new(dir).join(name)))
        })
        .map(|name| name.to_string())
        .collect()
}

/// Draws an empty bordered box in the middle of the screen and returns its
/// top-left corner and width.
fn draw_box(popup_w: usize, popup_h: usize) -> (usize, usize) {
    let (cols, rows) = (tui::cols(), tui::rows());
    let popup_w = popup_w.min(cols.saturating_sub(2)).max(10);
    let y = (rows.saturating_sub(popup_h) / 2).max(1);
    let x = (cols.saturating_sub(popup_w) / 2).max(1);
    let inner = popup_w - 2;
    let mut out = format!("{}{}", at(y, x), sty("90", &format!("┏{}┓", "━".repeat(inner))));
    for r in 1..popup_h - 1 {
        out.push_str(&format!(
            "{}{}{}{}",
            at(y + r, x),
            sty("90", "┃"),
            " ".repeat(inner),
            sty("90", "┃")
        ));
    }
    out.push_str(&format!(
        "{}{}",
        at(y + popup_h - 1, x),
        sty("90", &format!("┗{}┛", "━".repeat(inner)))
    ));
    out.push_str(&format!("{}{}", at(y + 2, x + 2), dim(&"─".repeat(popup_w.saturating_sub(4)))));
    tui::w(&out);
    (y, x)
}

/// Column at which text `width` wide is centred in a box at `x`, `box_w` wide.
fn centred(x: usize, box_w: usize, width: usize) -> usize {
    x + box_w.saturating_sub(width) / 2
}

struct Browser {
    mode: Mode,
    dir: String,
    show_hidden: bool,
    sel: usize,
    scroll: usize,
    selected: HashSet<String>,
    status: Option<(String, Instant)>,
    all: Vec<Entry>,
    entries: Vec<Entry>,
    query: String,
    /// Everything below `dir`, kept while a search is open.
    scan: Option<Vec<(String, Entry)>>,
    git: HashMap<String, FileStatus>,
    bookmarked: HashSet<String>,
    pref: Pref,
    pv: PreviewState,
    sort: LsSort,
    browse: bool,
    browse_idx: usize,
    browse_stack: Vec<Frame>,
    preview_mode: bool,
    move_pending: Option<MovePending>,
}

impl Browser {
    fn new(mode: Mode, dir: String) -> Browser {
        Browser {
            mode,
            dir,
            show_hidden: false,
            sel: 0,
            scroll: 0,
            selected: HashSet::new(),
            status: None,
            all: Vec::new(),
            entries: Vec::new(),
            query: String::new(),
            scan: None,
            git: HashMap::new(),
            bookmarked: HashSet::new(),
            pref: Pref::Auto,
            pv: PreviewState::new(),
            sort: DEFAULT_LS_SORT,
            browse: false,
            browse_idx: 0,
            browse_stack: Vec::new(),
            preview_mode: false,
            move_pending: None,
        }
    }

    // ----- geometry --------------------------------------------------------

    fn split(&self) -> bool {
        preview::is_split(self.pref)
    }

    fn list_w(&self) -> usize {
        if self.split() {
            preview::list_cols()
        } else {
            tui::cols()
        }
    }

    /// Height of the key bar including its rule.
    fn nr(&self) -> usize {
        if self.browse || self.preview_mode || self.move_pending.is_some() {
            2
        } else {
            3
        }
    }

    fn display_name(e: &Entry) -> String {
        if e.is_dir {
            format!("{}/", e.name)
        } else {
            e.name.clone()
        }
    }

    fn cell_w(&self) -> usize {
        let lw = self.list_w();
        if self.entries.is_empty() {
            return 16.min(lw.max(1));
        }
        let gap = if self.mode == Mode::Ls { 6 } else { 4 };
        let widest = self
            .entries
            .iter()
            .map(|e| tui::text_width(&Browser::display_name(e)))
            .max()
            .unwrap_or(0);
        (widest + gap).min(lw / 2).max(4)
    }

    fn per_row(&self) -> usize {
        (self.list_w() / self.cell_w()).max(1)
    }

    fn total_rows(&self) -> usize {
        self.entries.len().div_ceil(self.per_row())
    }

    /// Rows of the list that fit on screen.
    fn vis(&self) -> usize {
        let base = tui::rows().saturating_sub(self.nr() + 3).max(1);
        if !self.split() && self.pv.content.is_some() {
            base.saturating_sub(OVERLAY_LINES + 2).max(1)
        } else {
            base
        }
    }

    /// Lines of the preview body that fit below its header.
    fn pv_body_h(&self) -> usize {
        let vis_h = if self.split() {
            preview::split_height(self.nr())
        } else {
            OVERLAY_LINES - 1
        };
        vis_h.saturating_sub(self.pv.header_len()).max(1)
    }

    /// Columns of preview text, after the line numbers.
    fn pv_body_w(&self) -> usize {
        let pv_w = if self.split() {
            tui::cols().saturating_sub(self.list_w() + 1)
        } else {
            tui::cols().saturating_sub(2)
        };
        pv_w.saturating_sub(5).max(1)
    }

    fn adjust_scroll(&mut self) {
        let row = self.sel / self.per_row();
        let vis = self.vis();
        tui::adjust_scroll(row, &mut self.scroll, vis);
    }

    // ----- entries ---------------------------------------------------------

    fn full(&self, name: &str) -> String {
        join_path(&self.dir, name)
    }

    fn cursor(&self) -> Option<&Entry> {
        self.entries.get(self.sel)
    }

    fn cursor_is_dir(&self) -> bool {
        self.cursor().map(|e| e.is_dir).unwrap_or(false)
    }

    fn load_all(&mut self) {
        let dirs_only = self.mode == Mode::Dir;
        self.all = match std::fs::read_dir(&self.dir) {
            Ok(read) => read
                .flatten()
                .map(|e| Entry {
                    name: e.file_name().to_string_lossy().into_owned(),
                    is_dir: crate::preview::entry_is_dir(&e),
                })
                .filter(|e| e.is_dir || !dirs_only)
                .collect(),
            Err(_) => Vec::new(),
        };
    }

    fn scan_into(&self, dir: &str, rel: &str, depth: usize, out: &mut Vec<(String, Entry)>) {
        if depth > SEARCH_DEPTH {
            return;
        }
        let Ok(read) = std::fs::read_dir(dir) else {
            return;
        };
        let mut found: Vec<(String, bool, bool)> = read
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    return None;
                }
                let ft = e.file_type().ok()?;
                let is_dir = ft.is_dir()
                    || (ft.is_symlink() && std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false));
                Some((name, is_dir, ft.is_symlink()))
            })
            .collect();
        found.sort_by(|a, b| locale_cmp(&a.0, &b.0));

        for (name, is_dir, is_link) in found {
            if out.len() >= SEARCH_SCAN_LIMIT {
                return;
            }
            if self.mode == Mode::Dir && !is_dir {
                continue;
            }
            let rel_path = if rel.is_empty() { name.clone() } else { format!("{}/{}", rel, name) };
            out.push((name.clone(), Entry { name: rel_path.clone(), is_dir }));
            // Links are listed but not followed, so a loop cannot trap the scan.
            if is_dir && !is_link && !SEARCH_SKIP.contains(&name.as_str()) {
                self.scan_into(&join_path(dir, &name), &rel_path, depth + 1, out);
            }
        }
    }

    fn run_search(&mut self) -> Vec<Entry> {
        if self.scan.is_none() {
            let mut found = Vec::new();
            self.scan_into(&self.dir, "", 0, &mut found);
            self.scan = Some(found);
        }
        self.scan
            .iter()
            .flatten()
            .filter(|(name, _)| fuzzy_match(&self.query, name))
            .take(SEARCH_RESULTS)
            .map(|(_, entry)| entry.clone())
            .collect()
    }

    fn sort_entries(&self, list: &mut Vec<Entry>) {
        let by_name = |a: &Entry, b: &Entry| locale_cmp(&a.name, &b.name);
        let directed = |ord: std::cmp::Ordering| {
            if self.sort.dir == SortDir::Asc {
                ord
            } else {
                ord.reverse()
            }
        };
        match self.sort.key {
            LsKey::Hidden => list.sort_by(|a, b| {
                a.hidden()
                    .cmp(&b.hidden())
                    .then(b.is_dir.cmp(&a.is_dir))
                    .then_with(|| by_name(a, b))
            }),
            LsKey::Type => list.sort_by(|a, b| directed(b.is_dir.cmp(&a.is_dir)).then_with(|| by_name(a, b))),
            LsKey::Name => list.sort_by(|a, b| directed(by_name(a, b))),
            LsKey::Size | LsKey::Date => {
                let by_size = self.sort.key == LsKey::Size;
                let mut keyed: Vec<(u64, Entry)> = list
                    .drain(..)
                    .map(|e| {
                        let value = std::fs::metadata(self.full(&e.name))
                            .map(|m| {
                                if by_size {
                                    m.len()
                                } else {
                                    m.modified()
                                        .ok()
                                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                        .map(|d| d.as_millis() as u64)
                                        .unwrap_or(0)
                                }
                            })
                            .unwrap_or(0);
                        (value, e)
                    })
                    .collect();
                keyed.sort_by(|a, b| directed(a.0.cmp(&b.0)).then_with(|| by_name(&a.1, &b.1)));
                list.extend(keyed.into_iter().map(|(_, e)| e));
            }
        }
    }

    fn visible(&self) -> Vec<Entry> {
        let mut list: Vec<Entry> = self
            .all
            .iter()
            .filter(|e| self.show_hidden || !e.name.starts_with('.'))
            .cloned()
            .collect();
        self.sort_entries(&mut list);
        list
    }

    fn active_entries(&mut self) -> Vec<Entry> {
        if self.query.is_empty() {
            self.visible()
        } else {
            self.run_search()
        }
    }

    /// Re-reads the directory and rebuilds the list.
    fn reload(&mut self, keep: Keep) {
        self.scan = None;
        self.load_all();
        self.git = git_status::file_statuses(&self.dir);
        self.bookmarked = bookmarks::load().into_iter().map(|b| b.full_path).collect();

        self.entries = self.active_entries();
        if self.query.is_empty() && self.entries.is_empty() && !self.all.is_empty() {
            // Only hidden entries here: show them rather than an empty list.
            self.show_hidden = true;
            self.entries = self.visible();
        }
        let names: HashSet<&str> = self.entries.iter().map(|e| e.name.as_str()).collect();
        self.selected.retain(|n| names.contains(n.as_str()));

        match keep {
            Keep::Top => {
                self.sel = 0;
                self.scroll = 0;
            }
            Keep::Name(name) => match self.entries.iter().position(|e| e.name == name) {
                Some(idx) => self.sel = idx,
                None => {
                    self.sel = 0;
                    self.scroll = 0;
                }
            },
            Keep::Index => {}
        }
        self.sel = self.sel.min(self.entries.len().saturating_sub(1));
        self.refresh_preview(true);
        self.adjust_scroll();
    }

    /// Rebuilds the list without re-reading the directory, keeping the cursor
    /// on the same entry when it is still there.
    fn relist(&mut self) {
        let prev = self.cursor().map(|e| e.name.clone());
        self.entries = self.active_entries();
        self.sel = prev
            .and_then(|name| self.entries.iter().position(|e| e.name == name))
            .unwrap_or(0);
        self.scroll = 0;
        self.refresh_preview(true);
        self.adjust_scroll();
    }

    fn refresh_preview(&mut self, force: bool) {
        match self.cursor().map(|e| self.full(&e.name)) {
            Some(path) => self.pv.set(&path, force),
            None => self.pv.clear(),
        }
    }

    // ----- drawing ---------------------------------------------------------

    fn nav(&self) -> Vec<Vec<NavItem>> {
        let hidden_label = if self.show_hidden { "Hide Hidden" } else { "Show Hidden" };
        if self.browse {
            let enter = match self.pv.dir_entries().get(self.browse_idx) {
                None => "Open/Enter",
                Some(e) if e.is_dir => "Enter",
                Some(_) => "Open",
            };
            return vec![vec![
                nav("Nav", "Navigate"),
                nav("Spc", "Select Dir"),
                nav("Ent", enter),
                nav("Tab", "Parent"),
                nav("Esc", "Back"),
            ]];
        }
        if self.preview_mode {
            return vec![vec![nav("Nav", "Navigate"), nav("Esc", "Back")]];
        }
        if self.move_pending.is_some() {
            return vec![vec![
                nav("Nav", "Navigate"),
                nav("Ent", "Enter Dir"),
                nav("Tab", "Parent"),
                nav(".", hidden_label),
            ]];
        }
        let is_dir = self.cursor_is_dir();
        let esc = if file_ops::clipboard().is_some() {
            "Cancel Clip"
        } else if !self.selected.is_empty() {
            "Deselect"
        } else {
            "Quit"
        };
        vec![
            vec![
                nav("Nav", "Navigate"),
                nav("Spc", "Select"),
                nav("A", "All"),
                nav("Ent", if is_dir { "Enter" } else { "Open" }),
                nav("Tab", "Parent"),
                nav("O", if is_dir { "Browse" } else { "Preview" }),
                nav("P", if self.split() { "Overlay" } else { "Split" }),
                nav("Esc", esc),
            ],
            vec![
                nav("C", "Copy"),
                nav("X", "Cut"),
                nav("V", "Paste"),
                nav("R", "Rename"),
                nav("M", "Move"),
                nav("D", "Delete"),
                nav("H", "History"),
                nav(".", hidden_label),
            ],
        ]
    }

    /// The pending action an entry is part of, if any.
    fn item_action(&self, full: &str, clip: &Option<Clipboard>) -> Option<Action> {
        if let Some(mv) = &self.move_pending {
            if mv.paths.iter().any(|p| p == full) {
                return Some(Action::Move);
            }
        }
        let clip = clip.as_ref()?;
        if clip.items.iter().any(|it| it.path == full) {
            return Some(if clip.cut { Action::Cut } else { Action::Copy });
        }
        None
    }

    fn cell_style(&self, e: &Entry, idx: usize, clip: &Option<Clipboard>) -> String {
        let is_cursor = idx == self.sel;
        let is_sel = self.selected.contains(&e.name);
        let hidden = e.hidden();
        if is_cursor && is_sel {
            return ACTIVE_SEL.to_string();
        }
        if is_cursor {
            return ACTIVE.to_string();
        }
        if is_sel {
            return SEL.to_string();
        }
        let full = self.full(&e.name);
        if let Some(action) = self.item_action(&full, clip) {
            let attr = if action == Action::Move { "1" } else { "4" };
            return format!("{};{}", hex_code(action.color()), attr);
        }
        if e.is_dir && self.bookmarked.contains(&full) {
            let code = hex_code("#FFD580");
            return if hidden { code } else { format!("{};1", code) };
        }
        if let Some(status) = self.git.get(&e.name) {
            return hex_code(status.color());
        }
        match (e.is_dir, hidden) {
            (true, true) => "36",
            (true, false) => "34;1",
            (false, true) => "90",
            (false, false) => "37",
        }
        .to_string()
    }

    fn draw_content(&self) {
        let lw = self.list_w();
        let start = self.nr() + 2;
        let vis = self.vis();
        let mut out = String::new();

        if self.entries.is_empty() {
            let msg = if !self.query.is_empty() {
                format!("{}{}{}", dim("  no results for \""), sty("37", &self.query), dim("\""))
            } else if self.mode == Mode::Dir {
                dim("  (no subdirectories)")
            } else {
                dim("  (empty directory)")
            };
            out.push_str(&format!("{}{}", at(start, 1), tui::pad_or_trim(&msg, lw)));
            for row in 1..vis {
                out.push_str(&format!("{}{}", at(start + row, 1), " ".repeat(lw)));
            }
            tui::w(&out);
            return;
        }

        let per_row = self.per_row();
        let cell_w = self.cell_w();
        let clip = file_ops::clipboard();
        for row in 0..vis {
            let mut line = String::from(" ");
            let mut used = 1;
            for col in 0..per_row {
                let idx = (self.scroll + row) * per_row + col;
                let Some(e) = self.entries.get(idx) else {
                    break;
                };
                if used + cell_w > lw {
                    break;
                }
                let name = tui::truncate(&Browser::display_name(e), cell_w.saturating_sub(2));
                let cell = tui::pad_end(&format!("  {}", name), cell_w);
                line.push_str(&sty(&self.cell_style(e, idx, &clip), &cell));
                used += cell_w;
            }
            out.push_str(&format!("{}{}{}", at(start + row, 1), line, " ".repeat(lw.saturating_sub(used))));
        }
        tui::w(&out);
    }

    fn draw_preview(&mut self) {
        if self.entries.is_empty() {
            self.pv.clear();
            return;
        }
        if !self.browse {
            self.refresh_preview(false);
        }
        let browse_idx = if self.browse { Some(self.browse_idx) } else { None };
        if self.split() {
            let (nr, lw) = (self.nr(), self.list_w());
            self.pv.draw_split(nr, lw, browse_idx);
        } else {
            self.pv.draw_overlay(browse_idx);
        }
    }

    fn git_label(&self) -> String {
        let target = match self.cursor() {
            Some(e) if e.is_dir => self.full(&e.name),
            _ => self.dir.clone(),
        };
        let Some(gs) = git_status::dir_status(&target) else {
            return sty("31", "no git");
        };
        let branch_code = match gs.branch.to_lowercase().as_str() {
            "main" | "master" => format!("{};1", hex_code("#FFD580")),
            "dev" | "develop" => "36;1".to_string(),
            _ => "32;1".to_string(),
        };
        format!(
            "{}{}{}{}",
            hex("#AEDD87", &format!("git: {}", gs.repo_name)),
            sty("37;1", " ("),
            sty(&branch_code, &gs.branch),
            sty("37;1", ")")
        )
    }

    fn action_label(&self) -> String {
        let (action, name) = if let Some(mv) = &self.move_pending {
            (Action::Move, mv.label.clone())
        } else if let Some(clip) = file_ops::clipboard() {
            let action = if clip.cut { Action::Cut } else { Action::Copy };
            (action, clip.label.chars().take(25).collect())
        } else {
            return String::new();
        };
        format!("{}{}", hex(action.color(), action.label()), sty("37", &name))
    }

    fn left_text(&self) -> String {
        let mut path = homify(&self.dir);
        if !self.query.is_empty() {
            let tail = self.cursor().map(|e| e.name.clone()).unwrap_or_else(|| self.query.clone());
            path = join_path(&path, &tail);
        }
        let mut s = dim(&path);

        if self.mode == Mode::Ls {
            let dirs = self.entries.iter().filter(|e| e.is_dir).count();
            let files = self.entries.len() - dirs;
            if dirs > 0 {
                s.push_str(&dim(&format!("  {}d", dirs)));
            }
            if files > 0 {
                s.push_str(&dim(&format!("  {}f", files)));
            }
        } else {
            s.push_str(&dim(&format!("  {}d", self.entries.len())));
        }
        let hidden = self.all.iter().filter(|e| e.name.starts_with('.')).count();
        if !self.show_hidden && hidden > 0 {
            s.push_str(&dim(&format!("  {} hidden", hidden)));
        }
        if !self.selected.is_empty() {
            s.push_str(&sty("35", &format!("  {} sel", self.selected.len())));
        }
        let action = self.action_label();
        if !action.is_empty() {
            s.push_str("    ");
            s.push_str(&action);
        }
        s.push_str("    ");
        s.push_str(&self.git_label());
        s
    }

    fn right_text(&self) -> String {
        let mode = if self.browse {
            sty("36", " [browse]")
        } else if self.preview_mode {
            sty("36", " [preview]")
        } else {
            dim(if self.split() { " [split]" } else { " [overlay]" })
        };
        let pg_hint = if self.pv.content.is_some() {
            format!(
                "  {}{}{}{}",
                sty("37;1", "["),
                sty("36;1", "PgUp/PgDn"),
                sty("37;1", "]"),
                dim(" Scroll")
            )
        } else {
            String::new()
        };
        let more = tui::scroll_hint(self.total_rows(), self.scroll, self.vis());
        format!("{}{}{}", dim(&more), pg_hint, mode)
    }

    fn key_hint(key: &str, label: &str) -> String {
        format!("{}{}{}{}", sty("37", "["), sty("36;1", key), sty("37", "]"), dim(label))
    }

    fn draw_bottom(&self) {
        let (cols, rows) = (tui::cols(), tui::rows());
        let hint_row = at(rows.saturating_sub(1), 1);
        let last_row = at(rows, 1);
        const RESET: &str = "\x1b[2K\x1b[0m";

        if let Some((msg, _)) = &self.status {
            tui::w(&format!("{}{}{}", last_row, RESET, msg));
            return;
        }

        if let Some(mv) = &self.move_pending {
            let line = format!(
                "{}{}  {}{}  {}{}",
                sty(&format!("{};1", hex_code("#FFA878")), "  Move "),
                sty("37", &mv.label),
                sty("42;30;1", " Y "),
                sty("37", " Move Here"),
                sty("41;37;1", " Esc "),
                sty("37", " Cancel")
            );
            tui::w(&format!("{}{}{}{}{}", hint_row, RESET, last_row, RESET, tui::pad_or_trim(&line, cols)));
            return;
        }

        let mut out = format!("{}{}", hint_row, RESET);
        if !self.browse && !self.preview_mode {
            let search = if self.query.is_empty() {
                Browser::key_hint("/", " Search")
            } else {
                format!("{} {}", Browser::key_hint("/", ""), sty("36;1", &self.query))
            };
            let mut parts = vec![Browser::key_hint("N", " New Folder")];
            if self.mode == Mode::Ls {
                parts.push(Browser::key_hint("T", " New File"));
            }
            // The archive keys sit with the other keys that make something.
            // Extract is offered only where it applies.
            parts.push(Browser::key_hint("Z", " Zip"));
            parts.push(Browser::key_hint("W", " Open with"));
            if self.cursor().is_some_and(|e| !e.is_dir && archive::is_archive(&e.name)) {
                parts.push(Browser::key_hint("E", " Extract"));
            }
            parts.push(format!(
                "{}{}",
                Browser::key_hint("S", " Sort: "),
                sty("36", sort::label_of(&LS_OPTIONS, self.sort).0)
            ));
            parts.push(Browser::key_hint("B", " Bookmark"));
            parts.push(search);
            out.push_str(&tui::pad_or_trim(&format!("  {}", parts.join("    ")), cols));
        }

        let right = format!("{}  ", self.right_text());
        let left_w = cols.saturating_sub(tui::visible_len(&right));
        let left = tui::pad_or_trim(&format!("  {}", self.left_text()), left_w);
        out.push_str(&format!("{}{}{}{}", last_row, RESET, left, right));
        tui::w(&out);
    }

    fn render(&mut self) {
        tui::draw_navbar(&self.nav());
        self.draw_content();
        self.draw_preview();
        self.draw_bottom();
    }

    fn full_redraw(&mut self) {
        tui::clear_screen();
        self.adjust_scroll();
        self.render();
    }

    /// Redraws what changes when only the preview pane moved.
    fn render_preview_only(&mut self) {
        self.draw_preview();
        tui::draw_navbar(&self.nav());
        self.draw_bottom();
    }

    fn show_status(&mut self, msg: &str, is_err: bool) {
        let styled = sty(if is_err { "31" } else { "32" }, msg);
        self.status = Some((styled, Instant::now() + STATUS_TIME));
        self.draw_bottom();
    }

    // ----- navigation ------------------------------------------------------

    fn navigate(&mut self, key: &Key) -> bool {
        let per_row = self.per_row();
        let total = self.entries.len();
        if total == 0 {
            return false;
        }
        let row = self.sel / per_row;
        let col = self.sel % per_row;
        let next = match key {
            Key::Up if row > 0 => (row - 1) * per_row + col,
            Key::Down if row + 1 < self.total_rows() => (row + 1) * per_row + col,
            Key::Left if self.sel > 0 => self.sel - 1,
            Key::Right if self.sel + 1 < total => self.sel + 1,
            Key::Home => 0,
            Key::End => total - 1,
            _ => return false,
        }
        .min(total - 1);
        if next == self.sel {
            return false;
        }
        self.sel = next;
        self.adjust_scroll();
        self.refresh_preview(true);
        true
    }

    fn targets(&self) -> Vec<Entry> {
        if !self.selected.is_empty() {
            return self.entries.iter().filter(|e| self.selected.contains(&e.name)).cloned().collect();
        }
        self.cursor().cloned().into_iter().collect()
    }

    fn leave_search(&mut self) {
        self.query.clear();
        self.scan = None;
    }

    /// Makes `dir` the listed directory. Returns false when it cannot be read.
    fn enter_dir(&mut self, dir: String, keep: Keep) -> bool {
        if std::fs::read_dir(&dir).is_err() {
            self.show_status("  cannot open directory", true);
            return false;
        }
        self.dir = dir;
        self.selected.clear();
        self.leave_search();
        self.pv.clear();
        self.reload(keep);
        true
    }

    /// In `dir` mode, a directory without subdirectories ends the browser
    /// there (that is how `dir` is used to jump somewhere quickly).
    fn dead_end(&self) -> bool {
        self.mode == Mode::Dir && self.entries.is_empty() && self.move_pending.is_none()
    }

    /// Enters the directory under the cursor. Returns true when the browser
    /// should close.
    fn go_into(&mut self) -> bool {
        let Some(target) = self.cursor().map(|e| self.full(&e.name)) else {
            return false;
        };
        if !self.enter_dir(target, Keep::Top) {
            return false;
        }
        if self.dead_end() {
            return true;
        }
        self.full_redraw();
        false
    }

    fn go_parent(&mut self) -> bool {
        if self.dir == "/" {
            return false;
        }
        let prev = util::base_name(&self.dir);
        if !self.enter_dir(util::parent_of(&self.dir), Keep::Name(prev)) {
            return false;
        }
        if self.dead_end() {
            return true;
        }
        self.full_redraw();
        false
    }

    fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.relist();
        self.full_redraw();
    }

    fn toggle_pref(&mut self) {
        let wide = tui::cols() >= SPLIT_THRESHOLD;
        self.pref = match (self.split(), wide) {
            (true, true) => Pref::Overlay,
            (false, true) => Pref::Split,
            _ => Pref::Auto,
        };
    }

    fn scroll_preview(&mut self, delta: i64) {
        if self.pv.content.is_none() {
            return;
        }
        self.pv.scroll_by(delta);
        self.draw_preview();
        self.draw_bottom();
    }

    // ----- browse mode (walking the previewed directory) --------------------

    fn sync_browse_scroll(&mut self) {
        let body_h = self.pv_body_h();
        tui::adjust_scroll(self.browse_idx, &mut self.pv.scroll_top, body_h);
    }

    fn enter_browse(&mut self) {
        if !self.pv.is_dir() {
            return;
        }
        self.browse = true;
        self.browse_idx = 0;
        self.browse_stack = vec![Frame { idx: 0, scroll_top: self.pv.scroll_top, path: self.pv.path.clone() }];
        self.sync_browse_scroll();
        self.full_redraw();
    }

    fn exit_browse(&mut self) {
        preview::close_image();
        self.browse = false;
        self.browse_idx = 0;
        self.browse_stack.clear();
        self.pv.scroll_top = 0;
        self.full_redraw();
    }

    fn browse_navigate(&mut self, delta: i64) {
        let count = self.pv.dir_entries().len();
        if count == 0 {
            return;
        }
        self.browse_idx = (self.browse_idx as i64 + delta).clamp(0, count as i64 - 1) as usize;
        self.sync_browse_scroll();
        self.render_preview_only();
    }

    fn browse_parent(&mut self) {
        if self.browse_stack.len() <= 1 {
            self.exit_browse();
            return;
        }
        let Some(prev) = self.browse_stack.pop() else {
            return;
        };
        if let Some(parent) = self.browse_stack.last() {
            let path = parent.path.clone();
            self.pv.set(&path, true);
        }
        self.browse_idx = prev.idx;
        self.pv.scroll_top = prev.scroll_top;
        self.sync_browse_scroll();
        self.render_preview_only();
    }

    /// The previewed directory becomes the listed one.
    fn browse_select_dir(&mut self) {
        let target = self.pv.path.clone();
        self.exit_browse();
        if self.enter_dir(target, Keep::Top) {
            self.full_redraw();
        }
    }

    fn browse_enter(&mut self) -> Option<Outcome> {
        let entry = self.pv.dir_entries().get(self.browse_idx)?.clone();
        let full = join_path(&self.pv.path, &entry.name);
        if entry.is_dir {
            self.browse_stack.push(Frame {
                idx: self.browse_idx,
                scroll_top: self.pv.scroll_top,
                path: self.pv.path.clone(),
            });
            self.pv.set(&full, true);
            self.browse_idx = 0;
            self.sync_browse_scroll();
            self.render_preview_only();
            return None;
        }
        let outcome = self.open_file(&full);
        if outcome.is_some() {
            // The editor starts in the file's own directory.
            self.dir = util::parent_of(&full);
        }
        outcome
    }

    // ----- opening files ---------------------------------------------------

    fn open_file(&mut self, full: &str) -> Option<Outcome> {
        let ext = util::ext_of(full);
        if preview::is_image_ext(&ext) {
            self.show_image(full);
            return None;
        }
        // What no editor can show goes to the application the desktop uses
        // for it.
        if preview::is_video_ext(&ext) || preview::is_document_ext(&ext) {
            let kind = if preview::is_video_ext(&ext) { "video" } else { "document" };
            if !self.open_with_default(full) {
                self.unsupported_popup(kind);
            }
            return None;
        }
        self.open_with(full, false)
    }

    /// Opens `path` with the application the desktop uses for it. False
    /// when there is no such thing here.
    fn open_with_default(&mut self, path: &str) -> bool {
        let Some(app) = openwith::desktop_apps().into_iter().find(|a| a.how == openwith::How::Default) else {
            return false;
        };
        match openwith::launch(&app, path) {
            Ok(()) => {
                self.show_status(&format!("  Opened in {}: {}", app.name, util::base_name(path)), false);
                true
            }
            Err(_) => false,
        }
    }

    /// Shows an image with the image viewer of the desktop, like any other
    /// file no editor can show. feh is used only where there is no desktop
    /// to ask.
    fn show_image(&mut self, path: &str) {
        if self.open_with_default(path) {
            return;
        }
        if let Err(reason) = preview::open_image(path) {
            self.show_status(&format!("  cannot show image: {}", reason), true);
        }
    }

    fn unsupported_popup(&mut self, kind: &str) {
        let msg = format!("Opening {} files is not yet supported.", kind);
        let header = " Not Supported ";
        let hint = "  Press any key to dismiss  ";
        loop {
            self.render();
            let popup_w = (msg.len() + 6).max(48).min(tui::cols().saturating_sub(8)).max(10);
            let (y, x) = draw_box(popup_w, 7);
            tui::w(&format!(
                "{}{}{}{}{}{}",
                at(y + 1, centred(x, popup_w, header.len())),
                sty("1;33", header),
                at(y + 3, centred(x, popup_w, msg.len())),
                sty("37", &msg),
                at(y + 5, centred(x, popup_w, hint.len())),
                dim(hint)
            ));
            if read_key() != Key::Resize {
                break;
            }
            tui::clear_screen();
        }
        self.full_redraw();
    }

    /// The "Open with" popup: the editors that run in the terminal on one
    /// row, the desktop applications on the next. A folder is offered only
    /// what can open a folder. The application chosen last time starts
    /// highlighted.
    fn open_with(&mut self, path: &str, folder: bool) -> Option<Outcome> {
        let mut rows: Vec<(&str, Vec<openwith::App>)> = Vec::new();
        if !folder {
            rows.push(("Terminal", openwith::terminal_apps()));
        }
        let mut desktop = openwith::desktop_apps();
        desktop.retain(|app| !folder || app.folders);
        rows.push(("Desktop", desktop));
        rows.retain(|(_, apps)| !apps.is_empty());

        let total: usize = rows.iter().map(|(_, apps)| apps.len()).sum();
        if total == 0 {
            self.show_status(if folder { "  nothing found that opens a folder" } else { "  no editors found" }, true);
            return None;
        }

        let (mut row, mut col) = (0, 0);
        if let Some(last) = openwith::last_choice(folder) {
            for (r, (_, apps)) in rows.iter().enumerate() {
                if let Some(c) = apps.iter().position(|app| app.name == last) {
                    (row, col) = (r, c);
                }
            }
        }

        if total > 1 {
            let header = " OPEN WITH ";
            let label_w = rows.iter().map(|(label, _)| label.len()).max().unwrap_or(0) + 2;
            loop {
                self.render();
                let lines: Vec<String> = rows
                    .iter()
                    .enumerate()
                    .map(|(r, (label, apps))| {
                        let mut line = dim(&tui::pad_end(label, label_w));
                        for (c, app) in apps.iter().enumerate() {
                            let active = r == row && c == col;
                            let name = format!(" {} ", openwith::label(app, folder));
                            line.push_str(&format!("{} ", sty(if active { ACTIVE } else { "36" }, &name)));
                        }
                        line
                    })
                    .collect();
                let widest = lines.iter().map(|l| tui::visible_len(l)).max().unwrap_or(0);
                let popup_w = (widest + 6).max(50).min(tui::cols().saturating_sub(4)).max(10);
                let (y, x) = draw_box(popup_w, rows.len() + 6);
                let kind = if folder { "Folder" } else { "File" };
                let target = tui::truncate(&format!("{}: {}", kind, util::base_name(path)), popup_w.saturating_sub(4));
                let mut out = format!("{}{}", at(y + 1, centred(x, popup_w, header.len())), sty("1;37", header));
                for (r, line) in lines.iter().enumerate() {
                    out.push_str(&format!("{}{}", at(y + 3 + r, centred(x, popup_w, widest)), line));
                }
                out.push_str(&format!(
                    "{}{}",
                    at(y + 4 + rows.len(), centred(x, popup_w, tui::text_width(&target))),
                    dim(&target)
                ));
                tui::w(&out);

                match read_key() {
                    Key::Ctrl('c') | Key::Eof => return Some(Outcome::Quit),
                    Key::Esc => {
                        self.full_redraw();
                        return None;
                    }
                    Key::Enter => break,
                    Key::Right => col = (col + 1).min(rows[row].1.len() - 1),
                    Key::Left => col = col.saturating_sub(1),
                    Key::Down | Key::Up => {
                        row = if row + 1 < rows.len() { row + 1 } else { 0 };
                        col = col.min(rows[row].1.len() - 1);
                    }
                    Key::Resize => tui::clear_screen(),
                    _ => {}
                }
            }
        }

        let app = rows[row].1[col].clone();
        openwith::remember_choice(folder, &app.name);
        if app.how == openwith::How::Terminal {
            return Some(Outcome::Open { editor: app.program, file: path.to_string() });
        }
        self.full_redraw();
        let shown = openwith::label(&app, folder).to_string();
        match openwith::launch(&app, path) {
            Ok(()) => self.show_status(&format!("  Opened in {}: {}", shown, util::base_name(path)), false),
            Err(e) => self.show_status(&format!("  {}: {}", shown, e), true),
        }
        None
    }

    /// `W`: the popup for whatever the cursor is on, a file or a folder.
    fn open_with_cursor(&mut self) -> Option<Outcome> {
        let entry = self.cursor().cloned()?;
        let full = self.full(&entry.name);
        self.open_with(&full, entry.is_dir)
    }

    // ----- file operations -------------------------------------------------

    fn set_clipboard(&mut self, cut: bool) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let unit = if self.mode == Mode::Dir { "dirs" } else { "items" };
        let label = match targets.as_slice() {
            [one] => util::base_name(&one.name),
            many => format!("{} {}", many.len(), unit),
        };
        let items = targets
            .iter()
            .map(|t| ClipItem { path: self.full(&t.name), name: util::base_name(&t.name) })
            .collect();
        file_ops::set_clipboard(Some(Clipboard { cut, label, items }));
        self.selected.clear();
        self.render();
    }

    fn paste(&mut self) {
        let Some(clip) = file_ops::clipboard() else {
            self.show_status("  nothing in clipboard", true);
            return;
        };
        let mut errors = 0;
        let mut last = None;
        for item in &clip.items {
            // Cutting and pasting in the same place leaves the item alone.
            if clip.cut && util::parent_of(&item.path) == self.dir {
                continue;
            }
            let dest = file_ops::unique_dest(&self.dir, &item.name);
            let err = if clip.cut {
                file_ops::exec_move(&item.path, &dest)
            } else {
                file_ops::exec_copy(&item.path, &dest)
            };
            match err {
                Some(_) => errors += 1,
                None => last = Some(util::base_name(&dest)),
            }
        }
        if clip.cut {
            file_ops::set_clipboard(None);
        }
        self.selected.clear();
        match last.filter(|_| self.query.is_empty()) {
            Some(name) => self.reload(Keep::Name(name)),
            None => self.reload(Keep::Index),
        }
        if errors > 0 {
            self.show_status(&format!("  {} error(s) during paste", errors), true);
        } else {
            let n = clip.items.len();
            self.show_status(
                &format!(
                    "  {}: {} item{}",
                    if clip.cut { "Moved" } else { "Copied" },
                    n,
                    if n > 1 { "s" } else { "" }
                ),
                false,
            );
        }
        self.full_redraw();
    }

    fn move_init(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let label = match (targets.as_slice(), self.mode) {
            ([one], Mode::Dir) => format!("{}/", util::base_name(&one.name)),
            ([one], Mode::Ls) => util::base_name(&one.name),
            (many, Mode::Dir) => format!("{} dirs", many.len()),
            (many, Mode::Ls) => format!("{} items", many.len()),
        };
        self.move_pending = Some(MovePending {
            paths: targets.iter().map(|t| self.full(&t.name)).collect(),
            names: targets.iter().map(|t| util::base_name(&t.name)).collect(),
            label,
        });
        self.selected.clear();
        file_ops::set_clipboard(None);
        self.full_redraw();
    }

    fn move_confirm(&mut self) {
        let Some(mv) = self.move_pending.take() else {
            return;
        };
        let mut errors = 0;
        for (path, name) in mv.paths.iter().zip(&mv.names) {
            if util::parent_of(path) == self.dir {
                continue;
            }
            if file_ops::exec_move(path, &file_ops::unique_dest(&self.dir, name)).is_some() {
                errors += 1;
            }
        }
        self.reload(Keep::Index);
        if errors > 0 {
            self.show_status(&format!("  {} error(s) during move", errors), true);
        } else {
            self.show_status(&format!("  Moved: {}  →  {}", mv.label, homify(&self.dir)), false);
        }
        self.full_redraw();
    }

    fn rename(&mut self) {
        let Some(entry) = self.cursor().cloned() else {
            return;
        };
        if self.selected.len() > 1 {
            self.show_status("  rename: select one item at a time", true);
            return;
        }
        let full = self.full(&entry.name);
        let old_name = util::base_name(&entry.name);
        let answer = tui::popup_input("Rename:", Some(&old_name), &[], &mut |_| self.render());
        let slash = if self.mode == Mode::Dir { "/" } else { "" };

        if let Some(new_name) = answer.filter(|n| !n.is_empty() && *n != old_name) {
            let taken = util::path_exists(&join_path(&util::parent_of(&full), &new_name));
            let result = if taken {
                // Refused here, so a name clash never reaches the file history.
                Some(format!("'{}' already exists", new_name))
            } else {
                file_ops::exec_rename(&full, &new_name)
            };
            match result {
                Some(err) => self.show_status(&format!("  {}", err), true),
                None => {
                    self.selected.clear();
                    // In search results the entry keeps its directory part.
                    let listed = match entry.name.rfind('/') {
                        Some(idx) => format!("{}/{}", &entry.name[..idx], new_name),
                        None => new_name.clone(),
                    };
                    self.reload(Keep::Name(listed));
                    self.show_status(
                        &format!("  Renamed: {}{}  →  {}{}", old_name, slash, new_name, slash),
                        false,
                    );
                }
            }
        }
        self.full_redraw();
    }

    /// True when Esc or Ctrl+C was pressed since the last look. Asked while
    /// an archive is being written or unpacked.
    fn cancel_pressed() -> bool {
        matches!(read_key_timeout(0), Some(Key::Esc | Key::Ctrl('c')))
    }

    /// Z: packs the selection, or the entry under the cursor, into an
    /// archive in this folder. The name asked for decides the format.
    fn archive(&mut self) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let stem = match targets.as_slice() {
            [one] => util::base_name(&one.name),
            _ => util::base_name(&self.dir),
        };
        let stem = if stem.is_empty() { "archive".to_string() } else { stem };
        let suggested = util::base_name(&file_ops::unique_dest(&self.dir, &format!("{}.zip", stem)));
        let hint = [dim("  ending sets the format: .zip .tar.gz .7z")];
        let answer = tui::popup_input("Archive as:", Some(&suggested), &hint, &mut |_| self.render());
        let Some(name) = answer.filter(|n| !n.is_empty()) else {
            self.full_redraw();
            return;
        };
        if name.contains('/') {
            self.show_status("  the archive is made in this folder: give a name, not a path", true);
            self.full_redraw();
            return;
        }

        let names: Vec<String> = targets.iter().map(|t| t.name.clone()).collect();
        self.full_redraw();
        self.show_status("  Archiving…  (Esc cancels)", false);
        let dest = self.full(&name);
        match archive::create(&dest, &self.dir, &names, &mut Self::cancel_pressed) {
            Ok(()) => {
                let count = names.len();
                crate::activity::log_event("archive", &name, &format!("{} item{}", count, if count > 1 { "s" } else { "" }));
                self.selected.clear();
                self.leave_search();
                self.reload(Keep::Name(name.clone()));
                self.show_status(
                    &format!("  Archived: {} item{}  →  {}", count, if count > 1 { "s" } else { "" }, name),
                    false,
                );
            }
            Err(e) => self.show_status(&format!("  Archive: {}", e), true),
        }
        self.full_redraw();
    }

    /// E: unpacks the archive under the cursor next to it, into a new name.
    fn extract(&mut self) {
        let Some(entry) = self.cursor().cloned() else {
            return;
        };
        if entry.is_dir || !archive::is_archive(&entry.name) {
            self.show_status("  Extract: not an archive", true);
            return;
        }
        let full = self.full(&entry.name);
        let parent = util::parent_of(&full);
        self.show_status("  Extracting…  (Esc cancels)", false);
        match archive::extract(&full, &parent, &mut Self::cancel_pressed) {
            Ok(made) => {
                let slash = if std::path::Path::new(&join_path(&parent, &made)).is_dir() { "/" } else { "" };
                let from = util::base_name(&entry.name);
                crate::activity::log_event("extract", &from, &format!("→ {}{}", made, slash));
                // In search results the entry keeps its directory part.
                let listed = match entry.name.rfind('/') {
                    Some(idx) => format!("{}/{}", &entry.name[..idx], made),
                    None => made.clone(),
                };
                self.selected.clear();
                self.reload(Keep::Name(listed));
                self.show_status(&format!("  Extracted: {}  →  {}{}", from, made, slash), false);
            }
            Err(e) => self.show_status(&format!("  Extract: {}", e), true),
        }
        self.full_redraw();
    }

    /// Asks for a name and creates a folder or an empty file with it.
    fn create(&mut self, folder: bool) {
        let label = if folder { "New folder:" } else { "New file:" };
        let answer = tui::popup_input(label, Some(""), &[], &mut |_| self.render());
        let name = answer.unwrap_or_default().trim_matches('/').to_string();
        if name.is_empty() {
            self.full_redraw();
            return;
        }
        let full = self.full(&name);
        if util::path_exists(&full) {
            self.show_status(&format!("  '{}' already exists", name), true);
            self.full_redraw();
            return;
        }

        let result = if folder {
            std::fs::create_dir_all(&full)
        } else {
            std::fs::create_dir_all(util::parent_of(&full)).and_then(|()| std::fs::write(&full, ""))
        };
        match result {
            Ok(()) => {
                // A nested name shows up as its first component.
                let top = name.split('/').next().unwrap_or(&name).to_string();
                self.reload(Keep::Name(top));
                let what = if folder { format!("folder: {}/", name) } else { format!("file: {}", name) };
                self.show_status(&format!("  Created {}", what), false);
            }
            Err(e) => self.show_status(&format!("  Error: {}", io_error_text(&e)), true),
        }
        self.full_redraw();
    }

    /// Trashes the selection after a confirmation. Returns true when the
    /// browser should close.
    fn delete(&mut self) -> bool {
        let targets = self.targets();
        if targets.is_empty() {
            return false;
        }
        let title = if targets.len() > 1 {
            format!("TRASH {} ITEMS?", targets.len())
        } else {
            "TRASH ITEM?".to_string()
        };
        if tui::popup_input(&title, None, &[], &mut |_| self.render()).is_some() {
            let errors = targets
                .iter()
                .filter(|t| crate::trash::move_to_trash(&self.full(&t.name)).is_err())
                .count();
            self.selected.clear();
            self.reload(Keep::Index);
            if errors > 0 {
                self.show_status(&format!("  {} error(s)", errors), true);
            }
            if self.dead_end() && self.all.is_empty() {
                return true;
            }
        }
        self.full_redraw();
        false
    }

    fn search(&mut self) {
        let before = self.query.clone();
        let submitted = tui::popup_input("Search:", Some(&before), &[], &mut |text| {
            if text != self.query {
                self.query = text.to_string();
                self.entries = self.active_entries();
                self.sel = 0;
                self.scroll = 0;
                self.refresh_preview(true);
                self.adjust_scroll();
            }
            self.render();
        });
        if submitted.is_none() {
            self.leave_search();
            self.relist();
        }
        self.full_redraw();
    }

    fn pick_sort(&mut self) {
        let anchor = tui::rows().saturating_sub(2);
        if let Some(chosen) = sort::pick(&LS_OPTIONS, self.sort, anchor) {
            self.sort = chosen;
            self.relist();
        }
        self.full_redraw();
    }

    fn open_log(&mut self) {
        file_ops_log::show();
        // An undo may have changed what is on disk.
        let keep = self.cursor().map(|e| Keep::Name(e.name.clone())).unwrap_or(Keep::Top);
        self.reload(keep);
        self.full_redraw();
    }

    fn toggle_bookmark(&mut self) {
        let Some(entry) = self.cursor().cloned() else {
            return;
        };
        if !entry.is_dir {
            self.show_status("  bookmark: only directories can be bookmarked", true);
            return;
        }
        let full = self.full(&entry.name);
        let added = bookmarks::toggle(&full);
        if added {
            self.bookmarked.insert(full);
            self.show_status(&format!("  Bookmarked: {}/", entry.name), false);
        } else {
            self.bookmarked.remove(&full);
            self.show_status(&format!("  Removed bookmark: {}/", entry.name), false);
        }
        self.render();
    }

    fn open_bookmarks(&mut self) {
        let picked = bookmarks::show_picker();
        tui::reenter_alt();
        match picked {
            Some(dir) => {
                if self.enter_dir(dir, Keep::Top) {
                    self.full_redraw();
                } else {
                    self.reload(Keep::Index);
                    self.render();
                }
            }
            None => {
                self.reload(Keep::Index);
                self.full_redraw();
            }
        }
    }

    // ----- keys ------------------------------------------------------------

    fn key_browse(&mut self, key: Key) -> Option<Outcome> {
        match key {
            Key::Ctrl('c') | Key::Eof => return Some(Outcome::Quit),
            Key::Esc | Key::Char('q') => self.exit_browse(),
            Key::Up => self.browse_navigate(-1),
            Key::Down => self.browse_navigate(1),
            Key::PageUp => self.browse_navigate(-5),
            Key::PageDown => self.browse_navigate(5),
            Key::Home => self.browse_navigate(i64::MIN / 2),
            Key::End => self.browse_navigate(i64::MAX / 2),
            Key::Tab => self.browse_parent(),
            Key::Enter => return self.browse_enter(),
            Key::Char(' ') => self.browse_select_dir(),
            Key::Resize => self.full_redraw(),
            _ => {}
        }
        None
    }

    fn key_preview(&mut self, key: Key) -> Option<Outcome> {
        let (body_h, body_w) = (self.pv_body_h(), self.pv_body_w());
        let page = body_h as i64;
        let (d_row, d_col) = match key {
            Key::Ctrl('c') | Key::Eof => return Some(Outcome::Quit),
            Key::Esc | Key::Char('q') => {
                self.preview_mode = false;
                self.pv.stop_cursor();
                self.full_redraw();
                return None;
            }
            Key::Resize => {
                self.full_redraw();
                return None;
            }
            Key::Up => (-1, 0),
            Key::Down => (1, 0),
            Key::Left => (0, -1),
            Key::Right => (0, 1),
            Key::PageUp => (-page, 0),
            Key::PageDown => (page, 0),
            _ => return None,
        };
        self.pv.move_cursor(d_row, d_col, body_h, body_w);
        self.render_preview_only();
        None
    }

    fn key_move(&mut self, key: Key) -> Option<Outcome> {
        match key {
            Key::Ctrl('c') | Key::Eof => return Some(Outcome::Quit),
            Key::Esc => {
                self.move_pending = None;
                self.full_redraw();
            }
            Key::Enter if self.cursor_is_dir() => {
                self.go_into();
            }
            Key::Enter | Key::Char('y') | Key::Char('Y') => self.move_confirm(),
            Key::Tab => {
                self.go_parent();
            }
            Key::Char('.') => self.toggle_hidden(),
            Key::PageUp => self.scroll_preview(-5),
            Key::PageDown => self.scroll_preview(5),
            Key::Resize => self.full_redraw(),
            other => {
                if self.navigate(&other) {
                    self.render();
                }
            }
        }
        None
    }

    fn key_normal(&mut self, key: Key) -> Option<Outcome> {
        match key {
            Key::Ctrl('c') | Key::Eof => return Some(Outcome::Quit),
            Key::Esc => {
                // Each press undoes one thing: search, clipboard, selection.
                if !self.query.is_empty() {
                    self.leave_search();
                    self.reload(Keep::Top);
                    self.full_redraw();
                } else if file_ops::clipboard().is_some() {
                    file_ops::set_clipboard(None);
                    self.render();
                } else if !self.selected.is_empty() {
                    self.selected.clear();
                    self.render();
                } else {
                    return Some(Outcome::Quit);
                }
            }
            Key::Char('h') => self.open_log(),
            Key::Char('/') => self.search(),
            Key::Char('o') => {
                if self.pv.is_dir() {
                    self.enter_browse();
                } else if self.pv.is_image() {
                    let path = self.pv.path.clone();
                    self.show_image(&path);
                } else if self.pv.is_text() {
                    self.preview_mode = true;
                    let body_h = self.pv_body_h();
                    self.pv.start_cursor(body_h);
                    self.full_redraw();
                }
            }
            Key::Char('s') => self.pick_sort(),
            Key::Char('n') => self.create(true),
            Key::Char('t') if self.mode == Mode::Ls => self.create(false),
            Key::Char('b') => self.toggle_bookmark(),
            Key::Ctrl('b') => self.open_bookmarks(),
            Key::Char('p') => {
                self.toggle_pref();
                self.full_redraw();
            }
            Key::Tab => {
                if self.go_parent() {
                    return Some(Outcome::Quit);
                }
            }
            Key::Char(' ') => {
                if let Some(name) = self.cursor().map(|e| e.name.clone()) {
                    if !self.selected.remove(&name) {
                        self.selected.insert(name);
                    }
                    self.render();
                }
            }
            Key::Char('a') => {
                if self.selected.len() == self.entries.len() {
                    self.selected.clear();
                } else {
                    self.selected = self.entries.iter().map(|e| e.name.clone()).collect();
                }
                self.render();
            }
            Key::Char('c') => self.set_clipboard(false),
            Key::Char('x') => self.set_clipboard(true),
            Key::Char('v') => self.paste(),
            Key::Char('r') => self.rename(),
            Key::Char('z') | Key::Char('Z') => self.archive(),
            Key::Char('e') | Key::Char('E') => self.extract(),
            Key::Char('w') | Key::Char('W') => {
                if let Some(outcome) = self.open_with_cursor() {
                    return Some(outcome);
                }
            }
            Key::Char('m') => self.move_init(),
            Key::Char('.') => self.toggle_hidden(),
            Key::Char('d') | Key::Char('D') => {
                if self.delete() {
                    return Some(Outcome::Quit);
                }
            }
            Key::PageUp => self.scroll_preview(-5),
            Key::PageDown => self.scroll_preview(5),
            Key::Enter => {
                let Some(entry) = self.cursor().cloned() else {
                    return None;
                };
                if entry.is_dir {
                    if self.go_into() {
                        return Some(Outcome::Quit);
                    }
                } else {
                    let full = self.full(&entry.name);
                    return self.open_file(&full);
                }
            }
            Key::Resize => self.full_redraw(),
            other => {
                if self.navigate(&other) {
                    self.render();
                }
            }
        }
        None
    }

    /// Waits for the next key. A status message disappears after two seconds
    /// even if nothing is pressed.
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

    fn run(&mut self) -> Outcome {
        self.reload(Keep::Top);
        self.full_redraw();
        loop {
            let key = self.next_key();
            let outcome = if self.browse {
                self.key_browse(key)
            } else if self.preview_mode {
                self.key_preview(key)
            } else if self.move_pending.is_some() {
                self.key_move(key)
            } else {
                self.key_normal(key)
            };
            if let Some(outcome) = outcome {
                return outcome;
            }
        }
    }
}

/// Runs the browser in the current directory. When it closes, the shell's
/// working directory is wherever the user navigated to.
pub fn run(mode: Mode) -> Outcome {
    let start = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".to_string());
    let mut browser = Browser::new(mode, start.clone());

    if mode == Mode::Dir {
        browser.load_all();
        if browser.all.is_empty() {
            println!("{}", crate::term::gray("(no subdirectories)"));
            return Outcome::Quit;
        }
    }

    let outcome = {
        let _screen = Screen::enter();
        browser.run()
    };
    preview::close_image();
    if browser.dir != start {
        crate::builtins::change_dir(&browser.dir);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry { name: name.to_string(), is_dir }
    }

    fn names(list: &[Entry]) -> Vec<&str> {
        list.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn fuzzy_matching() {
        assert!(fuzzy_match("mn", "main.rs"));
        assert!(fuzzy_match("MAIN", "src_main"));
        assert!(!fuzzy_match("xyz", "main.rs"));
        assert!(fuzzy_match("", "anything"));
    }

    #[test]
    fn sort_orders() {
        let mut b = Browser::new(Mode::Ls, "/nonexistent".to_string());
        let list = vec![entry("b.txt", false), entry("Zed", true), entry(".hid", false), entry("alpha", true)];

        let mut by_type = list.clone();
        b.sort_entries(&mut by_type);
        assert_eq!(names(&by_type), vec!["alpha", "Zed", ".hid", "b.txt"]);

        b.sort = LsSort { key: LsKey::Name, dir: SortDir::Desc };
        let mut by_name = list.clone();
        b.sort_entries(&mut by_name);
        assert_eq!(names(&by_name), vec!["Zed", "b.txt", "alpha", ".hid"]);

        b.sort = LsSort { key: LsKey::Hidden, dir: SortDir::Asc };
        let mut hidden_last = list;
        b.sort_entries(&mut hidden_last);
        assert_eq!(names(&hidden_last), vec!["alpha", "Zed", "b.txt", ".hid"]);
    }
}
