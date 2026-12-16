//! Prompt text and its git segment (port of `getPrompt` in main.ts and the
//! prompt half of git.ts).
//!
//! Unlike the original, the prompt never waits long for git: `git status`
//! runs on its own thread and the prompt gives it `GIT_WAIT`. A repository
//! that answers later (a big one, or one on a Windows drive) is shown with
//! what was last known about it, and the answer is used by the next prompt.

use crate::term::{colored, cyan, gray, green, red, yellow};
use crate::util::run_capture;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// How long the prompt waits for `git status` before going on without it.
const GIT_WAIT: Duration = Duration::from_millis(80);
/// How long `git status` may run in the background before it is stopped.
const GIT_LIMIT: Duration = Duration::from_secs(10);
/// Statuses of a program ended with Ctrl+C or stopped with Ctrl+Z. The user
/// did that, so it is not reported as a failure.
const BY_HAND: [i32; 2] = [128 + libc::SIGINT, 128 + libc::SIGTSTP];
/// A command shorter than this does not get its time shown.
const SLOW_COMMAND: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct GitInfo {
    pub branch: String,
    pub dirty: bool,
    pub staged: bool,
    pub untracked: bool,
    pub ahead: u32,
    pub behind: u32,
}

pub fn find_git_root(dir: &Path) -> Option<PathBuf> {
    let mut current = dir.to_path_buf();
    loop {
        if current.join(".git").exists() {
            return Some(current);
        }
        if !current.pop() {
            return None;
        }
    }
}

/// Branch name from `.git/HEAD`, or the first 7 characters of the commit when
/// HEAD is detached.
pub fn read_branch(root: &Path) -> String {
    match std::fs::read_to_string(root.join(".git").join("HEAD")) {
        Ok(head) => {
            let head = head.trim();
            match head.strip_prefix("ref: refs/heads/") {
                Some(branch) => branch.to_string(),
                None => head.chars().take(7).collect(),
            }
        }
        Err(_) => "HEAD".to_string(),
    }
}

fn parse_ahead_behind(line: &str) -> Option<(u32, u32)> {
    // "# branch.ab +1 -2"
    let mut ahead = None;
    let mut behind = None;
    for part in line.split_whitespace() {
        if let Some(n) = part.strip_prefix('+') {
            ahead = n.parse().ok();
        } else if let Some(n) = part.strip_prefix('-') {
            behind = n.parse().ok();
        }
    }
    Some((ahead?, behind?))
}

/// What the background `git status` runs have found, by repository root.
#[derive(Default)]
struct GitCache {
    known: HashMap<PathBuf, GitInfo>,
    running: HashSet<PathBuf>,
}

fn git_cache() -> &'static (Mutex<GitCache>, Condvar) {
    static CACHE: OnceLock<(Mutex<GitCache>, Condvar)> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Git state for the prompt, waiting at most `wait` for it. `None` when no
/// answer came in time and nothing is known yet about this repository.
fn git_info_within(root: &Path, wait: Duration) -> Option<GitInfo> {
    let (lock, done) = git_cache();
    let mut cache = lock.lock().ok()?;

    // One run per repository at a time: a slow one is not piled up on.
    if cache.running.insert(root.to_path_buf()) {
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let info = git_info(&root, GIT_LIMIT);
            let (lock, done) = git_cache();
            if let Ok(mut cache) = lock.lock() {
                match info {
                    Some(info) => cache.known.insert(root.clone(), info),
                    None => cache.known.remove(&root),
                };
                cache.running.remove(&root);
            }
            done.notify_all();
        });
    }

    let deadline = Instant::now() + wait;
    while cache.running.contains(root) {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        cache = done.wait_timeout(cache, left).ok()?.0;
    }
    cache.known.get(root).cloned()
}

pub fn git_info(root: &Path, limit: Duration) -> Option<GitInfo> {
    let branch = read_branch(root);

    let out = run_capture(
        "git",
        &["status", "--porcelain=v2", "--branch"],
        Some(root),
        &[],
        limit,
    )?;

    let mut info = GitInfo {
        branch,
        dirty: false,
        staged: false,
        untracked: false,
        ahead: 0,
        behind: 0,
    };

    for line in out.split('\n') {
        if line.starts_with("# branch.ab ") {
            if let Some((a, b)) = parse_ahead_behind(line) {
                info.ahead = a;
                info.behind = b;
            }
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            let xy: Vec<char> = line.chars().skip(2).take(2).collect();
            if xy.len() == 2 {
                if xy[0] != '.' && xy[0] != '?' {
                    info.staged = true;
                }
                if xy[1] != '.' && xy[1] != '?' {
                    info.dirty = true;
                }
            }
        } else if line.starts_with("? ") {
            info.untracked = true;
        }
    }

    Some(info)
}

// --- What the user can set --------------------------------------------------

/// The prompt when `FSH_PROMPT` is not set.
const DEFAULT_FORMAT: &str = "fsh/{folder}{git}{time}{status}{arrow}";

/// Parts of the prompt that have a colour of their own, with the colour each
/// has when `FSH_COLORS` does not name it. An empty code is no colour.
const PARTS: [(&str, &str); 8] = [
    ("text", ""),
    ("folder", "34"),
    ("user", "32"),
    ("host", "32"),
    ("clock", "90"),
    ("branch", "35"),
    ("time", "33"),
    ("arrow", ""),
];

/// The SGR code for a colour as the user writes it: a name or `#RRGGBB`.
fn color_code(name: &str) -> Option<String> {
    let code = match name.to_lowercase().as_str() {
        "black" => "30",
        "red" => "31",
        "green" => "32",
        "yellow" => "33",
        "blue" => "34",
        "magenta" | "purple" => "35",
        "cyan" => "36",
        "white" => "37",
        "gray" | "grey" => "90",
        "bright-red" => "91",
        "bright-green" => "92",
        "bright-yellow" => "93",
        "bright-blue" => "94",
        "bright-magenta" => "95",
        "bright-cyan" => "96",
        "bright-white" => "97",
        "none" | "default" => "",
        hex => {
            let digits = hex.strip_prefix('#')?;
            if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            return Some(crate::tui::hex_code(hex));
        }
    };
    Some(code.to_string())
}

/// Reads `FSH_COLORS`: `folder=cyan branch=#FF8800`, split by spaces or
/// commas. A part or a colour that is not known is skipped.
fn parse_colors(setting: &str) -> HashMap<String, String> {
    let mut colors = HashMap::new();
    for pair in setting.split([' ', ',', '\t']) {
        let Some((part, color)) = pair.split_once('=') else {
            continue;
        };
        if let (true, Some(code)) = (PARTS.iter().any(|(p, _)| *p == part), color_code(color)) {
            colors.insert(part.to_string(), code);
        }
    }
    colors
}

/// Colours of the prompt parts, as set now.
struct Colors(HashMap<String, String>);

impl Colors {
    fn current() -> Colors {
        Colors(parse_colors(&std::env::var("FSH_COLORS").unwrap_or_default()))
    }

    fn paint(&self, part: &str, s: &str) -> String {
        let default = PARTS.iter().find(|(p, _)| *p == part).map_or("", |(_, code)| code);
        let code = self.0.get(part).map_or(default, |c| c.as_str());
        if code.is_empty() || s.is_empty() {
            s.to_string()
        } else {
            colored(code, s)
        }
    }
}

fn format_git(info: &GitInfo, colors: &Colors) -> String {
    let mut s = gray("(") + &colors.paint("branch", &info.branch);

    let mut indicators = String::new();
    if info.staged {
        indicators.push_str(&green("●"));
    }
    if info.dirty {
        indicators.push_str(&yellow("✚"));
    }
    if info.untracked {
        indicators.push_str(&red("…"));
    }
    if !indicators.is_empty() {
        s.push(' ');
        s.push_str(&indicators);
    }

    if info.ahead > 0 {
        s.push(' ');
        s.push_str(&cyan(&format!("↑{}", info.ahead)));
    }
    if info.behind > 0 {
        s.push(' ');
        s.push_str(&red(&format!("↓{}", info.behind)));
    }

    s.push_str(&gray(")"));
    s
}

/// `12s`, `1m 4s`, `2h 3m`.
fn format_duration(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        format!("{}s", secs)
    } else if secs < 3600 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{}h {}m", secs / 3600, secs % 3600 / 60)
    }
}

/// What the placeholders of the prompt stand for at this moment.
struct Parts {
    folder: String,
    path: String,
    user: String,
    host: String,
    clock: String,
    /// The git segment, coloured, empty outside a repository.
    git: String,
    last_exit: i32,
    took: Duration,
}

/// Fills in a prompt format. `{folder}`, `{path}`, `{user}`, `{host}` and
/// `{clock}` are always there. `{git}`, `{time}` and `{status}` are there
/// only when they have something to say, and then bring a space in front.
/// `{arrow}` is ` > `, red after a failed command. `\n` starts a new line.
/// Anything else is kept as it is written.
fn render(format: &str, parts: &Parts, colors: &Colors) -> String {
    let failed = parts.last_exit != 0;
    let mut out = String::new();
    let mut text = String::new();
    let mut rest = format;
    while !rest.is_empty() {
        let known = rest.strip_prefix('{').and_then(|r| r.split_once('}')).and_then(|(name, after)| {
            let piece = match name {
                "folder" => colors.paint("folder", &parts.folder),
                "path" => colors.paint("folder", &parts.path),
                "user" => colors.paint("user", &parts.user),
                "host" => colors.paint("host", &parts.host),
                "clock" => colors.paint("clock", &parts.clock),
                "git" if parts.git.is_empty() => String::new(),
                "git" => format!(" {}", parts.git),
                "time" if parts.took >= SLOW_COMMAND => format!(" {}", colors.paint("time", &format_duration(parts.took))),
                "time" => String::new(),
                "status" if failed && !BY_HAND.contains(&parts.last_exit) => {
                    format!(" {}", red(&format!("✗ {}", parts.last_exit)))
                }
                "status" => String::new(),
                "arrow" if failed => red(" > "),
                "arrow" => colors.paint("arrow", " > "),
                _ => return None,
            };
            Some((piece, after))
        });
        match known {
            Some((piece, after)) => {
                out.push_str(&colors.paint("text", &text));
                text.clear();
                out.push_str(&piece);
                rest = after;
            }
            None => {
                if let Some(after) = rest.strip_prefix("\\n") {
                    out.push_str(&colors.paint("text", &text));
                    text.clear();
                    out.push('\n');
                    rest = after;
                } else {
                    let c = rest.chars().next().unwrap_or(' ');
                    text.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
        }
    }
    out.push_str(&colors.paint("text", &text));
    out
}

/// The prompt, by default `fsh/<folder> (git) 12s ✗ 1 > `: the time only
/// after a slow command, the status and a red arrow only after a failed one.
/// `FSH_PROMPT` gives another format and `FSH_COLORS` other colours; both
/// are read each time, so a change shows on the next prompt.
pub fn build(last_exit: i32, took: Duration) -> String {
    let colors = Colors::current();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let folder = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string());

    let git = match find_git_root(&cwd) {
        Some(root) => match git_info_within(&root, GIT_WAIT) {
            Some(info) => format_git(&info, &colors),
            // Not known yet: the branch is a file read away, the rest is not.
            None => format!("{}{}{}", gray("("), colors.paint("branch", &read_branch(&root)), gray(" ?)")),
        },
        None => String::new(),
    };

    let format = match std::env::var("FSH_PROMPT") {
        Ok(set) if !set.trim().is_empty() => set,
        _ => DEFAULT_FORMAT.to_string(),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let parts = Parts {
        folder,
        path: crate::util::homify(&cwd.to_string_lossy()),
        user: std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_default(),
        host: std::fs::read_to_string("/proc/sys/kernel/hostname").map(|h| h.trim().to_string()).unwrap_or_default(),
        clock: crate::util::clock_hm(now),
        git,
        last_exit,
        took,
    };
    render(&format, &parts, &colors)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(last_exit: i32, secs: u64) -> Parts {
        Parts {
            folder: "shell".to_string(),
            path: "~/projects/shell".to_string(),
            user: "me".to_string(),
            host: "box".to_string(),
            clock: "14:05".to_string(),
            git: "(main)".to_string(),
            last_exit,
            took: Duration::from_millis(secs * 1000 + 900),
        }
    }

    fn shown(format: &str, last_exit: i32, secs: u64) -> String {
        crate::term::strip_ansi(&render(format, &parts(last_exit, secs), &Colors(HashMap::new())))
    }

    #[test]
    fn shows_time_and_status_only_when_they_matter() {
        assert_eq!(shown(DEFAULT_FORMAT, 0, 1), "fsh/shell (main) > ");
        assert_eq!(shown(DEFAULT_FORMAT, 0, 12), "fsh/shell (main) 12s > ");
        assert_eq!(shown(DEFAULT_FORMAT, 127, 0), "fsh/shell (main) ✗ 127 > ");
        assert_eq!(shown(DEFAULT_FORMAT, 1, 64), "fsh/shell (main) 1m 4s ✗ 1 > ");
        assert_eq!(format_duration(Duration::from_secs(7380)), "2h 3m");
        // Ctrl+C and Ctrl+Z are not failures.
        assert_eq!(shown("{time}{status}", 130, 0), "");
        assert_eq!(shown("{time}{status}", 148, 3), " 3s");
    }

    #[test]
    fn fills_in_a_format_of_the_user() {
        assert_eq!(shown("{user}@{host} {path}{git} $ ", 0, 0), "me@box ~/projects/shell (main) $ ");
        assert_eq!(shown("[{clock}] {folder}\\n>> ", 0, 0), "[14:05] shell\n>> ");
        // What is not a placeholder stays as written.
        assert_eq!(shown("{nope} {folder} { } }{", 0, 0), "{nope} shell { } }{");
        let mut outside = parts(0, 0);
        outside.git = String::new();
        assert_eq!(render("{folder}{git}|", &outside, &Colors(HashMap::new())).ends_with("|"), true);
    }

    #[test]
    fn reads_colours() {
        let colors = parse_colors("folder=cyan,branch=#FF8000 text=Gray nope=red user=nocolour arrow=none");
        assert_eq!(colors.get("folder").map(String::as_str), Some("36"));
        assert_eq!(colors.get("branch").map(String::as_str), Some("38;2;255;128;0"));
        assert_eq!(colors.get("text").map(String::as_str), Some("90"));
        assert_eq!(colors.get("arrow").map(String::as_str), Some(""));
        assert!(!colors.contains_key("nope") && !colors.contains_key("user"));
        assert_eq!(color_code("#12345"), None);
    }

    #[test]
    fn ahead_behind() {
        assert_eq!(parse_ahead_behind("# branch.ab +3 -1"), Some((3, 1)));
        assert_eq!(parse_ahead_behind("# branch.ab"), None);
    }
}
