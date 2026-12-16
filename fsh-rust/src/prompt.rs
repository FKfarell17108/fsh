//! Prompt text and its git segment (port of `getPrompt` in main.ts and the
//! prompt half of git.ts).
//!
//! Unlike the original, the prompt never waits long for git: `git status`
//! runs on its own thread and the prompt gives it `GIT_WAIT`. A repository
//! that answers later (a big one, or one on a Windows drive) is shown with
//! what was last known about it, and the answer is used by the next prompt.

use crate::term::{blue, cyan, gray, green, magenta, red, yellow};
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

pub fn format_git(info: &GitInfo) -> String {
    let mut s = gray("(") + &magenta(&info.branch);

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

/// The part between the git segment and the arrow: how long the last
/// command took when that was long, and its exit status when it failed.
fn format_result(last_exit: i32, took: Duration) -> String {
    let mut s = String::new();
    if took >= SLOW_COMMAND {
        s.push(' ');
        s.push_str(&yellow(&format_duration(took)));
    }
    if last_exit != 0 && !BY_HAND.contains(&last_exit) {
        s.push(' ');
        s.push_str(&red(&format!("✗ {}", last_exit)));
    }
    s
}

/// `fsh/<folder> (git) 12s ✗ 1 > `: the time only after a slow command, the
/// status and a red arrow only after a failed one.
pub fn build(last_exit: i32, took: Duration) -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let folder = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string());

    let git = match find_git_root(&cwd) {
        Some(root) => match git_info_within(&root, GIT_WAIT) {
            Some(info) => format!(" {}", format_git(&info)),
            // Not known yet: the branch is a file read away, the rest is not.
            None => format!(" {}{}{}", gray("("), magenta(&read_branch(&root)), gray(" ?)")),
        },
        None => String::new(),
    };
    let arrow = if last_exit != 0 {
        red(" > ")
    } else {
        " > ".to_string()
    };

    format!("fsh/{}{}{}{}", blue(&folder), git, format_result(last_exit, took), arrow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_time_and_status_only_when_they_matter() {
        let plain = |s: String| crate::term::strip_ansi(&s);
        assert_eq!(plain(format_result(0, Duration::from_millis(1900))), "");
        assert_eq!(plain(format_result(0, Duration::from_secs(12))), " 12s");
        assert_eq!(plain(format_result(127, Duration::ZERO)), " ✗ 127");
        assert_eq!(plain(format_result(1, Duration::from_secs(64))), " 1m 4s ✗ 1");
        assert_eq!(format_duration(Duration::from_secs(7380)), "2h 3m");
        // Ctrl+C and Ctrl+Z are not failures.
        assert_eq!(plain(format_result(130, Duration::ZERO)), "");
        assert_eq!(plain(format_result(148, Duration::from_secs(3))), " 3s");
    }

    #[test]
    fn ahead_behind() {
        assert_eq!(parse_ahead_behind("# branch.ab +3 -1"), Some((3, 1)));
        assert_eq!(parse_ahead_behind("# branch.ab"), None);
    }
}
