//! Fuzzy search across history, files, directories, builtins, aliases and
//! executables (port of search.ts). Opened with Ctrl+R or `search`.
//!
//! Differences from the TypeScript version:
//! - The file tree is read once per search session and every match is scored,
//!   instead of re-walking the disk on each keystroke and keeping whichever
//!   80 matches came first.
//! - Heavy tool directories (.cargo, .rustup, .nvm, target, ...) are skipped.
//! - A file that vanished, a binary file or a machine without an editor gives
//!   a message instead of a crash.
//! - The command built for opening a file is quoted so that any file name
//!   survives the shell.

use crate::browser::installed_editors;
use crate::history::HistoryEntry;
use crate::keys::{read_key, read_key_timeout, Key};
use crate::preview;
use crate::tui::{self, at, dim, hex_code, nav, nav_colored, sty, NavColor, Screen, ACTIVE, CLR};
use crate::util::{self, homify, join_path, local_date_hm};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    History,
    /// A folder `z` knows: one that is visited or bookmarked.
    Visited,
    Dir,
    File,
    Builtin,
    Alias,
    Executable,
}

/// Order of the groups on screen.
const KINDS: [Kind; 7] = [Kind::History, Kind::Visited, Kind::Dir, Kind::File, Kind::Builtin, Kind::Alias, Kind::Executable];

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::History => "Command history",
            Kind::Visited => "Folders you visit",
            Kind::Dir => "Directories",
            Kind::File => "Files",
            Kind::Builtin => "Builtins",
            Kind::Alias => "Aliases",
            Kind::Executable => "Executables",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Kind::Dir | Kind::Visited => "▸ ",
            Kind::Alias => "⚡ ",
            _ => "  ",
        }
    }

    fn color(self, hidden: bool) -> String {
        match (self, hidden) {
            (Kind::Dir | Kind::Visited, true) => "36".to_string(),
            (Kind::Dir | Kind::Visited, false) => "34;1".to_string(),
            (Kind::File, true) => "90".to_string(),
            (Kind::Builtin, _) => "32;1".to_string(),
            (Kind::Alias, _) => "32".to_string(),
            (Kind::Executable, _) => hex_code("#C3E88D"),
            _ => "37".to_string(),
        }
    }
}

#[derive(Clone)]
struct Hit {
    kind: Kind,
    /// What goes on the prompt when the result is chosen.
    value: String,
    display: String,
    sub: String,
    full_path: String,
}

enum Row {
    Header(Kind, usize),
    Result(Hit),
}

/// What the search ended with.
pub enum Outcome {
    Cancelled,
    /// Text to put on the prompt (empty after a `cd`).
    Line(String),
}

const SKIP_DIRS: [&str; 26] = [
    "node_modules", ".git", ".svn", ".hg", "dist", "build", "out", ".next", ".nuxt", "__pycache__",
    ".pytest_cache", ".mypy_cache", ".cache", ".npm", ".yarn", "proc", "sys", "dev", ".cargo",
    ".rustup", ".nvm", ".local", ".vscode-server", ".gradle", ".m2", "target",
];
const WALK_DEPTH: usize = 4;
const WALK_LIMIT: usize = 200_000;
const MAX_FS_RESULTS: usize = 40;
const MAX_HISTORY_RESULTS: usize = 20;
const MAX_EXEC_RESULTS: usize = 15;
const RECENT_HISTORY: usize = 30;
/// Visited folders shown before anything is typed, and for a query.
const RECENT_FOLDERS: usize = 8;
const MAX_VISITED_RESULTS: usize = 10;
/// Pause after the last keystroke before a longer query is searched.
const DEBOUNCE_MS: i32 = 120;

/// Scores how well `target` matches `query`; 0 means no match. Every word of
/// the query must appear in the target.
fn fuzzy_score(query: &str, target: &str) -> u32 {
    let q = query.to_lowercase();
    let t = target.to_lowercase();
    let t_plain: String = t.chars().filter(|c| !matches!(c, '-' | '_' | '.') && !c.is_whitespace()).collect();
    let q_plain: String = q.chars().filter(|c| *c != '.' && !c.is_whitespace()).collect();

    let mut score = 0;
    let mut tokens = 0;
    for token in q.split_whitespace() {
        tokens += 1;
        if !t.contains(token) && !t_plain.contains(token) {
            return 0;
        }
        score += 20;
        let at_word_start = t.starts_with(token)
            || ["-", "_", "."].iter().any(|sep| t.contains(&format!("{}{}", sep, token)));
        if at_word_start {
            score += 30;
        }
    }
    if tokens == 0 {
        return 1;
    }
    if t_plain.contains(&q_plain) {
        score += 30;
    }
    score
}

/// The best `limit` items by score, best first; ties keep their input order.
fn top<T>(mut scored: Vec<(u32, T)>, limit: usize) -> Vec<T> {
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, item)| item).collect()
}

fn shell_quote(path: &str) -> String {
    if !path.contains('\'') {
        format!("'{}'", path)
    } else {
        let mut out = String::from("\"");
        for c in path.chars() {
            if matches!(c, '"' | '\\' | '$' | '`') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        out
    }
}

struct FsEntry {
    name: String,
    dir: String,
    is_dir: bool,
}

fn walk(dir: &str, depth: usize, visited: &mut HashSet<String>, out: &mut Vec<FsEntry>) {
    if depth > WALK_DEPTH || out.len() >= WALK_LIMIT || !visited.insert(dir.to_string()) {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && depth > 1 {
            continue;
        }
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir && !SKIP_DIRS.contains(&name.as_str()) {
            subdirs.push(join_path(dir, &name));
        }
        out.push(FsEntry { name, dir: dir.to_string(), is_dir });
    }
    for sub in subdirs {
        walk(&sub, depth + 1, visited, out);
    }
}

fn history_hit(e: &HistoryEntry) -> Hit {
    Hit {
        kind: Kind::History,
        value: e.cmd.clone(),
        display: e.cmd.clone(),
        sub: if e.ts > 0 { local_date_hm(e.ts) } else { String::new() },
        full_path: String::new(),
    }
}

/// The folders `z` would find for the words of the query, most likely first.
fn visited_hits(query: &str, limit: usize) -> Vec<Hit> {
    let words: Vec<String> = query.split_whitespace().map(str::to_string).collect();
    crate::dirs::find(&words)
        .into_iter()
        .take(limit)
        .map(|path| {
            let name = util::base_name(&path);
            Hit {
                kind: Kind::Visited,
                value: name.clone(),
                display: format!("{}/", name),
                sub: homify(path.strip_suffix(&format!("/{}", name)).filter(|p| !p.is_empty()).unwrap_or("/")),
                full_path: path,
            }
        })
        .collect()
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

/// Rows taken by the key bar and its rule; the search bar sits right below.
const NR: usize = 2;

struct Search<'a> {
    history: &'a [HistoryEntry],
    aliases: &'a [(String, String)],
    query: Vec<char>,
    cursor: usize,
    sel: usize,
    scroll: usize,
    rows: Vec<Row>,
    /// The file tree, read on the first query and after a delete.
    tree: Option<Vec<FsEntry>>,
    /// Every program on PATH with the directory it is in.
    programs: Option<Vec<(String, String)>>,
}

impl Search<'_> {
    fn vis(&self) -> usize {
        tui::rows().saturating_sub(NR + 3).max(1)
    }

    fn query_text(&self) -> String {
        self.query.iter().collect()
    }

    fn search_files(&mut self, query: &str) -> Vec<Hit> {
        let tree = self.tree.get_or_insert_with(|| {
            let mut found = Vec::new();
            let mut visited = HashSet::new();
            let cwd = std::env::current_dir()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            for root in [cwd, crate::shell::home_dir()] {
                if !root.is_empty() {
                    walk(&root, 0, &mut visited, &mut found);
                }
            }
            found
        });
        let scored = tree
            .iter()
            .filter_map(|e| {
                let score = fuzzy_score(query, &e.name);
                (score > 0).then_some((score, e))
            })
            .collect();
        top(scored, MAX_FS_RESULTS)
            .into_iter()
            .map(|e| Hit {
                kind: if e.is_dir { Kind::Dir } else { Kind::File },
                value: e.name.clone(),
                display: if e.is_dir { format!("{}/", e.name) } else { e.name.clone() },
                sub: homify(&e.dir),
                full_path: join_path(&e.dir, &e.name),
            })
            .collect()
    }

    fn search_programs(&mut self, query: &str) -> Vec<Hit> {
        if query.chars().count() < 2 {
            return Vec::new();
        }
        let programs = self.programs.get_or_insert_with(|| {
            let mut seen = HashSet::new();
            let mut found = Vec::new();
            for dir in std::env::var("PATH").unwrap_or_default().split(':') {
                let Ok(read) = std::fs::read_dir(dir) else {
                    continue;
                };
                for e in read.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if seen.insert(name.clone()) {
                        found.push((name, dir.to_string()));
                    }
                }
            }
            found
        });
        let scored = programs
            .iter()
            .filter_map(|p| {
                let score = fuzzy_score(query, &p.0);
                (score > 0).then_some((score, p))
            })
            .collect();
        top(scored, MAX_EXEC_RESULTS)
            .into_iter()
            .map(|(name, dir)| Hit {
                kind: Kind::Executable,
                value: name.clone(),
                display: name.clone(),
                sub: homify(dir),
                full_path: join_path(dir, name),
            })
            .collect()
    }

    fn run_search(&mut self) {
        let query = self.query_text();
        let mut hits: Vec<Hit> = Vec::new();

        if query.trim().is_empty() {
            hits.extend(self.history.iter().take(RECENT_HISTORY).map(history_hit));
            hits.extend(visited_hits("", RECENT_FOLDERS));
        } else {
            let scored = self
                .history
                .iter()
                .filter_map(|e| {
                    let score = fuzzy_score(&query, &e.cmd);
                    (score > 0).then_some((score, e))
                })
                .collect();
            hits.extend(top(scored, MAX_HISTORY_RESULTS).into_iter().map(history_hit));
            let visited = visited_hits(&query, MAX_VISITED_RESULTS);
            // A folder is listed once: under the folders that are visited.
            let files = self.search_files(&query);
            hits.extend(files.into_iter().filter(|f| !visited.iter().any(|v| v.full_path == f.full_path)));
            hits.extend(visited);
            hits.extend(
                crate::builtins::BUILTIN_NAMES
                    .iter()
                    .filter(|b| fuzzy_score(&query, b) > 0)
                    .map(|b| Hit {
                        kind: Kind::Builtin,
                        value: b.to_string(),
                        display: b.to_string(),
                        sub: "fsh builtin".to_string(),
                        full_path: String::new(),
                    }),
            );
            hits.extend(
                self.aliases
                    .iter()
                    .filter(|(name, _)| fuzzy_score(&query, name) > 0)
                    .map(|(name, value)| Hit {
                        kind: Kind::Alias,
                        value: name.clone(),
                        display: name.clone(),
                        sub: value.clone(),
                        full_path: String::new(),
                    }),
            );
            hits.extend(self.search_programs(&query));
        }

        self.rows.clear();
        for kind in KINDS {
            let group: Vec<Hit> = hits.iter().filter(|h| h.kind == kind).cloned().collect();
            if group.is_empty() {
                continue;
            }
            self.rows.push(Row::Header(kind, group.len()));
            self.rows.extend(group.into_iter().map(Row::Result));
        }
        self.sel = self.rows.iter().position(|r| matches!(r, Row::Result(_))).unwrap_or(0);
        self.scroll = 0;
    }

    fn draw_search_bar(&self) {
        let cols = tui::cols();
        let before: String = self.query[..self.cursor].iter().collect();
        let under = self.query.get(self.cursor).copied().unwrap_or(' ');
        let after: String = self.query.iter().skip(self.cursor + 1).collect();
        let line = format!(
            "{} {}{}{}",
            sty("40;37", " search "),
            sty("37", &before),
            sty("47;30", &under.to_string()),
            sty("37", &after)
        );
        tui::w(&format!("{}{}{}", at(NR + 1, 1), CLR, tui::pad_or_trim(&line, cols)));
    }

    fn draw_results(&self) {
        let cols = tui::cols();
        let vis = self.vis();
        let mut lines = Vec::with_capacity(vis);

        for (idx, row) in self.rows.iter().enumerate().skip(self.scroll).take(vis) {
            let active = idx == self.sel;
            match row {
                Row::Header(kind, count) => {
                    let label = format!("  {}  ({})", kind.label(), count);
                    lines.push(if active {
                        sty("43;30;1", &tui::pad_or_trim(&label, cols))
                    } else {
                        sty("33;1", &label)
                    });
                }
                Row::Result(hit) => {
                    let sub = tui::truncate(&hit.sub, cols / 2);
                    let sub_w = tui::text_width(&sub);
                    let left_w = cols.saturating_sub(sub_w + 2);
                    let display = tui::truncate(&hit.display, left_w.saturating_sub(6).max(8));
                    let left = tui::pad_or_trim(&format!("  {}{}", hit.kind.icon(), display), left_w);
                    lines.push(if active {
                        sty(ACTIVE, &tui::pad_or_trim(&format!("{}  {}", left, sub), cols))
                    } else {
                        let hidden = hit.display.starts_with('.');
                        format!("{}  {}", sty(&hit.kind.color(hidden), &left), dim(&sub))
                    });
                }
            }
        }
        if self.rows.is_empty() && !self.query.is_empty() {
            lines.push(sty("90", "  (no results)"));
        }
        draw_lines(NR + 2, vis, &lines);
    }

    fn render(&mut self) {
        let vis = self.vis();
        tui::adjust_scroll(self.sel, &mut self.scroll, vis);
        tui::draw_navbar(&[vec![nav("Nav", "Navigate"), nav("Ent", "Select"), nav("Esc", "Cancel")]]);
        self.draw_search_bar();
        self.draw_results();
        let total = self.rows.iter().filter(|r| matches!(r, Row::Result(_))).count();
        tui::draw_bottom_bar(
            &format!("Search  {} result{}", total, if total == 1 { "" } else { "s" }),
            &tui::scroll_hint(self.rows.len(), self.scroll, vis),
        );
    }

    fn redraw(&mut self) {
        tui::clear_screen();
        self.render();
    }

    /// Moves to the next result in the given direction, skipping headers.
    fn navigate(&mut self, down: bool) {
        let mut next = self.sel as i64;
        loop {
            next += if down { 1 } else { -1 };
            match usize::try_from(next).ok().and_then(|i| self.rows.get(i)) {
                None => return,
                Some(Row::Header(..)) => continue,
                Some(Row::Result(_)) => break,
            }
        }
        self.sel = next as usize;
    }

    /// Asks before trashing a search result. Returns true when it was trashed.
    fn confirm_delete(&mut self, hit: &Hit) -> bool {
        let confirm_nav = vec![
            nav_colored("Y", "Move to Trash", NavColor::Yellow),
            nav_colored("N/Esc", "Cancel", NavColor::Green),
        ];
        let lines = vec![
            sty("1;31", "  Move to Trash?"),
            format!("{}{}", sty("37", "  Are you sure you want to delete: "), sty("36", &hit.display)),
            dim(&format!("  Path: {}", hit.sub)),
        ];
        loop {
            tui::clear_screen();
            tui::draw_navbar(&[confirm_nav.clone()]);
            draw_lines(3, lines.len(), &lines);
            tui::draw_bottom_bar("Confirm Delete", "");
            match read_key() {
                Key::Char('y') | Key::Char('Y') => break,
                Key::Char('n') | Key::Char('N') | Key::Esc | Key::Ctrl('c') | Key::Eof => return false,
                _ => {}
            }
        }
        match crate::trash::move_to_trash(&hit.full_path) {
            Ok(()) => {
                // The tree changed; read it again for the next search.
                self.tree = None;
                true
            }
            Err(e) => {
                tui::w(&format!("{}{}{}", at(tui::rows(), 1), CLR, sty("31", &format!(" Error: {}", e))));
                let _ = read_key_timeout(1500);
                false
            }
        }
    }

    /// The panel for a directory result: look inside, cd into it or trash it.
    fn dir_action(&mut self, hit: &Hit) -> Option<Outcome> {
        let action_nav = vec![nav("Ent", "cd into"), nav("D", "Delete"), nav("Esc", "Back")];
        let readable = std::fs::read_dir(&hit.full_path).is_ok();
        let children = preview::list_dir(&hit.full_path);
        loop {
            let avail = tui::rows().saturating_sub(5).max(1);
            let room = avail.saturating_sub(3);
            let mut lines = vec![
                format!("{}  {}", sty("34;1", &format!("▸ {}", hit.display)), dim(&hit.sub)),
                rule(),
            ];
            if !readable {
                lines.push(sty("31", "  cannot read directory"));
            } else if children.is_empty() {
                lines.push(sty("90", "  (empty directory)"));
            }
            for c in children.iter().take(room) {
                lines.push(if c.is_dir {
                    format!("{}{}", sty("34", "  ▸ "), sty("37", &format!("{}/", c.name)))
                } else {
                    format!("    {}", sty("37", &c.name))
                });
            }
            if children.len() > room {
                lines.push(sty("90", &format!("  ... and {} more", children.len() - room)));
            }
            tui::clear_screen();
            tui::draw_navbar(&[action_nav.clone()]);
            draw_lines(5, avail, &lines);
            tui::draw_bottom_bar(&hit.display, "");

            match read_key() {
                Key::Esc => return None,
                Key::Ctrl('c') | Key::Eof => return Some(Outcome::Cancelled),
                Key::Enter => {
                    if readable {
                        crate::builtins::change_dir(&hit.full_path);
                        return Some(Outcome::Line(String::new()));
                    }
                }
                Key::Char('d') | Key::Char('D') => {
                    if self.confirm_delete(hit) {
                        self.run_search();
                        return None;
                    }
                }
                _ => {}
            }
        }
    }

    /// The panel for a file result: a scrollable preview, then an editor row.
    fn file_action(&mut self, hit: &Hit) -> Option<Outcome> {
        let full = &hit.full_path;
        let name = util::base_name(full);
        let editors = installed_editors();
        let lines = preview::read_text_lines(full);
        let stat = std::fs::metadata(full).ok();
        let mut picking = false;
        let mut editor_sel = 0usize;
        let mut scroll = 0usize;
        let file_nav = vec![nav("Up/Dn", "Scroll"), nav("Ent", "Open Editor"), nav("D", "Delete"), nav("Esc", "Back")];

        loop {
            let (cols, rows) = (tui::cols(), tui::rows());
            let avail = rows.saturating_sub(6).max(1);
            let body_h = avail.saturating_sub(4).max(1);
            let total = lines.as_ref().map(|l| l.len()).unwrap_or(0);
            scroll = scroll.min(total.saturating_sub(body_h));

            let meta = |label: &str, value: &str| format!("{}{}", dim(&format!("  {:<9}", label)), sty("37", value));
            let (size, modified) = match &stat {
                Some(s) => {
                    let ms = s
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    (util::fmt_size(s.len()), local_date_hm(ms))
                }
                None => ("?".to_string(), "?".to_string()),
            };
            let ext = util::ext_of(full);
            let mut out = vec![
                meta("size", &size),
                meta("modified", &modified),
                meta("type", if ext.is_empty() { "file" } else { &ext }),
                dim(&"─".repeat(cols)),
            ];
            match &lines {
                None if stat.is_none() => out.push(sty("90", "  (cannot read file)")),
                None => out.push(sty("90", "  (binary file)")),
                Some(l) if l.is_empty() => out.push(sty("90", "  (empty file)")),
                Some(l) => {
                    for (i, text) in l.iter().enumerate().skip(scroll).take(body_h) {
                        out.push(format!(
                            "{}{}",
                            dim(&format!("{:>4} ", i + 1)),
                            sty("37", &tui::truncate(text, cols.saturating_sub(7)))
                        ));
                    }
                }
            }

            tui::clear_screen();
            tui::draw_navbar(&[file_nav.clone()]);
            draw_lines(3, avail, &out);
            let (info, prompt) = if picking {
                let row: String = editors
                    .iter()
                    .enumerate()
                    .map(|(i, e)| sty(if i == editor_sel { ACTIVE } else { "36" }, &format!(" {} ", e)))
                    .collect();
                (sty("33;1", &format!("  Choose an editor to open {}:", name)), format!("  {}", row))
            } else {
                (
                    format!("{}{}", sty("37", "  file: "), sty("37;1", &name)),
                    format!(
                        "{}{}{}{}{}",
                        sty("37", "  Press "),
                        sty("37", "["),
                        sty("34;1", "Enter"),
                        sty("37", "]"),
                        sty("37", " to open editor...")
                    ),
                )
            };
            tui::w(&format!(
                "{}{}{}{}{}{}",
                at(rows.saturating_sub(2), 1),
                CLR,
                info,
                at(rows.saturating_sub(1), 1),
                CLR,
                prompt
            ));
            tui::draw_bottom_bar("", &tui::scroll_hint(total, scroll, body_h));

            match read_key() {
                Key::Esc | Key::Ctrl('c') | Key::Eof => {
                    if !picking {
                        return None;
                    }
                    picking = false;
                }
                Key::Char('d') | Key::Char('D') if !picking => {
                    if self.confirm_delete(hit) {
                        self.run_search();
                        return None;
                    }
                }
                Key::Up => scroll = scroll.saturating_sub(1),
                Key::Down => scroll += 1,
                Key::PageUp => scroll = scroll.saturating_sub(10),
                Key::PageDown => scroll += 10,
                Key::Left if picking => editor_sel = editor_sel.saturating_sub(1),
                Key::Right if picking => editor_sel = (editor_sel + 1).min(editors.len().saturating_sub(1)),
                Key::Enter => {
                    if editors.is_empty() {
                        tui::w(&format!("{}{}{}", at(rows, 1), CLR, sty("31", "  no editors found")));
                        let _ = read_key_timeout(1500);
                    } else if !picking && editors.len() > 1 {
                        picking = true;
                    } else {
                        crate::builtins::change_dir(&util::parent_of(full));
                        return Some(Outcome::Line(format!("{} {}", editors[editor_sel], shell_quote(full))));
                    }
                }
                _ => {}
            }
        }
    }

    fn run(&mut self) -> Outcome {
        self.run_search();
        self.redraw();
        // True while a typed change has not been searched for yet.
        let mut stale = false;

        loop {
            let key = if stale {
                // Search once typing pauses; short queries search at once.
                let wait = if self.query.len() < 2 { 0 } else { DEBOUNCE_MS };
                match read_key_timeout(wait) {
                    Some(key) => key,
                    None => {
                        stale = false;
                        self.run_search();
                        self.render();
                        continue;
                    }
                }
            } else {
                read_key()
            };

            match key {
                Key::Ctrl('c') | Key::Esc | Key::Eof => return Outcome::Cancelled,
                Key::Enter => {
                    if stale {
                        stale = false;
                        self.run_search();
                    }
                    let Some(Row::Result(hit)) = self.rows.get(self.sel) else {
                        continue;
                    };
                    let hit = hit.clone();
                    let outcome = match hit.kind {
                        Kind::Dir | Kind::Visited => self.dir_action(&hit),
                        Kind::File => self.file_action(&hit),
                        _ => Some(Outcome::Line(hit.value.clone())),
                    };
                    if let Some(outcome) = outcome {
                        return outcome;
                    }
                    self.redraw();
                    continue;
                }
                Key::Up => self.navigate(false),
                Key::Down => self.navigate(true),
                Key::Left => self.cursor = self.cursor.saturating_sub(1),
                Key::Right => self.cursor = (self.cursor + 1).min(self.query.len()),
                Key::Home => self.cursor = 0,
                Key::End => self.cursor = self.query.len(),
                Key::Backspace | Key::Ctrl('h') => {
                    if self.cursor == 0 {
                        continue;
                    }
                    self.cursor -= 1;
                    self.query.remove(self.cursor);
                    stale = true;
                }
                Key::Char(c) => {
                    self.query.insert(self.cursor, c);
                    self.cursor += 1;
                    stale = true;
                }
                Key::Resize => {
                    self.redraw();
                    continue;
                }
                _ => continue,
            }
            if stale {
                // Show the typed text straight away; results follow.
                self.draw_search_bar();
            } else {
                self.render();
            }
        }
    }
}

/// Opens the search screen. `history` is newest first.
pub fn show(history: &[HistoryEntry], aliases: &[(String, String)]) -> Outcome {
    let _screen = Screen::enter();
    let mut search = Search {
        history,
        aliases,
        query: Vec::new(),
        cursor: 0,
        sel: 0,
        scroll: 0,
        rows: Vec::new(),
        tree: None,
        programs: None,
    };
    search.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoring() {
        assert_eq!(fuzzy_score("xyz", "main.rs"), 0);
        // A match at the start of a word beats one in the middle.
        assert!(fuzzy_score("main", "main.rs") > fuzzy_score("ain", "main.rs"));
        assert!(fuzzy_score("rs", "main.rs") > fuzzy_score("ai", "main.rs"));
        // Every word has to be there.
        assert!(fuzzy_score("git push", "git push origin") > 0);
        assert_eq!(fuzzy_score("git pull", "git push origin"), 0);
        // Separators in the target do not get in the way.
        assert!(fuzzy_score("myfile", "my_file.txt") > 0);
        assert_eq!(fuzzy_score("  ", "anything"), 1);
    }

    #[test]
    fn best_matches_come_first() {
        let ranked = top(vec![(20, "low"), (80, "high"), (50, "mid"), (80, "high2")], 3);
        assert_eq!(ranked, vec!["high", "high2", "mid"]);
    }

    #[test]
    fn quoting_for_the_prompt() {
        assert_eq!(shell_quote("/a/b c.txt"), "'/a/b c.txt'");
        assert_eq!(shell_quote("/a/it's $x"), "\"/a/it's \\$x\"");
    }
}
