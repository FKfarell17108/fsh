//! Tab-completion candidates (port of the non-TUI half of completion.ts).

use crate::exec_cache;
use crate::shell::{home_dir, Shell};
use std::cmp::Ordering;
use std::path::PathBuf;

const BUILTINS: &[&str] = &[
    "exit", "echo", "type", "pwd", "cd", "ls", "dir", "alias", "unalias", "clear", "history",
    "trash", "fsh", "fshrc", "neofetch", "bookmarks", "search", "helps", "source",
];

/// Returns the candidates for the word being completed, and that word.
pub fn get_candidates(line: &str, sh: &Shell) -> (Vec<String>, String) {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let ends_with_space = line.ends_with(' ');
    let is_first_word = tokens.is_empty() || (tokens.len() == 1 && !ends_with_space);

    if is_first_word {
        let partial = tokens.first().copied().unwrap_or("").to_string();
        return (command_candidates(&partial, sh), partial);
    }

    let partial = if ends_with_space {
        String::new()
    } else {
        tokens[tokens.len() - 1].to_string()
    };

    let fixed: Option<&[&str]> = match tokens[0] {
        "fshrc" => Some(&["init", "reload", "path", "version"]),
        "neofetch" => Some(&["on", "off", "preview"]),
        "fsh" => Some(&[]),
        "source" => Some(&["~/.fshrc"]),
        _ => None,
    };
    if let Some(options) = fixed {
        let candidates = options
            .iter()
            .filter(|s| s.starts_with(&partial))
            .map(|s| s.to_string())
            .collect();
        return (candidates, partial);
    }

    (file_candidates(&partial), partial)
}

fn command_candidates(partial: &str, sh: &Shell) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for b in BUILTINS {
        if b.starts_with(partial) && seen.insert(b.to_string()) {
            candidates.push(b.to_string());
        }
    }
    for (name, _) in &sh.aliases {
        if name.starts_with(partial) && seen.insert(name.clone()) {
            candidates.push(name.clone());
        }
    }
    if let Some(names) = exec_cache::names_with_prefix(partial) {
        for name in names {
            if seen.insert(name.clone()) {
                candidates.push(name);
            }
        }
    } else {
        // The background scan has not finished yet: look on PATH directly.
        let path = std::env::var("PATH").unwrap_or_default();
        for dir in path.split(':') {
            let entries = match std::fs::read_dir(dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with(partial) || seen.contains(&name) {
                    continue;
                }
                if exec_cache::is_executable(&entry.path()) {
                    seen.insert(name.clone());
                    candidates.push(name);
                }
            }
        }
    }

    candidates.sort();
    candidates
}

fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn file_candidates(partial: &str) -> Vec<String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let dir: PathBuf;
    let prefix: String;
    // Text to put back in front of each matched name.
    let head: String;

    if partial.is_empty() || partial == "." {
        dir = cwd;
        prefix = String::new();
        head = String::new();
    } else if let Some(rest) = partial.strip_prefix("~/") {
        let home = PathBuf::from(home_dir());
        match rest.rfind('/') {
            Some(ls) => {
                dir = home.join(&rest[..ls]);
                prefix = rest[ls + 1..].to_string();
                head = format!("~/{}", &rest[..ls + 1]);
            }
            None => {
                dir = home;
                prefix = rest.to_string();
                head = "~/".to_string();
            }
        }
    } else if let Some(ls) = partial.rfind('/') {
        let base = &partial[..ls];
        dir = if base.is_empty() {
            PathBuf::from("/")
        } else {
            cwd.join(base)
        };
        prefix = partial[ls + 1..].to_string();
        head = partial[..ls + 1].to_string();
    } else {
        dir = cwd;
        prefix = partial.to_string();
        head = String::new();
    }

    let mut found: Vec<(String, bool)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) {
                continue;
            }
            // Follows symlinks, so a link to a directory completes with "/".
            let is_dir = std::fs::metadata(entry.path())
                .map(|m| m.is_dir())
                .unwrap_or(false);
            found.push((name, is_dir));
        }
    }

    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| compare_names(&a.0, &b.0)));

    found
        .into_iter()
        .map(|(name, is_dir)| format!("{}{}{}", head, name, if is_dir { "/" } else { "" }))
        .collect()
}

pub fn common_prefix(strs: &[String]) -> String {
    let mut prefix: Vec<char> = match strs.first() {
        Some(s) => s.chars().collect(),
        None => return String::new(),
    };
    for s in &strs[1..] {
        let chars: Vec<char> = s.chars().collect();
        let shared = prefix
            .iter()
            .zip(chars.iter())
            .take_while(|(a, b)| a == b)
            .count();
        prefix.truncate(shared);
        if prefix.is_empty() {
            break;
        }
    }
    prefix.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_prefix_of_candidates() {
        let v = vec!["foobar".to_string(), "foobaz".to_string(), "foo".to_string()];
        assert_eq!(common_prefix(&v), "foo");
        assert_eq!(common_prefix(&[]), "");
    }

    #[test]
    fn subcommand_candidates() {
        let sh = Shell::new();
        let (c, p) = get_candidates("fshrc re", &sh);
        assert_eq!(c, vec!["reload".to_string()]);
        assert_eq!(p, "re");
        let (c, _) = get_candidates("source ", &sh);
        assert_eq!(c, vec!["~/.fshrc".to_string()]);
    }
}
