//! Startup environment helpers (port of `syncEnvironment` and
//! `isStartedFromOtherShell` in main.ts).
//!
//! The TypeScript version runs `$SHELL -l -c env` on every start, which costs
//! about 300 ms here. This version keeps the result in
//! `~/.cache/fsh/login-env` and only runs the login shell again when one of
//! the shell startup files changes, or on `fshrc reload`.

use crate::shell::home_dir;
use crate::util::run_capture;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::Duration;

/// Marks the login-shell child so a nested fsh never syncs again.
const SYNC_GUARD: &str = "FSH_ENV_SYNC";

/// Variables that describe one particular shell session and must not be
/// copied from the login shell.
const SKIP_KEYS: &[&str] = &[SYNC_GUARD, "PWD", "OLDPWD", "SHLVL", "_"];

fn cache_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".cache").join("fsh").join("login-env")
}

/// A line that changes whenever a file the login shell reads is edited.
fn signature(shell: &str) -> String {
    let home = home_dir();
    let mut files: Vec<PathBuf> = [
        ".profile",
        ".bash_profile",
        ".bash_login",
        ".bashrc",
        ".zshenv",
        ".zprofile",
        ".zshrc",
    ]
    .iter()
    .map(|f| PathBuf::from(&home).join(f))
    .collect();
    files.push(PathBuf::from("/etc/profile"));
    files.push(PathBuf::from("/etc/environment"));
    files.push(PathBuf::from("/etc/bash.bashrc"));
    files.push(PathBuf::from(shell));

    let mut sig = format!("v1 shell={}", shell);
    for file in files {
        if let Ok(meta) = std::fs::metadata(&file) {
            sig.push_str(&format!(" {}:{}:{}", file.display(), meta.mtime(), meta.size()));
        }
    }
    sig
}

fn read_cache(sig: &str) -> Option<String> {
    let text = std::fs::read_to_string(cache_file()).ok()?;
    let (first, rest) = text.split_once('\n')?;
    if first == sig {
        Some(rest.to_string())
    } else {
        None
    }
}

fn write_cache(sig: &str, output: &str) {
    let path = cache_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // The environment can hold tokens, so the file is readable by the owner only.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path);
    if let Ok(mut file) = file {
        let _ = write!(file, "{}\n{}", sig, output);
    }
}

fn apply(output: &str) {
    // `env -0` separates entries with NUL, which keeps multi-line values whole.
    let entries: Vec<&str> = if output.contains('\0') {
        output.split('\0').collect()
    } else {
        output.split('\n').collect()
    };

    for entry in entries {
        let eq = match entry.find('=') {
            Some(eq) => eq,
            None => continue,
        };
        let key = &entry[..eq];
        let val = &entry[eq + 1..];
        if key.is_empty() || SKIP_KEYS.contains(&key) || key.contains(char::is_whitespace) {
            continue;
        }

        if key == "PATH" {
            let current = std::env::var("PATH").unwrap_or_default();
            let mut parts: Vec<&str> = Vec::new();
            for p in val.trim().split(':').chain(current.split(':')) {
                if !p.is_empty() && !parts.contains(&p) {
                    parts.push(p);
                }
            }
            std::env::set_var("PATH", parts.join(":"));
        } else if std::env::var_os(key).map(|v| v.is_empty()).unwrap_or(true) {
            std::env::set_var(key, val);
        }
    }
}

/// Imports the environment of the user's login shell. PATH entries are merged
/// in front of the current PATH; other variables are only added when not
/// already set. `force` ignores the cache.
pub fn sync_from_login_shell(force: bool) {
    if std::env::var_os(SYNC_GUARD).is_some() {
        return;
    }
    // $SHELL may be fsh itself (it is the login shell on the author's WSL,
    // behind a wrapper that falls back to bash without a terminal). The guard
    // variable above stops that from recursing.
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string());
    let sig = signature(&shell);

    if !force {
        if let Some(cached) = read_cache(&sig) {
            apply(&cached);
            return;
        }
    }

    let output = run_capture(
        &shell,
        &["-l", "-c", "env -0"],
        None,
        &[(SYNC_GUARD, "1")],
        Duration::from_secs(2),
    );
    if let Some(output) = output {
        write_cache(&sig, &output);
        apply(&output);
    }
}

/// True when fsh was launched from inside another shell rather than as the
/// terminal's own shell.
pub fn started_from_other_shell() -> bool {
    let ppid = unsafe { libc::getppid() };
    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{}/comm", ppid)) {
        let parent = comm.trim();
        if ["bash", "zsh", "fish", "sh", "dash", "ksh"].contains(&parent) {
            return true;
        }
    }

    let shell = std::env::var("SHELL").unwrap_or_default();
    if shell.contains("bash") || shell.contains("zsh") || shell.contains("fish") {
        if let Ok(lvl) = std::env::var("SHLVL") {
            if lvl.trim().parse::<i32>().map(|n| n >= 1).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}
