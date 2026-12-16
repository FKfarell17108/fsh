//! File and directory preview for the browser (port of preview.ts).
//!
//! Differences from the TypeScript version:
//! - Only the visible lines are rendered, not the whole file on every key.
//! - The pane stops above the hint row instead of drawing one line under it.
//! - Tabs are expanded and control characters dropped, so a file cannot
//!   break the layout; wide characters are measured properly.
//! - Directory entries follow symlinks, so a linked directory can be browsed.
//! - Directory size stops counting after a fixed number of entries (shown
//!   with a leading ">") so a huge tree cannot stall the cursor.
//! - Pipes and devices are never opened.

use crate::tui::{self, at, char_width, dim, hex_code, sty, ACTIVE};
use crate::util::{self, fmt_size, homify, local_date_hm};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, Instant, UNIX_EPOCH};

pub const IMAGE_EXTS: [&str; 9] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "ico", "tiff", "tif"];
pub const VIDEO_EXTS: [&str; 8] = ["mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v"];
/// Documents that only a desktop application can show.
pub const DOCUMENT_EXTS: [&str; 12] =
    ["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "epub"];

/// Terminal width from which the preview sits beside the list by default.
pub const SPLIT_THRESHOLD: usize = 110;
/// Rows the overlay preview takes at the bottom, including its rule.
pub const OVERLAY_LINES: usize = 12;

const MAX_TEXT_BYTES: u64 = 10 * 1024 * 1024;
const DIR_SIZE_BUDGET: usize = 20_000;
/// Longest the size of a folder may take to add up. The cursor waits for it,
/// and a slow disk (a Windows drive under `/mnt`) can take seconds otherwise.
const DIR_SIZE_TIME: Duration = Duration::from_millis(60);
/// Longest the listing of a previewed archive may take, and how many of its
/// names are shown.
const ARCHIVE_LIST_TIME: Duration = Duration::from_millis(150);
const ARCHIVE_LIST_MAX: usize = 500;
/// Longest the listing of a previewed folder may take, for the same reason.
const DIR_LIST_TIME: Duration = Duration::from_millis(120);
const TAB_WIDTH: usize = 4;

pub fn is_image_ext(ext: &str) -> bool {
    IMAGE_EXTS.contains(&ext)
}

pub fn is_video_ext(ext: &str) -> bool {
    VIDEO_EXTS.contains(&ext)
}

pub fn is_document_ext(ext: &str) -> bool {
    DOCUMENT_EXTS.contains(&ext)
}

// ---------------------------------------------------------------------------
// Image viewer (feh)
// ---------------------------------------------------------------------------

static FEH: Mutex<Option<Child>> = Mutex::new(None);

/// Closes the image window, if one is open.
pub fn close_image() {
    if let Ok(mut guard) = FEH.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// How long feh gets to fail before its window is taken to be open.
const FEH_START: std::time::Duration = std::time::Duration::from_millis(250);

fn show_with_feh(full_path: &str, width: u32, height: u32) -> Result<(), String> {
    close_image();
    let (screen_w, screen_h) = (1920.0_f64, 1080.0_f64);
    let max_w = (screen_w * 0.6).floor();
    let max_h = (screen_h * 0.8).floor();
    let (w, h) = (width as f64, height as f64);

    let mut scale = 1.0_f64;
    if w > max_w {
        scale = scale.min(max_w / w);
    }
    if h > max_h {
        scale = scale.min(max_h / h);
    }
    let img_w = (w * scale).floor();
    let img_h = (h * scale).floor();
    let x = ((screen_w - img_w) / 2.0).floor();
    let y = ((screen_h - img_h) / 2.0).floor();
    let geometry = format!("{}x{}+{}+{}", img_w as i64, img_h as i64, x as i64, y as i64);

    let mut cmd = Command::new("feh");
    // TS passes `--name` and `--no-embed`, which feh does not have: it
    // complains about both and takes the name for a second file.
    cmd.args([
        "--borderless",
        "--hide-pointer",
        "--geometry",
        &geometry,
        "--class",
        "fsh-preview",
        "--scale-down",
        "--no-menus",
        "--auto-zoom",
        full_path,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    // A session that was not told where the display is (a login shell under
    // WSL can be one) still has it at the usual place.
    let known = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if !known("DISPLAY") && !known("WAYLAND_DISPLAY") && std::path::Path::new("/tmp/.X11-unix/X0").exists() {
        cmd.env("DISPLAY", ":0");
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err("feh is not installed".to_string()),
        Err(e) => return Err(format!("feh: {}", util::io_error_text(&e))),
    };
    // feh that cannot open a window says so and leaves at once.
    let started = std::time::Instant::now();
    while started.elapsed() < FEH_START {
        if let Ok(Some(_)) = child.try_wait() {
            let mut said = String::new();
            if let Some(mut err) = child.stderr.take() {
                let _ = err.read_to_string(&mut said);
            }
            let reason = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("feh could not open a window");
            return Err(reason.trim().to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if let Ok(mut guard) = FEH.lock() {
        *guard = Some(child);
    }
    Ok(())
}

/// Opens an image in a feh window, or says why that did not work.
pub fn open_image(full_path: &str) -> Result<(), String> {
    if !is_image_ext(&util::ext_of(full_path)) {
        return Err("not an image".to_string());
    }
    // The size sits in the first part of the file, so that is all we read.
    let mut head = Vec::new();
    if let Ok(file) = std::fs::File::open(full_path) {
        let _ = file.take(1024 * 1024).read_to_end(&mut head);
    }
    let (width, height) = image_dimensions(&head).unwrap_or((800, 600));
    show_with_feh(full_path, width, height)
}

fn be16(buf: &[u8], i: usize) -> Option<u32> {
    Some(u16::from_be_bytes([*buf.get(i)?, *buf.get(i + 1)?]) as u32)
}

fn le16(buf: &[u8], i: usize) -> Option<u32> {
    Some(u16::from_le_bytes([*buf.get(i)?, *buf.get(i + 1)?]) as u32)
}

fn be32(buf: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*buf.get(i)?, *buf.get(i + 1)?, *buf.get(i + 2)?, *buf.get(i + 3)?]))
}

fn le32i(buf: &[u8], i: usize) -> Option<i32> {
    Some(i32::from_le_bytes([*buf.get(i)?, *buf.get(i + 1)?, *buf.get(i + 2)?, *buf.get(i + 3)?]))
}

fn sane(width: u32, height: u32) -> Option<(u32, u32)> {
    if width > 0 && height > 0 && width < 100_000 && height < 100_000 {
        Some((width, height))
    } else {
        None
    }
}

/// Width and height of a PNG, JPEG, GIF or BMP image, read from its header.
pub fn image_dimensions(buf: &[u8]) -> Option<(u32, u32)> {
    if buf.len() < 24 {
        return None;
    }
    if buf.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        return sane(be32(buf, 16)?, be32(buf, 20)?);
    }
    if buf.starts_with(&[0xff, 0xd8, 0xff]) {
        // Walk the JPEG segments until a start-of-frame marker.
        let mut i = 2;
        while i + 9 < buf.len() {
            if buf[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = buf[i + 1];
            if (0xc0..=0xc3).contains(&marker) {
                return sane(be16(buf, i + 7)?, be16(buf, i + 5)?);
            }
            if marker == 0xff {
                i += 1;
                continue;
            }
            let len = be16(buf, i + 2)? as usize;
            if len < 2 {
                break;
            }
            i += 2 + len;
        }
        return None;
    }
    if buf.starts_with(b"GIF") {
        return sane(le16(buf, 6)?, le16(buf, 8)?);
    }
    if buf.starts_with(b"BM") {
        let width = le32i(buf, 18)?;
        let height = le32i(buf, 22)?;
        if width <= 0 {
            return None;
        }
        return sane(width as u32, height.unsigned_abs());
    }
    None
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
pub enum Pref {
    Auto,
    Split,
    Overlay,
}

/// True when the preview sits beside the list, false when it is the overlay
/// at the bottom.
pub fn is_split(pref: Pref) -> bool {
    match pref {
        Pref::Split => true,
        Pref::Overlay => false,
        Pref::Auto => tui::cols() >= SPLIT_THRESHOLD,
    }
}

fn preview_cols() -> usize {
    tui::cols() * 2 / 5
}

/// Width of the list when the preview is beside it.
pub fn list_cols() -> usize {
    tui::cols().saturating_sub(preview_cols() + 1).max(1)
}

// ---------------------------------------------------------------------------
// Content
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        util::base_name(&self.name).starts_with('.')
    }
}

pub struct FileMeta {
    size: String,
    modified: String,
    ext: String,
}

pub struct DirMeta {
    dirs: usize,
    files: usize,
    size: String,
    /// The listing was cut short, so the counts are lower bounds.
    partial: bool,
}

pub enum Content {
    Text { lines: Vec<String>, meta: FileMeta },
    Binary { meta: FileMeta },
    Dir { entries: Vec<Entry>, meta: DirMeta },
    Image { meta: FileMeta, width: u32, height: u32 },
    /// The path could not be read at all (a dangling link, for instance).
    Empty,
}

fn is_binary(buf: &[u8]) -> bool {
    buf.iter()
        .take(512)
        .any(|&b| b == 0 || b < 8 || (b > 13 && b < 32 && b != 27))
}

/// Makes a line safe to draw: tabs become spaces, other control characters
/// are dropped.
fn clean_line(line: &str) -> String {
    if !line.chars().any(|c| c.is_control()) {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len());
    let mut col = 0;
    for c in line.chars() {
        if c == '\t' {
            let n = TAB_WIDTH - col % TAB_WIDTH;
            out.push_str(&" ".repeat(n));
            col += n;
        } else if !c.is_control() {
            out.push(c);
            col += char_width(c);
        }
    }
    out
}

/// Limits for adding up the size of a folder.
struct SizeWalk {
    /// Entries that may still be looked at.
    budget: usize,
    deadline: Instant,
    /// Device of the folder being measured. Folders on another device (a
    /// mounted drive, `/proc`) are not entered, like `du -x`.
    dev: u64,
    /// Set when the walk stopped early, so the total is a lower bound.
    cut: bool,
}

/// Total size of the files below `dir`, at most three levels down. Stops
/// early, setting `walk.cut`, in a very large or very slow tree.
fn dir_size(dir: &str, depth: usize, walk: &mut SizeWalk) -> u64 {
    if depth > 3 {
        return 0;
    }
    let mut total = 0;
    let Ok(read) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in read.flatten() {
        if walk.budget == 0 || Instant::now() >= walk.deadline {
            walk.cut = true;
            break;
        }
        walk.budget -= 1;
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if meta.dev() == walk.dev {
                total += dir_size(&entry.path().to_string_lossy(), depth + 1, walk);
            }
        } else {
            total += meta.len();
        }
    }
    total
}

/// Whether a listed entry is a directory. The type comes with the listing,
/// so only a link costs a second look (to see what it points at); asking the
/// disk about every entry makes a big folder on a slow drive take seconds.
pub fn entry_is_dir(e: &std::fs::DirEntry) -> bool {
    match e.file_type() {
        Ok(kind) if kind.is_symlink() => std::fs::metadata(e.path()).map(|m| m.is_dir()).unwrap_or(false),
        Ok(kind) => kind.is_dir(),
        Err(_) => false,
    }
}

/// Entries of a directory, directories first, each group by name. With a
/// deadline the listing may stop early; the flag says whether it did.
fn read_entries(dir: &str, deadline: Option<Instant>) -> (Vec<Entry>, bool) {
    let mut entries: Vec<Entry> = Vec::new();
    let mut cut = false;
    if let Ok(read) = std::fs::read_dir(dir) {
        for e in read.flatten() {
            if deadline.is_some_and(|d| Instant::now() >= d) {
                cut = true;
                break;
            }
            entries.push(Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: entry_is_dir(&e),
            });
        }
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| util::locale_cmp(&a.name, &b.name)));
    (entries, cut)
}

/// Entries of a directory, directories first, each group by name.
pub fn list_dir(dir: &str) -> Vec<Entry> {
    read_entries(dir, None).0
}

fn build(full_path: &str) -> Content {
    let Ok(stat) = std::fs::metadata(full_path) else {
        return Content::Empty;
    };

    if stat.is_dir() {
        let (entries, partial) = read_entries(full_path, Some(Instant::now() + DIR_LIST_TIME));
        let dirs = entries.iter().filter(|e| e.is_dir).count();
        let mut walk = SizeWalk {
            budget: DIR_SIZE_BUDGET,
            deadline: Instant::now() + DIR_SIZE_TIME,
            dev: stat.dev(),
            cut: false,
        };
        let bytes = dir_size(full_path, 0, &mut walk);
        let size = if walk.cut {
            format!("> {}", fmt_size(bytes))
        } else {
            fmt_size(bytes)
        };
        let meta = DirMeta { dirs, files: entries.len() - dirs, size, partial };
        return Content::Dir { entries, meta };
    }

    let modified_ms = stat
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let meta = FileMeta {
        size: fmt_size(stat.len()),
        modified: local_date_hm(modified_ms),
        ext: util::ext_of(full_path),
    };

    // An archive shows what is in it. Listing a big compressed one means
    // reading all of it, so it is given a short time and no more.
    if stat.is_file() && crate::archive::is_archive(&util::base_name(full_path)) {
        if let Some(names) = crate::archive::list(full_path, ARCHIVE_LIST_TIME) {
            let total = names.len();
            let mut lines: Vec<String> = names.into_iter().take(ARCHIVE_LIST_MAX).map(|n| clean_line(&n)).collect();
            if total > ARCHIVE_LIST_MAX {
                lines.push(format!("… and {} more", total - ARCHIVE_LIST_MAX));
            }
            return Content::Text { lines, meta };
        }
    }

    if !stat.is_file() || stat.len() > MAX_TEXT_BYTES {
        return Content::Binary { meta };
    }
    if stat.len() == 0 {
        return Content::Text { lines: Vec::new(), meta };
    }
    let Ok(buf) = std::fs::read(full_path) else {
        return Content::Binary { meta };
    };
    if is_image_ext(&meta.ext) {
        if let Some((width, height)) = image_dimensions(&buf) {
            return Content::Image { meta, width, height };
        }
    }
    if is_binary(&buf) {
        return Content::Binary { meta };
    }
    Content::Text { lines: text_lines(&buf), meta }
}

/// Lines of a text file, cleaned for display. None when the file cannot be
/// read, is too large or is not text.
pub fn read_text_lines(full_path: &str) -> Option<Vec<String>> {
    let stat = std::fs::metadata(full_path).ok()?;
    if !stat.is_file() || stat.len() > MAX_TEXT_BYTES {
        return None;
    }
    let buf = std::fs::read(full_path).ok()?;
    if is_binary(&buf) {
        return None;
    }
    Some(text_lines(&buf))
}

fn text_lines(buf: &[u8]) -> Vec<String> {
    if buf.is_empty() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(buf);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    text.split('\n')
        .map(|l| clean_line(l.strip_suffix('\r').unwrap_or(l)))
        .collect()
}

/// SGR codes for the text of a file with this extension.
fn line_color(ext: &str) -> String {
    let hex = match ext {
        "ts" | "tsx" => "#6EC6BF",
        "js" | "jsx" | "py" => "#FFD580",
        "json" | "sh" | "bash" => "#AEDD87",
        "md" | "php" => "#D4A9F5",
        "css" | "go" => "#70D4FF",
        "html" | "xml" | "rs" => "#FFA878",
        "yml" | "yaml" | "toml" | "env" => "#FF9E64",
        "java" => "#F5C542",
        "c" | "cpp" | "h" => "#B0B8D8",
        "rb" => "#FF7B8A",
        "sql" => "#5BC8F5",
        "log" => "#888FA8",
        _ => return "37".to_string(),
    };
    hex_code(hex)
}

/// Pads a styled line to `width` columns, or cuts it and ends it with "…".
fn pad_line(line: &str, width: usize) -> String {
    let len = tui::visible_len(line);
    if len > width {
        format!("{}{}", tui::pad_or_trim(line, width.saturating_sub(1)), dim("…"))
    } else {
        format!("{}{}", line, " ".repeat(width - len))
    }
}

fn meta_row(label: &str, value: &str) -> String {
    format!("{}{}", dim(&format!("  {:<10}", label)), sty("37", value))
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

pub struct State {
    pub path: String,
    pub content: Option<Content>,
    pub scroll_top: usize,
    scroll_left: usize,
    cursor_row: usize,
    cursor_col: usize,
    /// True while the user moves a cursor through the text.
    pub cursor_mode: bool,
}

impl State {
    pub fn new() -> State {
        State {
            path: String::new(),
            content: None,
            scroll_top: 0,
            scroll_left: 0,
            cursor_row: 0,
            cursor_col: 0,
            cursor_mode: false,
        }
    }

    pub fn clear(&mut self) {
        self.path.clear();
        self.content = None;
    }

    /// Points the preview at `full_path`. Nothing is re-read when the path is
    /// unchanged, unless `force` is set.
    pub fn set(&mut self, full_path: &str, force: bool) {
        if !force && self.path == full_path && self.content.is_some() {
            return;
        }
        if self.is_image() && !is_image_ext(&util::ext_of(full_path)) {
            close_image();
        }
        self.path = full_path.to_string();
        self.content = Some(build(full_path));
        self.scroll_top = 0;
        self.scroll_left = 0;
        self.cursor_row = 0;
        self.cursor_col = 0;
    }

    pub fn is_dir(&self) -> bool {
        matches!(self.content, Some(Content::Dir { .. }))
    }

    pub fn is_text(&self) -> bool {
        matches!(self.content, Some(Content::Text { .. }))
    }

    pub fn is_image(&self) -> bool {
        matches!(self.content, Some(Content::Image { .. }))
    }

    /// Entries of the previewed directory (empty for anything else).
    pub fn dir_entries(&self) -> &[Entry] {
        match &self.content {
            Some(Content::Dir { entries, .. }) => entries,
            _ => &[],
        }
    }

    fn text_lines(&self) -> &[String] {
        match &self.content {
            Some(Content::Text { lines, .. }) => lines,
            _ => &[],
        }
    }

    fn line_len(&self, row: usize) -> usize {
        self.text_lines().get(row).map(|l| l.chars().count()).unwrap_or(0)
    }

    /// Starts cursor mode with the cursor on a line that is on screen.
    pub fn start_cursor(&mut self, vis_h: usize) {
        self.cursor_mode = true;
        let last = self.text_lines().len().saturating_sub(1);
        let bottom = self.scroll_top + vis_h.max(1) - 1;
        self.cursor_row = self.cursor_row.clamp(self.scroll_top, bottom).min(last);
        self.cursor_col = self.cursor_col.min(self.line_len(self.cursor_row));
    }

    pub fn stop_cursor(&mut self) {
        self.cursor_mode = false;
        self.scroll_left = 0;
    }

    /// Scrolls the body by `delta` lines. Drawing clamps the result.
    pub fn scroll_by(&mut self, delta: i64) {
        self.scroll_top = (self.scroll_top as i64 + delta).max(0) as usize;
    }

    /// Moves the text cursor and keeps it inside a window of `vis_h` lines
    /// and `body_w` columns.
    pub fn move_cursor(&mut self, d_row: i64, d_col: i64, vis_h: usize, body_w: usize) {
        let total = self.text_lines().len();
        if total == 0 {
            return;
        }

        if d_col > 0 {
            if self.cursor_col + 1 > self.line_len(self.cursor_row) {
                if self.cursor_row + 1 < total {
                    self.cursor_row += 1;
                    self.cursor_col = 0;
                }
            } else {
                self.cursor_col += 1;
            }
        } else if d_col < 0 {
            if self.cursor_col == 0 {
                if self.cursor_row > 0 {
                    self.cursor_row -= 1;
                    self.cursor_col = self.line_len(self.cursor_row);
                }
            } else {
                self.cursor_col -= 1;
            }
        }

        if d_row != 0 {
            let row = (self.cursor_row as i64 + d_row).clamp(0, total as i64 - 1);
            self.cursor_row = row as usize;
            self.cursor_col = self.cursor_col.min(self.line_len(self.cursor_row));
        }

        if self.cursor_row < self.scroll_top {
            self.scroll_top = self.cursor_row;
        } else if self.cursor_row >= self.scroll_top + vis_h {
            self.scroll_top = self.cursor_row + 1 - vis_h;
        }
        if self.cursor_col < self.scroll_left {
            self.scroll_left = self.cursor_col;
        } else if self.cursor_col >= self.scroll_left + body_w {
            self.scroll_left = self.cursor_col + 1 - body_w;
        }
    }

    fn title(&self, slash: bool) -> String {
        let name = util::base_name(&self.path);
        sty("34;1", &format!("  {}{}", name, if slash { "/" } else { "" }))
    }

    fn file_meta(&self, meta: &FileMeta, width: usize) -> Vec<String> {
        let rule = dim(&"─".repeat(width));
        let mut rows = vec![
            rule.clone(),
            meta_row("size", &meta.size),
            meta_row("modified", &meta.modified),
            meta_row("path", &homify(&self.path)),
        ];
        if !meta.ext.is_empty() {
            rows.push(meta_row("type", &meta.ext));
        }
        rows.push(rule);
        rows
    }

    /// The fixed lines above the scrolling body.
    fn header(&self, width: usize) -> Vec<String> {
        match &self.content {
            None | Some(Content::Empty) => Vec::new(),
            Some(Content::Binary { meta }) => {
                let mut rows = vec![dim("  binary file")];
                rows.extend(self.file_meta(meta, width));
                rows
            }
            Some(Content::Dir { meta, .. }) => {
                let rule = dim(&"─".repeat(width));
                // A listing that was cut short only gives lower bounds.
                let count = |n: usize| if meta.partial { format!("> {}", n) } else { n.to_string() };
                vec![
                    self.title(true),
                    rule.clone(),
                    meta_row("items", &count(meta.dirs + meta.files)),
                    meta_row("dirs", &count(meta.dirs)),
                    meta_row("files", &count(meta.files)),
                    meta_row("size", &meta.size),
                    rule,
                ]
            }
            Some(Content::Image { meta, width: w, height: h }) => {
                let mut rows = vec![self.title(false)];
                rows.extend(self.file_meta(meta, width));
                rows.push(dim(&format!("  Dimensions: {}x{}", w, h)));
                rows
            }
            Some(Content::Text { meta, .. }) => {
                let mut rows = vec![self.title(false)];
                rows.extend(self.file_meta(meta, width));
                rows
            }
        }
    }

    /// Number of header lines for the current content.
    pub fn header_len(&self) -> usize {
        self.header(1).len()
    }

    fn body_len(&self) -> usize {
        match &self.content {
            None | Some(Content::Empty) => 1,
            Some(Content::Binary { .. }) | Some(Content::Image { .. }) => 0,
            Some(Content::Dir { entries, .. }) => entries.len().max(1),
            Some(Content::Text { lines, .. }) => lines.len().max(1),
        }
    }

    fn body_line(&self, i: usize, width: usize, browse_idx: Option<usize>) -> String {
        match &self.content {
            None => dim("  no preview"),
            Some(Content::Empty) => dim("  (nothing here)"),
            Some(Content::Binary { .. }) | Some(Content::Image { .. }) => String::new(),
            Some(Content::Dir { entries, .. }) => {
                let Some(e) = entries.get(i) else {
                    return dim("  (empty directory)");
                };
                let icon = if e.is_dir { "▸ " } else { "  " };
                if browse_idx == Some(i) {
                    let raw = tui::truncate(&format!("  {}{}", icon, e.name), width);
                    return sty(ACTIVE, &tui::pad_end(&raw, width));
                }
                let name_code = match (e.is_dir, e.hidden()) {
                    (true, true) => "36",
                    (true, false) => "34",
                    (false, true) => "2",
                    (false, false) => "37",
                };
                let icon = if e.is_dir { sty("34", icon) } else { icon.to_string() };
                format!("  {}{}", icon, sty(name_code, &e.name))
            }
            Some(Content::Text { lines, meta }) => {
                let Some(line) = lines.get(i) else {
                    return dim("  (empty file)");
                };
                self.text_line(i, line, &line_color(&meta.ext), width)
            }
        }
    }

    fn text_line(&self, i: usize, line: &str, color: &str, width: usize) -> String {
        let num = dim(&format!("{:>4} ", i + 1));
        let body_w = width.saturating_sub(5).max(1);
        let on_cursor = self.cursor_mode && i == self.cursor_row;

        let mut cells: Vec<char> = line.chars().skip(self.scroll_left).collect();
        let cursor = if on_cursor && self.cursor_col >= self.scroll_left {
            let c = self.cursor_col - self.scroll_left;
            while cells.len() <= c {
                cells.push(' ');
            }
            Some(c)
        } else {
            None
        };

        // Keep as many characters as fit in the pane.
        let mut shown = 0;
        let mut used = 0;
        for &ch in &cells {
            let cw = char_width(ch);
            if used + cw > body_w {
                break;
            }
            used += cw;
            shown += 1;
        }
        cells.truncate(shown);
        let pad = " ".repeat(body_w - used);

        match cursor.filter(|&c| c < cells.len()) {
            Some(c) => {
                let left: String = cells[..c].iter().collect();
                let right: String = cells[c + 1..].iter().collect();
                format!(
                    "{}{}{}{}",
                    num,
                    sty(color, &left),
                    sty("47;30", &cells[c].to_string()),
                    sty(color, &format!("{}{}", right, pad))
                )
            }
            None => {
                let text: String = cells.iter().collect();
                format!("{}{}", num, sty(color, &format!("{}{}", text, pad)))
            }
        }
    }

    /// The `vis_h` lines to show in a pane `width` columns wide.
    fn window(&mut self, width: usize, vis_h: usize, browse_idx: Option<usize>) -> Vec<String> {
        let header = self.header(width);
        let body_len = self.body_len();
        let body_vis = vis_h.saturating_sub(header.len());
        self.scroll_top = self.scroll_top.min(body_len.saturating_sub(body_vis));

        (0..vis_h)
            .map(|r| {
                let line = match header.get(r) {
                    Some(h) => h.clone(),
                    None => {
                        let i = self.scroll_top + r - header.len();
                        if i < body_len {
                            self.body_line(i, width, browse_idx)
                        } else {
                            String::new()
                        }
                    }
                };
                pad_line(&line, width)
            })
            .collect()
    }

    /// Draws the preview to the right of a list `list_w` columns wide.
    /// `nav_rows` is the height of the key bar including its rule.
    pub fn draw_split(&mut self, nav_rows: usize, list_w: usize, browse_idx: Option<usize>) {
        let pv_w = tui::cols().saturating_sub(list_w + 1).max(1);
        let start = nav_rows + 2;
        let vis_h = split_height(nav_rows);
        let mut out = String::new();
        for (r, line) in self.window(pv_w, vis_h, browse_idx).iter().enumerate() {
            out.push_str(&format!("{}{}{}", at(start + r, list_w + 1), dim("│"), line));
        }
        tui::w(&out);
    }

    /// Draws the preview across the bottom of the screen.
    pub fn draw_overlay(&mut self, browse_idx: Option<usize>) {
        let cols = tui::cols();
        let start = tui::rows().saturating_sub(OVERLAY_LINES + 1).max(1);
        let width = cols.saturating_sub(2).max(1);
        let mut out = format!("{}{}", at(start, 1), dim(&"─".repeat(cols)));
        for (r, line) in self.window(width, OVERLAY_LINES - 1, browse_idx).iter().enumerate() {
            out.push_str(&format!("{} {} ", at(start + 1 + r, 1), line));
        }
        tui::w(&out);
    }
}

/// Lines the split preview has, between the key bar and the hint row.
pub fn split_height(nav_rows: usize) -> usize {
    tui::rows().saturating_sub(nav_rows + 3).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_image_sizes() {
        let mut png = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(image_dimensions(&png), Some((640, 480)));

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0x20, 0x03, 0x58, 0x02]);
        gif.resize(30, 0);
        assert_eq!(image_dimensions(&gif), Some((800, 600)));

        // JPEG: SOI, an APP0 segment, then SOF0 with height 300 and width 400.
        let mut jpg = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x04, 0x00, 0x00];
        jpg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x01, 0x2c, 0x01, 0x90]);
        jpg.resize(40, 0);
        assert_eq!(image_dimensions(&jpg), Some((400, 300)));

        // A truncated file is not an error, just unknown.
        assert_eq!(image_dimensions(&[0x42, 0x4d, 0, 0]), None);
    }

    #[test]
    fn control_characters_cannot_break_the_layout() {
        assert_eq!(clean_line("a\tb"), "a   b");
        assert_eq!(clean_line("x\x1b[31my"), "x[31my");
        assert_eq!(clean_line("plain"), "plain");
    }

    #[test]
    fn folder_size_stops_at_its_limits() {
        let dir = std::env::temp_dir().join(format!("fsh-size-test-{}", std::process::id()));
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("a"), b"12345").unwrap();
        std::fs::write(sub.join("b"), b"123").unwrap();
        let path = dir.to_string_lossy().into_owned();
        let dev = std::fs::metadata(&dir).unwrap().dev();
        let far = Instant::now() + Duration::from_secs(60);

        let mut walk = SizeWalk { budget: 100, deadline: far, dev, cut: false };
        assert_eq!(dir_size(&path, 0, &mut walk), 8);
        assert!(!walk.cut);

        // Out of time: nothing is read and the result is marked as partial.
        let mut walk = SizeWalk { budget: 100, deadline: Instant::now(), dev, cut: false };
        assert_eq!(dir_size(&path, 0, &mut walk), 0);
        assert!(walk.cut);

        // A folder on another device is not entered.
        let mut walk = SizeWalk { budget: 100, deadline: far, dev: dev.wrapping_add(1), cut: false };
        assert_eq!(dir_size(&path, 0, &mut walk), 5);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_detection() {
        assert!(is_binary(&[b'a', 0, b'b']));
        assert!(!is_binary(b"hello\n\tworld\r\n"));
    }

    #[test]
    fn cursor_wraps_between_lines() {
        let mut st = State::new();
        st.content = Some(Content::Text {
            lines: vec!["ab".to_string(), "c".to_string()],
            meta: FileMeta { size: String::new(), modified: String::new(), ext: String::new() },
        });
        st.move_cursor(0, 1, 5, 10);
        st.move_cursor(0, 1, 5, 10);
        assert_eq!((st.cursor_row, st.cursor_col), (0, 2));
        st.move_cursor(0, 1, 5, 10);
        assert_eq!((st.cursor_row, st.cursor_col), (1, 0));
        st.move_cursor(0, -1, 5, 10);
        assert_eq!((st.cursor_row, st.cursor_col), (0, 2));
        st.move_cursor(5, 0, 5, 10);
        assert_eq!((st.cursor_row, st.cursor_col), (1, 1));
    }
}
