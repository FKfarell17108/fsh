//! Git information for the file browser (the browser half of git.ts): a
//! status per top-level entry of a directory, and the repository a directory
//! belongs to.

use crate::prompt::{find_git_root, read_branch};
use crate::util::run_capture;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FileStatus {
    Modified,
    Staged,
    Untracked,
    Added,
    Deleted,
    Renamed,
    Conflict,
}

impl FileStatus {
    /// Colour of an entry with this status, as `#RRGGBB`.
    pub fn color(self) -> &'static str {
        match self {
            FileStatus::Modified => "#FFD580",
            FileStatus::Staged | FileStatus::Added => "#AEDD87",
            FileStatus::Untracked => "#FF9E64",
            FileStatus::Deleted => "#FF7B8A",
            FileStatus::Renamed => "#70D4FF",
            FileStatus::Conflict => "#FF5370",
        }
    }
}

fn classify(x: char, y: char) -> FileStatus {
    if x == '?' && y == '?' {
        FileStatus::Untracked
    } else if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
        FileStatus::Conflict
    } else if x == 'R' {
        FileStatus::Renamed
    } else if x != ' ' && x != '.' && y == ' ' {
        FileStatus::Staged
    } else if x == 'A' && y != ' ' {
        FileStatus::Added
    } else if x == 'D' || y == 'D' {
        FileStatus::Deleted
    } else if y != ' ' && y != '.' {
        FileStatus::Modified
    } else {
        FileStatus::Staged
    }
}

/// Reads `git status --porcelain -z` output. `prefix` is the path of the
/// listed directory inside the repository ("" for the root, else "sub/dir/").
fn parse_statuses(out: &str, prefix: &str) -> HashMap<String, FileStatus> {
    let mut statuses: HashMap<String, FileStatus> = HashMap::new();
    let mut parts = out.split('\0');
    while let Some(entry) = parts.next() {
        let mut chars = entry.chars();
        let (Some(x), Some(y), Some(' ')) = (chars.next(), chars.next(), chars.next()) else {
            continue;
        };
        let file = chars.as_str();
        // A rename or copy is followed by the path it came from.
        if x == 'R' || x == 'C' {
            parts.next();
        }
        let Some(rel) = file.strip_prefix(prefix) else {
            continue;
        };
        let top = rel.split('/').next().unwrap_or("");
        if top.is_empty() {
            continue;
        }

        let status = classify(x, y);
        match statuses.get(top) {
            None => {
                statuses.insert(top.to_string(), status);
            }
            Some(&existing) => {
                if status == FileStatus::Conflict
                    || (status == FileStatus::Staged && existing != FileStatus::Conflict)
                {
                    statuses.insert(top.to_string(), status);
                }
            }
        }
    }
    statuses
}

/// Git status of each entry directly inside `dir`. A directory takes the
/// status of what it contains. Empty outside a repository.
pub fn file_statuses(dir: &str) -> HashMap<String, FileStatus> {
    let Some(root) = find_git_root(Path::new(dir)) else {
        return HashMap::new();
    };
    let Ok(rel) = Path::new(dir).strip_prefix(&root) else {
        return HashMap::new();
    };
    let mut prefix = rel.to_string_lossy().into_owned();
    if !prefix.is_empty() {
        prefix.push('/');
    }
    match run_capture(
        "git",
        &["status", "--porcelain", "-u", "-z"],
        Some(&root),
        &[],
        Duration::from_secs(2),
    ) {
        Some(out) => parse_statuses(&out, &prefix),
        None => HashMap::new(),
    }
}

pub struct DirStatus {
    pub repo_name: String,
    pub branch: String,
}

/// The repository `dir` is in, if any.
pub fn dir_status(dir: &str) -> Option<DirStatus> {
    let root = find_git_root(Path::new(dir))?;
    Some(DirStatus {
        repo_name: root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        branch: read_branch(&root),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_roll_up_to_the_top_level_entry() {
        let out = " M src/main.rs\0?? notes.txt\0A  src/new.rs\0R  docs/b.md\0docs/a.md\0UU clash.txt\0";
        let st = parse_statuses(out, "");
        assert_eq!(st.get("src"), Some(&FileStatus::Staged));
        assert_eq!(st.get("notes.txt"), Some(&FileStatus::Untracked));
        assert_eq!(st.get("docs"), Some(&FileStatus::Renamed));
        assert_eq!(st.get("clash.txt"), Some(&FileStatus::Conflict));
        assert_eq!(st.len(), 4);
    }

    #[test]
    fn only_entries_below_the_listed_directory_count() {
        let out = " M src/main.rs\0 M src/ui/view.rs\0?? other/file\0";
        let st = parse_statuses(out, "src/");
        assert_eq!(st.get("main.rs"), Some(&FileStatus::Modified));
        assert_eq!(st.get("ui"), Some(&FileStatus::Modified));
        assert_eq!(st.len(), 2);
    }
}
