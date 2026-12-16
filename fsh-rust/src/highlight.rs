//! Syntax colouring for the command line (port of highlight.ts).
//!
//! One fix over the TypeScript version: subcommands (`git status`,
//! `npm run`, `sudo ls`) are recognised after every `|`, `&&`, `||` and `;`,
//! not only for the first command on the line.

use crate::aliases;
use crate::exec_cache;
use crate::shell::{home_dir, Shell};
use crate::tui::{hex, hex_code, sty};
use std::path::{Path, PathBuf};

const BUILTINS: &[&str] = &[
    "exit", "echo", "type", "pwd", "cd", "ls", "dir", "alias", "unalias", "clear", "cls",
    "history", "trash", "fsh", "fshrc", "neofetch", "bookmarks", "search", "helps", "source",
    "export", "unset", "jobs", "fg", "bg", "exec", "command", "umask", "wait", "open", "copy",
    "clipboard", "z", "extract", "archive",
];

const CMD_EDITORS: &[&str] = &[
    "vim", "vi", "nvim", "nano", "emacs", "micro", "hx", "helix", "code", "gedit", "kate", "subl",
    "atom",
];
const CMD_GIT: &[&str] = &["git", "gh", "hub"];
const CMD_NODE: &[&str] = &["node", "npm", "npx", "yarn", "pnpm", "bun", "deno", "ts-node"];
const CMD_PYTHON: &[&str] = &[
    "python", "python3", "python2", "pip", "pip3", "pipenv", "poetry", "uv",
];
const CMD_SYSTEM: &[&str] = &[
    "sudo", "su", "systemctl", "service", "journalctl", "apt", "apt-get", "dpkg", "snap", "pacman",
    "yay", "brew", "kill", "killall", "pkill", "top", "htop", "btop", "ps", "pgrep", "lsof", "df",
    "du", "free", "uname",
];
const CMD_NETWORK: &[&str] = &[
    "curl", "wget", "ssh", "scp", "sftp", "rsync", "ping", "traceroute", "netstat", "ss", "ip",
    "ifconfig", "nmap", "dig", "nslookup", "host",
];
const CMD_FILE_OPS: &[&str] = &[
    "mkdir", "rmdir", "rm", "cp", "mv", "touch", "ln", "chmod", "chown", "chgrp", "find", "locate",
    "tar", "zip", "unzip", "gzip", "gunzip", "7z", "cat", "less", "more", "head", "tail", "tee",
    "grep", "awk", "sed", "sort", "uniq", "wc", "cut", "diff", "patch", "xargs",
];
const CMD_DOCKER: &[&str] = &["docker", "docker-compose", "podman", "kubectl", "helm", "k3s"];
const CMD_BUILD: &[&str] = &[
    "make", "cmake", "gcc", "g++", "clang", "rustc", "cargo", "go", "javac", "java", "mvn",
    "gradle", "tsc", "webpack", "vite", "rollup", "esbuild",
];
const CMD_SHELL: &[&str] = &[
    "bash", "zsh", "fish", "sh", "dash", "source", "export", "env", "printenv", "set", "unset",
    "which", "whereis", "man", "tldr", "info", "date", "time", "watch", "sleep",
];

const GIT_SUBCOMMANDS: &[&str] = &[
    "add", "commit", "push", "pull", "fetch", "merge", "rebase", "checkout", "switch", "branch",
    "status", "log", "diff", "stash", "tag", "remote", "clone", "init", "reset", "restore",
    "cherry-pick", "bisect", "blame", "show", "reflog",
];
const NPM_SUBCOMMANDS: &[&str] = &[
    "install", "uninstall", "update", "run", "start", "build", "test", "publish", "init", "ci",
    "audit", "outdated", "link", "pack", "version", "exec", "create",
];
const DOCKER_SUBCOMMANDS: &[&str] = &[
    "run", "build", "pull", "push", "ps", "images", "exec", "stop", "start", "restart", "rm",
    "rmi", "logs", "inspect", "compose", "network", "volume", "system", "container",
];
const SUDO_LIKE: &[&str] = &["sudo", "su", "doas", "run0"];

const LONG_FLAGS_WITH_VALUES: &[&str] = &[
    "--output", "--file", "--config", "--format", "--target", "--host", "--port", "--user",
    "--password", "--key", "--message", "--branch", "--tag", "--name", "--type",
];

fn base_name(cmd: &str) -> &str {
    cmd.rsplit('/').next().unwrap_or(cmd)
}

fn cmd_color(cmd: &str, sh: &Shell) -> String {
    let base = base_name(cmd);
    let color = if BUILTINS.contains(&base) {
        "#73D997"
    } else if aliases::get(&sh.aliases, base).is_some() {
        "#A8E6A3"
    } else if CMD_EDITORS.contains(&base) {
        "#D4A9F5"
    } else if CMD_GIT.contains(&base) {
        "#FFA878"
    } else if CMD_NODE.contains(&base) {
        "#6EC6BF"
    } else if CMD_PYTHON.contains(&base) {
        "#FFD580"
    } else if CMD_SYSTEM.contains(&base) {
        "#FF7B8A"
    } else if CMD_NETWORK.contains(&base) {
        "#70D4FF"
    } else if CMD_FILE_OPS.contains(&base) {
        "#AEDD87"
    } else if CMD_DOCKER.contains(&base) {
        "#5BC8F5"
    } else if CMD_BUILD.contains(&base) {
        "#F5C542"
    } else if CMD_SHELL.contains(&base) {
        "#B0B8D8"
    } else {
        "#73D997"
    };
    hex(color, cmd)
}

fn subcommand_color(parent: &str, sub: &str) -> String {
    let base = base_name(parent);
    let color = if CMD_GIT.contains(&base) && GIT_SUBCOMMANDS.contains(&sub) {
        if ["reset", "rm", "clean", "rebase", "force"].contains(&sub) {
            "#FF7B8A"
        } else if ["init", "clone", "add", "commit", "push", "tag"].contains(&sub) {
            "#AEDD87"
        } else {
            "#FFD580"
        }
    } else if CMD_NODE.contains(&base) && NPM_SUBCOMMANDS.contains(&sub) {
        match sub {
            "install" | "ci" => "#6EC6BF",
            "uninstall" | "rm" => "#FF7B8A",
            "run" | "start" => "#AEDD87",
            _ => "#FFD580",
        }
    } else if CMD_DOCKER.contains(&base) && DOCKER_SUBCOMMANDS.contains(&sub) {
        match sub {
            "rm" | "rmi" | "stop" => "#FF7B8A",
            "run" | "build" | "start" => "#AEDD87",
            _ => "#5BC8F5",
        }
    } else if SUDO_LIKE.contains(&base) {
        "#FF7B8A"
    } else {
        "#FFD580"
    };
    hex(color, sub)
}

fn flag_color(flag: &str) -> String {
    let color = if flag.starts_with("--") {
        if ["force", "hard", "delete", "remove", "purge", "nuke"].iter().any(|k| flag.contains(k)) {
            "#FF7B8A"
        } else if ["help", "version", "verbose", "dry-run"].iter().any(|k| flag.contains(k)) {
            "#70D4FF"
        } else if ["output", "format", "config", "file"].iter().any(|k| flag.contains(k)) {
            "#FFB347"
        } else {
            "#C9A0F0"
        }
    } else if flag.contains('f') || (flag.contains('r') && flag.chars().count() == 3) {
        "#FF7B8A"
    } else if flag.contains('v') || flag.contains('h') {
        "#70D4FF"
    } else {
        "#FFD580"
    };
    hex(color, flag)
}

fn is_numeric(s: &str) -> bool {
    let body = s.strip_prefix('-').unwrap_or(s);
    let mut parts = body.splitn(2, '.');
    let int = parts.next().unwrap_or("");
    let frac = parts.next();
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    digits(int) && frac.map(digits).unwrap_or(true)
}

/// Whether `cmd` is something that can be run: a builtin, an alias, a
/// program on PATH or an executable file.
pub fn command_exists(cmd: &str, sh: &Shell) -> bool {
    if cmd.is_empty() {
        return false;
    }
    let base = base_name(cmd);
    if BUILTINS.contains(&base) || aliases::get(&sh.aliases, base).is_some() {
        return true;
    }
    if cmd.starts_with('/') || cmd.starts_with("./") || cmd.starts_with("../") {
        return exec_cache::is_executable(Path::new(cmd));
    }
    if let Some(rest) = cmd.strip_prefix("~/") {
        return exec_cache::is_executable(&Path::new(&home_dir()).join(rest));
    }
    exec_cache::contains(base)
}

#[derive(PartialEq, Clone, Copy)]
enum FsKind {
    Dir,
    DirHidden,
    File,
    FileHidden,
    None,
}

fn resolve_fs_kind(word: &str) -> FsKind {
    let resolved: PathBuf = if let Some(rest) = word.strip_prefix("~/") {
        Path::new(&home_dir()).join(rest)
    } else if word == "~" {
        PathBuf::from(home_dir())
    } else {
        // A relative path resolves against the current directory by itself.
        PathBuf::from(word)
    };
    let meta = match std::fs::metadata(&resolved) {
        Ok(m) => m,
        Err(_) => return FsKind::None,
    };
    let hidden = resolved
        .file_name()
        .map(|n| n.to_string_lossy().starts_with('.'))
        .unwrap_or(false);
    match (meta.is_dir(), hidden) {
        (true, true) => FsKind::DirHidden,
        (true, false) => FsKind::Dir,
        (false, true) => FsKind::FileHidden,
        (false, false) => FsKind::File,
    }
}

fn color_arg(word: &str, prev_flag: &str) -> String {
    if is_numeric(word) {
        return hex("#FF9E64", word);
    }
    if !prev_flag.is_empty() && LONG_FLAGS_WITH_VALUES.contains(&prev_flag) {
        return hex("#FFB347", word);
    }

    let looks_like_path = word.contains('/') || word == "~";
    let kind = resolve_fs_kind(word);
    if kind != FsKind::None || looks_like_path {
        let hidden = base_name(word).starts_with('.');
        return match kind {
            FsKind::Dir => hex("#6BBFFF", word),
            FsKind::DirHidden => hex("#4A90B8", word),
            FsKind::File if hidden => hex("#888FA8", word),
            FsKind::File => hex("#D8DEF0", word),
            FsKind::FileHidden => hex("#666D88", word),
            FsKind::None => sty(&format!("2;{}", hex_code("#FF7B8A")), word),
        };
    }

    // An ordinary word that is not a file: neutral colour.
    hex("#C8CEE8", word)
}

#[derive(PartialEq, Clone, Copy)]
enum TokType {
    Space,
    Command,
    Subcommand,
    Arg,
    Flag,
    Operator,
    Redirect,
    StringD,
    StringS,
    Variable,
    IncompleteS,
    Number,
}

struct Tok {
    kind: TokType,
    value: String,
}

fn tokenize(input: &str, sh: &Shell) -> Vec<Tok> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut tokens: Vec<Tok> = Vec::new();
    let mut i = 0;
    let mut expect_cmd = true;
    let mut last_cmd = String::new();
    // Words seen since the current command name.
    let mut words_after_cmd = 0;

    let push = |tokens: &mut Vec<Tok>, kind: TokType, value: &str| {
        tokens.push(Tok {
            kind,
            value: value.to_string(),
        })
    };

    while i < n {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        if ch == ' ' || ch == '\t' {
            push(&mut tokens, TokType::Space, &ch.to_string());
            i += 1;
            continue;
        }

        let operator = match (ch, next) {
            ('&', Some('&')) => Some("&&"),
            ('|', Some('|')) => Some("||"),
            ('|', _) => Some("|"),
            (';', _) => Some(";"),
            _ => None,
        };
        if let Some(op) = operator {
            push(&mut tokens, TokType::Operator, op);
            i += op.len();
            expect_cmd = true;
            last_cmd.clear();
            continue;
        }
        if ch == '&' {
            push(&mut tokens, TokType::Operator, "&");
            i += 1;
            expect_cmd = true;
            last_cmd.clear();
            continue;
        }

        if ch == '>' && next == Some('>') {
            push(&mut tokens, TokType::Redirect, ">>");
            i += 2;
            continue;
        }
        if ch == '>' || ch == '<' {
            push(&mut tokens, TokType::Redirect, &ch.to_string());
            i += 1;
            continue;
        }

        if ch == '"' {
            let mut s = String::from('"');
            i += 1;
            while i < n && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < n {
                    s.push(chars[i]);
                    s.push(chars[i + 1]);
                    i += 2;
                } else {
                    s.push(chars[i]);
                    i += 1;
                }
            }
            if i < n {
                s.push('"');
                i += 1;
                push(&mut tokens, TokType::StringD, &s);
            } else {
                push(&mut tokens, TokType::IncompleteS, &s);
            }
            if expect_cmd {
                expect_cmd = false;
                words_after_cmd = 0;
            } else {
                words_after_cmd += 1;
            }
            continue;
        }

        if ch == '\'' {
            let mut s = String::from('\'');
            i += 1;
            while i < n && chars[i] != '\'' {
                s.push(chars[i]);
                i += 1;
            }
            if i < n {
                s.push('\'');
                i += 1;
                push(&mut tokens, TokType::StringS, &s);
            } else {
                push(&mut tokens, TokType::IncompleteS, &s);
            }
            if expect_cmd {
                expect_cmd = false;
                words_after_cmd = 0;
            } else {
                words_after_cmd += 1;
            }
            continue;
        }

        if ch == '$' {
            let mut s = String::from('$');
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '?') {
                s.push(chars[i]);
                i += 1;
            }
            push(&mut tokens, TokType::Variable, &s);
            continue;
        }

        let mut word = String::new();
        while i < n && !matches!(chars[i], ' ' | '\t' | '|' | '>' | '<' | ';' | '&' | '"' | '\'') {
            word.push(chars[i]);
            i += 1;
        }
        if word.is_empty() {
            i += 1;
            continue;
        }

        if expect_cmd {
            push(&mut tokens, TokType::Command, &word);
            last_cmd = word;
            expect_cmd = false;
            words_after_cmd = 0;
            continue;
        }

        let is_first_arg = words_after_cmd == 0;
        words_after_cmd += 1;

        if word.starts_with('-') && !is_numeric(&word) {
            push(&mut tokens, TokType::Flag, &word);
            continue;
        }

        if is_first_arg && !last_cmd.is_empty() && !word.contains('/') {
            let base = base_name(&last_cmd);
            let w = word.as_str();
            let is_sub = (CMD_GIT.contains(&base) && GIT_SUBCOMMANDS.contains(&w))
                || (CMD_NODE.contains(&base) && NPM_SUBCOMMANDS.contains(&w))
                || (CMD_DOCKER.contains(&base) && DOCKER_SUBCOMMANDS.contains(&w))
                || (SUDO_LIKE.contains(&base) && command_exists(w, sh));
            if is_sub {
                push(&mut tokens, TokType::Subcommand, &word);
                continue;
            }
        }

        if is_numeric(&word) {
            push(&mut tokens, TokType::Number, &word);
        } else {
            push(&mut tokens, TokType::Arg, &word);
        }
    }

    tokens
}

/// Returns `input` with colour escape codes added. The visible text is
/// unchanged.
pub fn highlight(input: &str, sh: &Shell) -> String {
    let mut out = String::new();
    let mut last_cmd = String::new();
    let mut last_flag = String::new();

    for tok in tokenize(input, sh) {
        match tok.kind {
            TokType::Space => {
                out.push_str(&tok.value);
            }
            TokType::Command => {
                last_flag.clear();
                if command_exists(&tok.value, sh) {
                    out.push_str(&cmd_color(&tok.value, sh));
                } else {
                    out.push_str(&hex("#FF6B7A", &tok.value));
                }
                last_cmd = tok.value;
            }
            TokType::Subcommand => out.push_str(&subcommand_color(&last_cmd, &tok.value)),
            TokType::Flag => {
                out.push_str(&flag_color(&tok.value));
                last_flag = tok.value;
            }
            TokType::Number => out.push_str(&hex("#FF9E64", &tok.value)),
            TokType::Operator => out.push_str(&hex("#56D4D4", &tok.value)),
            TokType::Redirect => out.push_str(&hex("#F0A05A", &tok.value)),
            TokType::StringD => out.push_str(&hex("#E8A062", &tok.value)),
            TokType::StringS => out.push_str(&hex("#A8D672", &tok.value)),
            TokType::IncompleteS => out.push_str(&hex("#C07840", &tok.value)),
            TokType::Variable => out.push_str(&hex("#E070C8", &tok.value)),
            TokType::Arg => {
                out.push_str(&color_arg(&tok.value, &last_flag));
                last_flag.clear();
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::strip_csi;

    #[test]
    fn visible_text_is_unchanged() {
        let sh = Shell::new();
        for line in [
            "echo hello world",
            "git commit -m \"msg\" && cd /tmp | sort > out.txt",
            "echo 'unterminated",
            "ls   -la  $HOME ~/x 42 -3.5",
            "",
        ] {
            assert_eq!(strip_csi(&highlight(line, &sh)), line);
        }
    }

    #[test]
    fn numbers() {
        assert!(is_numeric("42"));
        assert!(is_numeric("-3.5"));
        assert!(!is_numeric("-"));
        assert!(!is_numeric("1."));
        assert!(!is_numeric("a1"));
    }

    #[test]
    fn plain_word_gets_the_neutral_colour() {
        let coloured = color_arg("surely_not_a_file_zz", "");
        assert!(coloured.contains(&hex_code("#C8CEE8")));
    }

    #[test]
    fn subcommand_detected_after_a_pipe() {
        let sh = Shell::new();
        let toks = tokenize("true | git status", &sh);
        assert!(toks.iter().any(|t| t.kind == TokType::Subcommand && t.value == "status"));
    }
}
