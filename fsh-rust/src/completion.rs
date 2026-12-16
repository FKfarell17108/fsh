//! Tab-completion candidates (port of the non-TUI half of completion.ts).

use crate::exec_cache;
use crate::shell::{home_dir, Shell};
use std::cmp::Ordering;
use std::path::PathBuf;

const BUILTINS: &[&str] = &[
    "exit", "echo", "type", "pwd", "cd", "ls", "dir", "alias", "unalias", "clear", "history",
    "trash", "fsh", "fshrc", "neofetch", "bookmarks", "search", "helps", "source",
    "export", "unset", "jobs", "fg", "bg", "exec", "command", "umask", "wait", "open", "copy",
    "clipboard", "z", "extract", "archive",
];

/// What Tab completion needs to know about the end of the line.
struct Context {
    /// Name of the command the last word belongs to, once it is complete.
    command: Option<String>,
    /// True when the last word is where a command name goes.
    is_command: bool,
    /// The last word as typed, quotes and backslashes included.
    raw: String,
    /// The last word with quotes and backslashes removed.
    partial: String,
}

/// Walks the line the way the parser does, far enough to find the word being
/// completed and the command it belongs to.
fn context(line: &str) -> Context {
    // Words of the current command that are complete.
    let mut words = 0;
    let mut command: Option<String> = None;
    let mut in_word = false;
    let mut raw_start = line.len();
    let mut text = String::new();
    // True when the word in progress is the target of a redirect.
    let mut is_target = false;
    let mut after_redirect = false;
    let mut prev = ' ';

    let mut chars = line.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let ends_word = matches!(c, ' ' | '\t' | '|' | ';' | '&' | '<' | '>');
        if ends_word && in_word {
            in_word = false;
            if !is_target {
                if words == 0 {
                    command = Some(text.clone());
                }
                words += 1;
            }
        }
        match c {
            ' ' | '\t' => {}
            '|' | ';' => {
                words = 0;
                command = None;
                after_redirect = false;
            }
            '&' => {
                // `>&2` and `&>file` are redirects, not the end of a command.
                let redirect = prev == '>' || chars.peek().map(|&(_, next)| next) == Some('>');
                if !redirect {
                    words = 0;
                    command = None;
                    after_redirect = false;
                }
            }
            '<' | '>' => after_redirect = true,
            _ => {
                if !in_word {
                    in_word = true;
                    raw_start = index;
                    text.clear();
                    is_target = after_redirect;
                    after_redirect = false;
                }
                match c {
                    '\\' => {
                        if let Some((_, next)) = chars.next() {
                            text.push(next);
                        }
                    }
                    '\'' => {
                        for (_, next) in chars.by_ref() {
                            if next == '\'' {
                                break;
                            }
                            text.push(next);
                        }
                    }
                    '"' => {
                        while let Some((_, next)) = chars.next() {
                            if next == '"' {
                                break;
                            }
                            let escaped = chars.peek().map(|&(_, e)| e);
                            if next == '\\' && matches!(escaped, Some('$' | '`' | '"' | '\\')) {
                                text.push(escaped.unwrap_or('\\'));
                                chars.next();
                            } else {
                                text.push(next);
                            }
                        }
                    }
                    _ => text.push(c),
                }
            }
        }
        prev = c;
    }

    if in_word {
        Context {
            command,
            is_command: words == 0 && !is_target,
            raw: line[raw_start..].to_string(),
            partial: text,
        }
    } else {
        Context {
            command,
            is_command: words == 0 && !after_redirect,
            raw: String::new(),
            partial: String::new(),
        }
    }
}

/// Writes a file name the way it has to be typed: with a backslash before
/// every character the shell would otherwise act on. A leading `~/` stays.
fn escape(path: &str) -> String {
    let (head, rest) = match path.strip_prefix("~/") {
        Some(rest) => ("~/", rest),
        None => ("", path),
    };
    let mut out = String::from(head);
    for c in rest.chars() {
        let special = matches!(
            c,
            ' ' | '\t' | '\'' | '"' | '\\' | '$' | '`' | '|' | '&' | ';' | '<' | '>' | '(' | ')'
                | '*' | '?' | '[' | '#'
        );
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Returns the candidates for the word being completed, and that word as it
/// was typed. Each candidate replaces the whole word.
///
/// Differences from the TypeScript version, all deliberate:
/// - The first word after `|`, `&&`, `||`, `;` and `&` completes as a command.
///   TS only treats the first word of the line that way.
/// - File names are completed with spaces and other special characters
///   escaped, and a word typed with quotes or backslashes is understood.
/// - A first word with a `/` in it (`./scr`) completes as a path.
pub fn get_candidates(line: &str, sh: &Shell) -> (Vec<String>, String) {
    let ctx = context(line);

    if ctx.is_command && !ctx.partial.contains('/') {
        // Nothing typed yet would list every program on PATH.
        let candidates = if ctx.partial.is_empty() && !line.trim().is_empty() {
            Vec::new()
        } else {
            command_candidates(&ctx.partial, sh)
        };
        return (candidates, ctx.raw);
    }

    let fixed: Option<&[&str]> = match ctx.command.as_deref() {
        Some("fshrc") => Some(&["init", "reload", "path", "version"]),
        Some("neofetch") => Some(&["on", "off", "preview"]),
        Some("fsh") => Some(&[]),
        Some("source") => Some(&["~/.fshrc"]),
        _ => None,
    };
    if let Some(options) = fixed {
        let candidates = options
            .iter()
            .filter(|s| s.starts_with(&ctx.partial))
            .map(|s| s.to_string())
            .collect();
        return (candidates, ctx.raw);
    }

    let candidates = file_candidates(&ctx.partial).iter().map(|c| escape(c)).collect();
    (candidates, ctx.raw)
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
            let is_dir = crate::preview::entry_is_dir(&entry);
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
    // Never stop between a backslash and the character it escapes.
    let backslashes = prefix.iter().rev().take_while(|&&c| c == '\\').count();
    if backslashes % 2 == 1 {
        prefix.pop();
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

    #[test]
    fn finds_the_word_and_its_command() {
        let c = context("git sta");
        assert_eq!((c.command.as_deref(), c.is_command, c.raw.as_str()), (Some("git"), false, "sta"));
        let c = context("ls | gr");
        assert_eq!((c.command.as_deref(), c.is_command, c.partial.as_str()), (None, true, "gr"));
        assert!(context("cd x && ").is_command);
        assert!(context("a; b & ").is_command);
        assert!(!context("echo x > ").is_command);
        assert!(!context("echo x 2>&1 ").is_command);
        assert!(!context("make &> lo").is_command);
        assert!(!context("echo 'a; b' ").is_command);
        assert_eq!(context("fshrc ").command.as_deref(), Some("fshrc"));
    }

    #[test]
    fn reads_quoted_and_escaped_words() {
        let c = context(r"cat My\ Fi");
        assert_eq!((c.raw.as_str(), c.partial.as_str()), (r"My\ Fi", "My Fi"));
        let c = context("cat \"My Fi");
        assert_eq!((c.raw.as_str(), c.partial.as_str()), ("\"My Fi", "My Fi"));
        let c = context("cat 'a b'/c");
        assert_eq!((c.raw.as_str(), c.partial.as_str()), ("'a b'/c", "a b/c"));
    }

    #[test]
    fn escapes_special_characters() {
        assert_eq!(escape("My File (1).txt"), r"My\ File\ \(1\).txt");
        assert_eq!(escape("~/a b/"), r"~/a\ b/");
        assert_eq!(escape("plain-name_1.rs"), "plain-name_1.rs");
    }

    #[test]
    fn prefix_does_not_end_inside_an_escape() {
        let v = vec![r"a\ b".to_string(), r"a\$c".to_string()];
        assert_eq!(common_prefix(&v), "a");
    }
}
