//! Prompt text and its git segment (port of `getPrompt` in main.ts and the
//! prompt half of git.ts).

use crate::term::{blue, cyan, gray, green, magenta, red, yellow};
use crate::util::run_capture;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

pub fn git_info(cwd: &Path) -> Option<GitInfo> {
    let root = find_git_root(cwd)?;
    let branch = read_branch(&root);

    let out = run_capture(
        "git",
        &["status", "--porcelain=v2", "--branch"],
        Some(&root),
        &[],
        Duration::from_secs(2),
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

/// `fsh/<folder> (git) > `, with a red arrow after a failed command.
pub fn build(last_exit: i32) -> String {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let folder = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string());

    let git = match git_info(&cwd) {
        Some(info) => format!(" {}", format_git(&info)),
        None => String::new(),
    };
    let arrow = if last_exit != 0 {
        red(" > ")
    } else {
        " > ".to_string()
    };

    format!("fsh/{}{}{}", blue(&folder), git, arrow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ahead_behind() {
        assert_eq!(parse_ahead_behind("# branch.ab +3 -1"), Some((3, 1)));
        assert_eq!(parse_ahead_behind("# branch.ab"), None);
    }
}
