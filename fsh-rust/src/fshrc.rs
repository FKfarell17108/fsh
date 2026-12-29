//! `~/.fshrc` loading and the default template (port of fshrc.ts).

use crate::aliases;
use crate::shell::{home_dir, Shell};
use std::path::PathBuf;

const DEFAULT_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub fn fshrc_path() -> PathBuf {
    PathBuf::from(home_dir()).join(".fshrc")
}

fn is_name_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic()
}

fn is_name_char(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

/// Expands `$NAME` and `${NAME}`. `$PATH` is left as-is so the caller can
/// merge it with the current PATH.
fn expand_env(val: &str) -> String {
    let chars: Vec<char> = val.chars().collect();
    let mut out = String::new();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '$' {
            let braced = chars.get(i + 1) == Some(&'{');
            let start = if braced { i + 2 } else { i + 1 };
            let mut j = start;
            if chars.get(j).copied().map(is_name_start) == Some(true) {
                while j < chars.len() && is_name_char(chars[j]) {
                    j += 1;
                }
                let closed = !braced || chars.get(j) == Some(&'}');
                if closed {
                    let name: String = chars[start..j].iter().collect();
                    if name == "PATH" {
                        out.push_str("$PATH");
                    } else {
                        out.push_str(&std::env::var(&name).unwrap_or_default());
                    }
                    i = if braced { j + 1 } else { j };
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    out
}

fn unquote(value: &str) -> &str {
    let v = value;
    if v.len() >= 2
        && ((v.starts_with('\'') && v.ends_with('\'')) || (v.starts_with('"') && v.ends_with('"')))
    {
        &v[1..v.len() - 1]
    } else {
        v
    }
}

fn is_valid_key(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(c) if is_name_start(c) => chars.all(is_name_char),
        _ => false,
    }
}

fn dedup_path(merged: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in merged.split(':') {
        if !p.is_empty() && !parts.contains(&p) {
            parts.push(p);
        }
    }
    parts.join(":")
}

/// Applies one config line: `alias name=value`, `export KEY=VALUE` or `KEY=VALUE`.
fn apply_line(raw: &str, sh: &mut Shell) {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') {
        return;
    }

    if let Some(rest) = line.strip_prefix("alias ") {
        let rest = rest.trim();
        if let Some(eq) = rest.find('=') {
            let name = rest[..eq].trim();
            let value = unquote(rest[eq + 1..].trim());
            if !name.is_empty() {
                aliases::set(&mut sh.aliases, name, value);
            }
        }
        return;
    }

    let export_line = match line.strip_prefix("export ") {
        Some(rest) => rest.trim(),
        None => line,
    };
    let eq = match export_line.find('=') {
        Some(eq) => eq,
        None => return,
    };
    let key = export_line[..eq].trim();
    let val = unquote(export_line[eq + 1..].trim());
    if !is_valid_key(key) {
        return;
    }

    if key == "PATH" {
        let current = std::env::var("PATH").unwrap_or_default();
        let mut expanded = expand_env(val);
        if !expanded.contains("$PATH") {
            expanded.push_str(":$PATH");
        }
        let merged = expanded.replace("$PATH", &current);
        std::env::set_var("PATH", dedup_path(&merged));
    } else {
        std::env::set_var(key, expand_env(val));
    }
}

/// Loads `~/.fshrc` if it exists. Returns false when the file is missing.
pub fn load(sh: &mut Shell) -> bool {
    let bytes = match std::fs::read(fshrc_path()) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let src = String::from_utf8_lossy(&bytes);

    if std::env::var_os("PATH").is_none() {
        std::env::set_var("PATH", DEFAULT_PATH);
    }

    for raw in src.split('\n') {
        apply_line(raw, sh);
    }
    true
}

pub fn default_template() -> &'static str {
    "# ~/.fshrc — fsh configuration file
# Loaded automatically on startup

# ── PATH (IMPORTANT) ─────────────────────────────────────────────────────────
export PATH=\"$HOME/.cargo/bin:$PATH\"
export PATH=\"$HOME/.npm-global/bin:$PATH\"
export PATH=\"$HOME/.opencode/bin:$PATH\"
export PATH=\"$HOME/.nvm/versions/node/v24.14.0/bin:$PATH\"

# ── Aliases ───────────────────────────────────────────────────────────────────
alias ll='ls -la'
alias ..='cd ..'
alias ...='cd ../..'
alias gs='git status'
alias ga='git add .'
alias gc='git commit -m'
alias gp='git push'
alias gl='git log --oneline'

# ── Environment variables ─────────────────────────────────────────────────────
# export EDITOR=nano
# export NODE_ENV=development

# ── Prompt (Rust edition) ─────────────────────────────────────────────────────
# Pieces: {folder} {path} {user} {host} {clock} {git} {time} {status} {arrow}
# and \\n for a new line.
# export FSH_PROMPT='{user}@{host} {path}{git}{time}{status}{arrow}'
# Colours: text folder user host clock branch time arrow = a name or #RRGGBB
# export FSH_COLORS='folder=cyan branch=#FF8800'

# ── Updates (Rust edition) ────────────────────────────────────────────────────
# A new terminal says when a newer fsh is out; `fsh update` installs it.
# export FSH_UPDATE=off
"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_lines() {
        let mut sh = Shell::new();
        apply_line("alias ll='ls -la'", &mut sh);
        apply_line("  alias gs=\"git status\"  ", &mut sh);
        apply_line("# alias no='x'", &mut sh);
        assert_eq!(aliases::get(&sh.aliases, "ll"), Some("ls -la"));
        assert_eq!(aliases::get(&sh.aliases, "gs"), Some("git status"));
        assert_eq!(aliases::get(&sh.aliases, "no"), None);
    }

    #[test]
    fn expand_env_keeps_path_placeholder() {
        std::env::set_var("FSH_TEST_EXPAND", "v");
        assert_eq!(expand_env("$FSH_TEST_EXPAND/bin:$PATH"), "v/bin:$PATH");
        assert_eq!(expand_env("${FSH_TEST_EXPAND}x"), "vx");
        assert_eq!(expand_env("a$"), "a$");
    }

    #[test]
    fn path_parts_are_deduplicated() {
        assert_eq!(dedup_path("/a:/b::/a:/c"), "/a:/b:/c");
    }
}
