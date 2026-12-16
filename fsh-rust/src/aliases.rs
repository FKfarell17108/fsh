//! Alias table and line-level alias expansion (port of aliases.ts).
//!
//! Deliberate difference from the TypeScript version: an alias is expanded
//! wherever a command starts, so also after `|`, `&&`, `||`, `;` and `&`
//! (`cd x && ll`). TS only looks at the first word of the line.

pub fn set(aliases: &mut Vec<(String, String)>, name: &str, value: &str) {
    if let Some(entry) = aliases.iter_mut().find(|(n, _)| n == name) {
        entry.1 = value.to_string();
    } else {
        aliases.push((name.to_string(), value.to_string()));
    }
}

pub fn remove(aliases: &mut Vec<(String, String)>, name: &str) -> bool {
    let before = aliases.len();
    aliases.retain(|(n, _)| n != name);
    aliases.len() != before
}

pub fn get<'a>(aliases: &'a [(String, String)], name: &str) -> Option<&'a str> {
    aliases
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, v)| v.as_str())
}

/// Replaces every command name that is an alias with its value. The value is
/// expanded in turn, but a name is never expanded inside its own value, so
/// `alias ls='ls --color'` is safe.
pub fn expand(input: &str, aliases: &[(String, String)]) -> String {
    if aliases.is_empty() {
        return input.to_string();
    }
    expand_with(input, aliases, &mut Vec::new())
}

fn is_name_char(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

/// True for `NAME=...`, which may come before the command name.
fn is_assignment(word: &[char]) -> bool {
    match word.iter().position(|&c| c == '=') {
        Some(eq) if eq > 0 => {
            !word[0].is_ascii_digit() && word[..eq].iter().all(|&c| is_name_char(c))
        }
        _ => false,
    }
}

/// Index just past the quoted text, backtick text or `$(...)` that starts at
/// `chars[i]`, or past the single character there.
fn skip_unit(chars: &[char], i: usize) -> usize {
    let n = chars.len();
    match chars[i] {
        '\\' => (i + 2).min(n),
        '\'' => {
            let mut j = i + 1;
            while j < n && chars[j] != '\'' {
                j += 1;
            }
            (j + 1).min(n)
        }
        quote @ ('"' | '`') => {
            let mut j = i + 1;
            while j < n && chars[j] != quote {
                if chars[j] == '\\' {
                    j += 1;
                }
                j += 1;
            }
            (j + 1).min(n)
        }
        '$' if chars.get(i + 1) == Some(&'(') => {
            let mut depth = 0;
            let mut j = i + 1;
            while j < n {
                match chars[j] {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            return j + 1;
                        }
                    }
                    '\\' | '\'' | '"' | '`' => {
                        j = skip_unit(chars, j);
                        continue;
                    }
                    _ => {}
                }
                j += 1;
            }
            n
        }
        _ => i + 1,
    }
}

/// Index just past the shell word that starts at `chars[i]`.
fn word_end(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && !matches!(chars[i], ' ' | '\t' | '|' | '&' | ';' | '<' | '>') {
        i = skip_unit(chars, i);
    }
    i
}

fn expand_with(input: &str, aliases: &[(String, String)], active: &mut Vec<String>) -> String {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut out = String::new();
    let mut i = 0;
    // True where the next word is a command name.
    let mut at_command = true;

    while i < n {
        let c = chars[i];

        if c == ' ' || c == '\t' {
            out.push(c);
            i += 1;
            continue;
        }
        // A comment runs to the end of the line.
        if c == '#' && (i == 0 || matches!(chars[i - 1], ' ' | '\t' | ';' | '|' | '&')) {
            out.extend(&chars[i..]);
            break;
        }

        if at_command && !matches!(c, '|' | '&' | ';' | '<' | '>') {
            let end = word_end(&chars, i);
            let word = &chars[i..end];
            if is_assignment(word) {
                // `NAME=value cmd`: the command name comes after it.
                out.extend(word);
                i = end;
                continue;
            }
            at_command = false;
            let name: String = word.iter().collect();
            if let Some(value) = get(aliases, &name).filter(|_| !active.contains(&name)) {
                active.push(name);
                let expanded = expand_with(value, aliases, active);
                active.pop();
                // `alias x='cd y &&'`: the word after it is a command too.
                at_command = expanded.trim_end().ends_with(['|', '&', ';']);
                out.push_str(&expanded);
                i = end;
            }
            continue;
        }

        match c {
            '|' | ';' => {
                at_command = true;
                out.push(c);
                i += 1;
            }
            '&' => {
                // `>&2` and `&>file` are redirects, not the end of a command.
                let redirect = (i > 0 && chars[i - 1] == '>') || chars.get(i + 1) == Some(&'>');
                at_command = !redirect;
                out.push(c);
                i += 1;
            }
            _ => {
                let end = skip_unit(&chars, i);
                out.extend(&chars[i..end]);
                i = end;
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut a = Vec::new();
        for (name, value) in pairs {
            set(&mut a, name, value);
        }
        a
    }

    #[test]
    fn expands_command_names_only() {
        let a = table(&[("ll", "ls -la")]);
        assert_eq!(expand("ll /tmp", &a), "ls -la /tmp");
        assert_eq!(expand("echo ll", &a), "echo ll");
        assert_eq!(expand("  ll", &a), "  ls -la");
    }

    #[test]
    fn stops_on_self_reference() {
        let a = table(&[("ls", "ls --color"), ("a", "b"), ("b", "a x")]);
        assert_eq!(expand("ls x", &a), "ls --color x");
        assert_eq!(expand("a", &a), "a x");
    }

    #[test]
    fn expands_after_operators() {
        let a = table(&[("ll", "ls -la"), ("gs", "git status")]);
        assert_eq!(expand("cd x && ll", &a), "cd x && ls -la");
        assert_eq!(expand("gs | ll; gs||ll & ll", &a), "git status | ls -la; git status||ls -la & ls -la");
        assert_eq!(expand("FOO=1 ll", &a), "FOO=1 ls -la");
        assert_eq!(expand("echo a >&2 ll", &a), "echo a >&2 ll");
        assert_eq!(expand("echo a &> ll", &a), "echo a &> ll");
    }

    #[test]
    fn leaves_quotes_and_comments_alone() {
        let a = table(&[("ll", "ls -la")]);
        assert_eq!(expand("echo 'a; ll' \"b | ll\" \\; ll", &a), "echo 'a; ll' \"b | ll\" \\; ll");
        assert_eq!(expand("echo $(ll; ll) `ll`", &a), "echo $(ll; ll) `ll`");
        assert_eq!(expand("'ll' x; \\ll", &a), "'ll' x; \\ll");
        assert_eq!(expand("echo a # ; ll", &a), "echo a # ; ll");
        assert_eq!(expand("# ll", &a), "# ll");
    }

    #[test]
    fn alias_value_may_chain_commands() {
        let a = table(&[("up", "cd .. &&"), ("ll", "ls -la"), ("both", "ll; ll")]);
        assert_eq!(expand("up ll", &a), "cd .. && ls -la");
        assert_eq!(expand("both", &a), "ls -la; ls -la");
    }
}
