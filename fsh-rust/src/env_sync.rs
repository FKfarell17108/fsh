//! Startup environment helpers (port of `syncEnvironment` and
//! `isStartedFromOtherShell` in main.ts).
//!
//! The TypeScript version runs `$SHELL -l -c env` on every start, which costs
//! about 300 ms here. This version keeps the result in
//! `~/.cache/fsh/login-env` and only runs the login shell again when one of
//! the shell startup files changes, or on `fshrc reload`.

use crate::shell::home_dir;
use crate::util::{run_capture, run_capture_detached};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::Duration;

/// Marks the login-shell child so a nested fsh never syncs again.
const SYNC_GUARD: &str = "FSH_ENV_SYNC";

/// Variables that describe one particular shell session and must not be
/// copied from the login shell.
const SKIP_KEYS: &[&str] = &[SYNC_GUARD, "PWD", "OLDPWD", "SHLVL", "_", "PS1", "PS2", "PROMPT_COMMAND"];

/// Written before the environment, so that whatever the startup files of
/// the login shell print (a banner, a greeting) can be told from it.
const MARK: &str = "\0FSHENV\0";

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

    let mut sig = format!("v2 shell={}", shell);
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
        // `BASH_FUNC_x%%` is a function bash exported, not a variable.
        if key.is_empty() || SKIP_KEYS.contains(&key) || key.contains(char::is_whitespace) || key.starts_with("BASH_FUNC_") {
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

/// The part of the login shell's output that is its environment.
fn after_mark(output: &str) -> Option<&str> {
    output.rfind(MARK).map(|at| &output[at + MARK.len()..])
}

/// Asks the login shell for its environment.
///
/// bash and zsh are asked as an interactive shell. Installers write their
/// PATH line at the end of `~/.bashrc`, and the `.bashrc` most systems ship
/// stops at its top when the shell is not interactive, so a plain login
/// shell never gets that far. When `$SHELL` is fsh itself, bash is asked.
/// Any other shell, and an interactive one that fails or takes too long, is
/// asked the plain way as before.
fn read_login_env(shell: &str) -> Option<String> {
    let name = shell.rsplit('/').next().unwrap_or(shell);
    let asked = if matches!(name, "bash" | "zsh") {
        Some(shell)
    } else if name.starts_with("fsh") && std::path::Path::new("/bin/bash").exists() {
        Some("/bin/bash")
    } else {
        None
    };
    if let Some(asked) = asked {
        let output = run_capture_detached(
            asked,
            &["-l", "-i", "-c", "printf '\\0FSHENV\\0'; env -0"],
            &[(SYNC_GUARD, "1")],
            Duration::from_secs(6),
        );
        if let Some(env) = output.as_deref().and_then(after_mark) {
            return Some(env.to_string());
        }
    }
    run_capture(shell, &["-l", "-c", "env -0"], None, &[(SYNC_GUARD, "1")], Duration::from_secs(2))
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
    if let Ok(mut seen) = SEEN.lock() {
        *seen = sig.clone();
    }

    if !force {
        if let Some(cached) = read_cache(&sig) {
            apply(&cached);
            return;
        }
    }

    if let Some(output) = read_login_env(&shell) {
        write_cache(&sig, &output);
        apply(&output);
    }
}

/// The startup files as they were when the environment was last taken.
static SEEN: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Takes the environment of the login shell again when one of its startup
/// files has changed since the last time. Called before each prompt, so a
/// tool whose installer just wrote its PATH line to `~/.bashrc` is known at
/// once, without a new terminal. Looking costs a handful of file checks.
pub fn refresh_if_changed() {
    if std::env::var_os(SYNC_GUARD).is_some() {
        return;
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "bash".to_string());
    let changed = SEEN.lock().map(|seen| !seen.is_empty() && *seen != signature(&shell)).unwrap_or(false);
    if changed {
        sync_from_login_shell(false);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_environment_after_what_startup_files_print() {
        assert_eq!(after_mark("Welcome!\nnews\0FSHENV\0A=1\0B=2\0"), Some("A=1\0B=2\0"));
        assert_eq!(after_mark("\0FSHENV\0A=1"), Some("A=1"));
        assert_eq!(after_mark("A=1\0B=2"), None);
    }
}
