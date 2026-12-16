//! File-name wildcards: `*`, `?` and `[...]`.
//!
//! As in bash, a pattern that matches nothing is passed on as typed, names
//! starting with a dot only match a pattern that starts with a dot, and `*`
//! never crosses a `/`.

use crate::util::locale_cmp;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pat {
    /// An ordinary character, or a wildcard that was quoted.
    Char(char),
    /// `*`
    Star,
    /// `?`
    Any,
    /// An unquoted `[`, which starts a character class if a `]` follows.
    Open,
}

impl Pat {
    fn as_char(self) -> char {
        match self {
            Pat::Char(c) => c,
            Pat::Star => '*',
            Pat::Any => '?',
            Pat::Open => '[',
        }
    }
}

/// The pattern as plain text, for when it matches nothing.
pub fn text(pattern: &[Pat]) -> String {
    pattern.iter().map(|p| p.as_char()).collect()
}

struct Class {
    negate: bool,
    ranges: Vec<(char, char)>,
    /// Index of the token after the closing `]`.
    end: usize,
}

/// Reads the character class whose `[` is at `pat[open]`. None when it is
/// never closed, in which case the `[` is an ordinary character.
fn parse_class(pat: &[Pat], open: usize) -> Option<Class> {
    let mut i = open + 1;
    let negate = matches!(pat.get(i).map(|p| p.as_char()), Some('!') | Some('^'));
    if negate {
        i += 1;
    }
    let first = i;
    let mut ranges = Vec::new();
    while i < pat.len() {
        let c = pat[i].as_char();
        // A `]` right after the opening is a member, not the end.
        if c == ']' && i > first {
            return Some(Class { negate, ranges, end: i + 1 });
        }
        let is_range = pat.get(i + 1).map(|p| p.as_char()) == Some('-')
            && pat.get(i + 2).map(|p| p.as_char()).is_some_and(|hi| hi != ']');
        if is_range {
            ranges.push((c, pat[i + 2].as_char()));
            i += 3;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    None
}

fn has_wildcard(pat: &[Pat]) -> bool {
    pat.iter()
        .enumerate()
        .any(|(i, p)| match p {
            Pat::Star | Pat::Any => true,
            Pat::Open => parse_class(pat, i).is_some(),
            Pat::Char(_) => false,
        })
}

/// True when the whole of `name` matches `pat`.
fn matches(pat: &[Pat], name: &[char]) -> bool {
    let Some(first) = pat.first() else {
        return name.is_empty();
    };
    match first {
        Pat::Star => (0..=name.len()).any(|skip| matches(&pat[1..], &name[skip..])),
        Pat::Any => !name.is_empty() && matches(&pat[1..], &name[1..]),
        Pat::Open => match parse_class(pat, 0) {
            Some(class) => {
                let Some(&c) = name.first() else {
                    return false;
                };
                let inside = class.ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi);
                inside != class.negate && matches(&pat[class.end..], &name[1..])
            }
            None => name.first() == Some(&'[') && matches(&pat[1..], &name[1..]),
        },
        Pat::Char(c) => name.first() == Some(c) && matches(&pat[1..], &name[1..]),
    }
}

fn join(base: &str, name: &str) -> String {
    if base.is_empty() || base.ends_with('/') {
        format!("{}{}", base, name)
    } else {
        format!("{}/{}", base, name)
    }
}

/// The names in `dir` that match one path component, in listing order.
fn matching_names(dir: &str, component: &[Pat]) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(if dir.is_empty() { "." } else { dir }) else {
        return Vec::new();
    };
    let wants_hidden = component.first() == Some(&Pat::Char('.'));
    let mut names: Vec<String> = read
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| wants_hidden || !name.starts_with('.'))
        .filter(|name| matches(component, &name.chars().collect::<Vec<char>>()))
        .collect();
    names.sort_by(|a, b| locale_cmp(a, b));
    names
}

/// The existing paths that match `pattern`, in listing order. Empty when the
/// pattern has no wildcard or matches nothing.
pub fn expand(pattern: &[Pat]) -> Vec<String> {
    if !has_wildcard(pattern) {
        return Vec::new();
    }
    let mut components: Vec<&[Pat]> = pattern.split(|p| *p == Pat::Char('/')).collect();
    let mut paths = vec![String::new()];
    if components.first().is_some_and(|c| c.is_empty()) {
        // A leading slash: start at the root.
        paths = vec!["/".to_string()];
        components.remove(0);
    }
    // A trailing slash keeps only directories.
    let dirs_only = components.last().is_some_and(|c| c.is_empty());
    components.retain(|c| !c.is_empty());

    for component in components {
        let mut next = Vec::new();
        for base in &paths {
            if has_wildcard(component) {
                next.extend(matching_names(base, component).iter().map(|name| join(base, name)));
            } else {
                next.push(join(base, &text(component)));
            }
        }
        paths = next;
    }

    paths
        .into_iter()
        .filter(|path| match std::fs::metadata(path) {
            Ok(meta) => !dirs_only || meta.is_dir(),
            // A dangling link still has a name to match.
            Err(_) => !dirs_only && std::fs::symlink_metadata(path).is_ok(),
        })
        .map(|path| if dirs_only { format!("{}/", path) } else { path })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a pattern the way the shell does: every `*`, `?` and `[` in
    /// `s` is an unquoted wildcard.
    fn pat(s: &str) -> Vec<Pat> {
        s.chars()
            .map(|c| match c {
                '*' => Pat::Star,
                '?' => Pat::Any,
                '[' => Pat::Open,
                c => Pat::Char(c),
            })
            .collect()
    }

    fn is_match(pattern: &str, name: &str) -> bool {
        matches(&pat(pattern), &name.chars().collect::<Vec<char>>())
    }

    #[test]
    fn matching() {
        assert!(is_match("*.rs", "main.rs"));
        assert!(!is_match("*.rs", "main.rc"));
        assert!(is_match("a*b*c", "aXXbYYc"));
        assert!(is_match("?.txt", "a.txt"));
        assert!(!is_match("?.txt", "ab.txt"));
        assert!(is_match("*", ""));
        assert!(is_match("[abc]x", "bx"));
        assert!(!is_match("[abc]x", "dx"));
        assert!(is_match("[a-c0-9]", "7"));
        assert!(is_match("[!a-c]", "z"));
        assert!(!is_match("[!a-c]", "b"));
        assert!(is_match("[]]", "]"));
        // An unclosed bracket is an ordinary character.
        assert!(is_match("[x", "[x"));
        assert!(!has_wildcard(&pat("[x")));
        assert!(has_wildcard(&pat("[x]")));
    }

    #[test]
    fn expansion() {
        let root = std::env::temp_dir().join(format!("fsh-glob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        for name in ["b.txt", "a.txt", "c.md", ".hidden.txt", "src/main.rs", "src/lib.rs", "src/deep/x.rs"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        let r = root.to_string_lossy().into_owned();
        let found = |p: &str| -> Vec<String> {
            expand(&pat(&format!("{}/{}", r, p)))
                .into_iter()
                .map(|path| path[r.len() + 1..].to_string())
                .collect()
        };

        assert_eq!(found("*.txt"), vec!["a.txt", "b.txt"]);
        assert_eq!(found(".*.txt"), vec![".hidden.txt"]);
        assert_eq!(found("src/*.rs"), vec!["src/lib.rs", "src/main.rs"]);
        assert_eq!(found("*/*.rs"), vec!["src/lib.rs", "src/main.rs"]);
        assert_eq!(found("*/"), vec!["docs/", "src/"]);
        assert_eq!(found("?.md"), vec!["c.md"]);
        assert_eq!(found("[ab].txt"), vec!["a.txt", "b.txt"]);
        assert!(found("*.zip").is_empty());
        // No wildcard: nothing to expand, even when the file exists.
        assert!(found("a.txt").is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }
}
