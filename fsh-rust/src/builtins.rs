//! Builtin commands (port of builtins.ts).
//!
//! `ls` and `dir` open the file browser when typed bare at a terminal and are
//! the system programs otherwise.

use crate::aliases;
use crate::browser::{self, Mode, Outcome};
use crate::fshrc;
use crate::shell::{home_dir, Shell};
use crate::term::{self, bold, cyan, gray, green, red, white};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Names `type` reports as builtins (the TypeScript list plus `fsh`).
pub const BUILTIN_NAMES: &[&str] = &[
    "exit", "echo", "type", "pwd", "cd", "ls", "dir", "alias", "unalias", "clear", "cls",
    "history", "fshrc", "trash", "neofetch", "bookmarks", "search", "helps", "source", "fsh",
    "export", "unset", "jobs", "fg", "bg",
];

/// True when `name` is handled inside the shell process.
pub fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "exit" | "echo" | "type" | "pwd" | "cd" | "alias" | "unalias" | "clear" | "cls"
            | "source" | "fshrc" | "fsh" | "bookmarks" | "history" | "trash" | "neofetch"
            | "search" | "helps" | "export" | "unset" | "jobs" | "fg" | "bg"
    )
}

/// Builtins that only print text, and so can be a stage of a pipeline
/// (`alias | grep x`). `echo` is left out: in a pipeline it is the system
/// program, which knows `-n` and `-e`.
pub fn prints_text(name: &str) -> bool {
    matches!(name, "pwd" | "type" | "alias" | "export" | "jobs" | "neofetch" | "fsh")
}

/// True when `argv` should run inside the shell. `ls` and `dir` open the file
/// browser only when typed bare at a terminal; with arguments, a redirect or
/// no terminal they are the ordinary system programs.
pub fn handles(argv: &[String], stdout_redirected: bool) -> bool {
    match argv[0].as_str() {
        "ls" | "dir" => {
            argv.len() == 1
                && !stdout_redirected
                && term::is_tty(libc::STDIN_FILENO)
                && term::is_tty(libc::STDOUT_FILENO)
        }
        // The system `kill` does not know the shell's jobs.
        "kill" => argv[1..].iter().any(|a| a.starts_with('%')),
        name => is_builtin(name),
    }
}

/// True when both stdin and stdout are a terminal, which every full-screen
/// view needs.
fn has_terminal(name: &str) -> bool {
    let ok = term::is_tty(libc::STDIN_FILENO) && term::is_tty(libc::STDOUT_FILENO);
    if !ok {
        eprintln!("fsh: {}: needs an interactive terminal", name);
    }
    ok
}

/// Runs a builtin, writing normal output to `out`. Returns the exit status.
pub fn run(name: &str, args: &[String], sh: &mut Shell, out: &mut dyn Write) -> i32 {
    match name {
        "exit" => {
            // Without an argument the status of the last command is kept.
            let code = match args.first() {
                None => sh.last_exit,
                Some(arg) => match arg.parse::<i32>() {
                    Ok(code) => code & 0xff,
                    Err(_) => {
                        eprintln!("fsh: exit: {}: numeric argument required", arg);
                        2
                    }
                },
            };
            let _ = out.flush();
            std::process::exit(code);
        }
        "echo" => {
            let _ = writeln!(out, "{}", args.join(" "));
            0
        }
        "pwd" => match std::env::current_dir() {
            Ok(dir) => {
                let _ = writeln!(out, "{}", dir.display());
                0
            }
            Err(e) => {
                eprintln!("pwd: {}", crate::util::io_error_text(&e));
                1
            }
        },
        "cd" => cd(args, out),
        "export" => export(args, out),
        "unset" => {
            for name in args {
                std::env::remove_var(name);
            }
            0
        }
        "jobs" => crate::executor::list_jobs(sh, out),
        "fg" => crate::executor::resume_job(sh, args.first().map(|a| a.as_str()), true),
        "bg" => crate::executor::resume_job(sh, args.first().map(|a| a.as_str()), false),
        "kill" => crate::executor::kill_jobs(args, sh),
        "type" => type_of(args, sh, out),
        "alias" => alias(args, sh, out),
        "unalias" => unalias(args, sh, out),
        "clear" | "cls" => {
            let (_, rows) = term::size();
            let _ = write!(out, "{}\x1b[3J\x1b[2J\x1b[H", "\n".repeat(rows));
            0
        }
        "ls" | "dir" => {
            let mode = if name == "ls" { Mode::Ls } else { Mode::Dir };
            let _ = out.flush();
            match browser::run(mode) {
                Outcome::Quit => 0,
                Outcome::Open { editor, file } => crate::executor::run_program(&[editor, file]),
            }
        }
        "bookmarks" => {
            if !has_terminal(name) {
                return 1;
            }
            match crate::bookmarks::show_picker() {
                Some(dir) => change_dir(&dir),
                None => 0,
            }
        }
        "history" => {
            if !has_terminal(name) {
                return 1;
            }
            sh.pending_prefill = crate::activity_view::show();
            0
        }
        "source" => source(args, sh, out),
        "fshrc" => fshrc_cmd(args, sh, out),
        "fsh" => {
            print_banner(out);
            let _ = writeln!(
                out,
                "{}",
                gray(" Type 'helps' to see available commands or 'fshrc' for config.\n")
            );
            0
        }
        "helps" => {
            if !has_terminal(name) {
                return 1;
            }
            crate::helps::show();
            0
        }
        "trash" => {
            if !has_terminal(name) {
                return 1;
            }
            if !crate::trash_view::show() {
                let _ = writeln!(out, "{}", gray("  (trash is empty)"));
            }
            0
        }
        "search" => {
            if !has_terminal(name) {
                return 1;
            }
            if let crate::search::Outcome::Line(text) = crate::search::show(&sh.history, &sh.aliases) {
                sh.pending_prefill = Some(text);
            }
            0
        }
        "neofetch" => neofetch_cmd(args, out),
        _ => 127,
    }
}

pub fn print_banner(out: &mut dyn Write) {
    let _ = writeln!(out, "{}", bold("\n FSH (FK Shell)"));
    let _ = writeln!(out);
    let _ = writeln!(out, " {}  {}", cyan("Developer"), white("Farell Kurniawan"));
    let _ = writeln!(
        out,
        " {}    {}\n",
        cyan("Version"),
        white(&format!("v{}", VERSION))
    );
}

fn is_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

/// `export NAME=value ...` sets variables; without arguments it lists them.
/// Every variable of this shell is already exported, so `export NAME` on its
/// own has nothing left to do.
fn export(args: &[String], out: &mut dyn Write) -> i32 {
    if args.is_empty() || args[0] == "-p" {
        let mut vars: Vec<(String, String)> = std::env::vars().collect();
        vars.sort();
        for (name, value) in vars {
            let mut quoted = String::new();
            for c in value.chars() {
                if matches!(c, '"' | '\\' | '$' | '`') {
                    quoted.push('\\');
                }
                quoted.push(c);
            }
            let _ = writeln!(out, "export {}=\"{}\"", name, quoted);
        }
        return 0;
    }

    let mut code = 0;
    for arg in args {
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg.as_str(), None),
        };
        if !is_var_name(name) {
            eprintln!("fsh: export: `{}': not a valid identifier", arg);
            code = 1;
        } else if let Some(value) = value {
            std::env::set_var(name, value);
        }
    }
    code
}

fn cd(args: &[String], out: &mut dyn Write) -> i32 {
    // `cd -` goes back to the previous directory and says where that is.
    if args.first().map(|a| a.as_str()) == Some("-") {
        let Ok(previous) = std::env::var("OLDPWD") else {
            eprintln!("cd: OLDPWD not set");
            return 1;
        };
        let code = change_dir(&previous);
        if code == 0 {
            let _ = writeln!(out, "{}", previous);
        }
        return code;
    }

    let home = home_dir();
    let mut target = match args.first() {
        Some(t) if t != "~" => t.clone(),
        _ => home.clone(),
    };
    if let Some(rest) = target.strip_prefix("~/") {
        target = Path::new(&home).join(rest).to_string_lossy().into_owned();
    }

    change_dir(&target)
}

/// Changes the working directory and keeps PWD/OLDPWD in step. Returns the
/// exit status.
pub fn change_dir(target: &str) -> i32 {
    let previous = std::env::current_dir().ok();
    match std::env::set_current_dir(target) {
        Ok(()) => {
            // Keep PWD/OLDPWD in step for programs that read them.
            if let Some(prev) = previous {
                std::env::set_var("OLDPWD", prev);
            }
            if let Ok(now) = std::env::current_dir() {
                std::env::set_var("PWD", now);
            }
            0
        }
        Err(e) => {
            // The real reason: missing, not a directory, or no permission.
            eprintln!("cd: {}: {}", target, crate::util::io_error_text(&e));
            1
        }
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(':') {
        if dir.is_empty() {
            continue;
        }
        let full = Path::new(dir).join(name);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

fn type_of(args: &[String], sh: &Shell, out: &mut dyn Write) -> i32 {
    let target = match args.first() {
        Some(t) => t,
        None => return 0,
    };

    if let Some(value) = aliases::get(&sh.aliases, target) {
        let _ = writeln!(out, "{} is aliased to '{}'", target, value);
        return 0;
    }
    if BUILTIN_NAMES.contains(&target.as_str()) {
        let _ = writeln!(out, "{} is a shell builtin", target);
        return 0;
    }
    if let Some(full) = find_in_path(target) {
        let _ = writeln!(out, "{} is {}", target, full.display());
        return 0;
    }

    let _ = writeln!(out, "{}: not found", target);
    1
}

fn strip_quotes(value: &str) -> &str {
    if value.len() >= 2
        && ((value.starts_with('\'') && value.ends_with('\''))
            || (value.starts_with('"') && value.ends_with('"')))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

fn alias(args: &[String], sh: &mut Shell, out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        if sh.aliases.is_empty() {
            let _ = writeln!(out, "(no aliases defined)");
        } else {
            for (name, value) in &sh.aliases {
                let _ = writeln!(out, "alias {}='{}'", name, value);
            }
        }
        return 0;
    }

    let mut code = 0;
    for arg in args {
        match arg.find('=') {
            None => match aliases::get(&sh.aliases, arg) {
                Some(value) => {
                    let _ = writeln!(out, "alias {}='{}'", arg, value);
                }
                None => {
                    eprintln!("fsh: alias: {}: not found", arg);
                    code = 1;
                }
            },
            Some(eq) => {
                let name = arg[..eq].trim();
                let value = strip_quotes(arg[eq + 1..].trim());
                if name.is_empty() {
                    eprintln!("fsh: alias: invalid name");
                    return 1;
                }
                aliases::set(&mut sh.aliases, name, value);
            }
        }
    }
    code
}

fn unalias(args: &[String], sh: &mut Shell, out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        let _ = writeln!(out, "usage: unalias <n>");
        return 1;
    }
    let mut code = 0;
    for name in args {
        if !aliases::remove(&mut sh.aliases, name) {
            eprintln!("fsh: unalias: {}: not found", name);
            code = 1;
        }
    }
    code
}

/// Resolves a path against the current directory without touching the disk,
/// like Node's `path.resolve`.
fn resolve_path(target: &str) -> PathBuf {
    let base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let joined = base.join(target);
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn source(args: &[String], sh: &mut Shell, out: &mut dyn Write) -> i32 {
    let arg = match args.first() {
        Some(a) => a,
        None => {
            let _ = writeln!(out, "source: usage: source filename");
            return 1;
        }
    };

    let home = home_dir();
    let target = match arg.strip_prefix("~/") {
        Some(rest) => Path::new(&home).join(rest),
        None => resolve_path(arg),
    };

    if target == fshrc::fshrc_path() || arg == ".fshrc" {
        fshrc_cmd(&["reload".to_string()], sh, out)
    } else {
        eprintln!("fsh: source: currently only sourcing ~/.fshrc is supported");
        1
    }
}

fn fshrc_cmd(args: &[String], sh: &mut Shell, out: &mut dyn Write) -> i32 {
    let path = fshrc::fshrc_path();

    match args.first().map(|s| s.as_str()) {
        Some("init") => {
            if path.exists() {
                let _ = writeln!(
                    out,
                    "{}",
                    red("~/.fshrc already exists. Run 'fshrc reload' to apply changes.")
                );
                1
            } else {
                match std::fs::write(&path, fshrc::default_template()) {
                    Ok(()) => {
                        let _ = writeln!(out, "{} Created ~/.fshrc successfully.", green("✓"));
                        0
                    }
                    Err(e) => {
                        eprintln!(
                            "fsh: fshrc: {}: {}",
                            path.display(),
                            crate::util::io_error_text(&e)
                        );
                        1
                    }
                }
            }
        }
        Some("reload") => {
            // The TypeScript version reloads all of its modules here, which
            // also forgets aliases defined at the prompt. Clearing the table
            // gives the same result.
            sh.aliases.clear();
            crate::env_sync::sync_from_login_shell(true);
            fshrc::load(sh);
            let _ = writeln!(out, "status: {}", green("fsh reloaded"));
            0
        }
        Some("path") => {
            let _ = writeln!(out, "{}", path.display());
            0
        }
        Some("version") => {
            let _ = writeln!(out, "fsh v{}", VERSION);
            0
        }
        _ => {
            let _ = writeln!(out, "{}", bold("\n FSH Configuration Manager"));
            let _ = writeln!(out, "{}", gray(" usage: fshrc <command>\n"));
            let _ = writeln!(
                out,
                " {}     {}",
                cyan("init"),
                white("Generate a default .fshrc file")
            );
            let _ = writeln!(
                out,
                " {}   {}",
                cyan("reload"),
                white("Refresh shell configurations")
            );
            let _ = writeln!(
                out,
                " {}     {}",
                cyan("path"),
                white("Show the location of your .fshrc")
            );
            let _ = writeln!(
                out,
                " {}  {}\n",
                cyan("version"),
                white("Show current fsh version")
            );
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_quotes_only_when_paired() {
        assert_eq!(strip_quotes("'ls -la'"), "ls -la");
        assert_eq!(strip_quotes("\"x\""), "x");
        assert_eq!(strip_quotes("'x"), "'x");
        assert_eq!(strip_quotes("'"), "'");
    }
}

fn neofetch_cmd(args: &[String], out: &mut dyn Write) -> i32 {
    match args.first().map(|a| a.as_str()) {
        Some("on") | Some("off") => {
            let on = args[0] == "on";
            if let Err(e) = crate::neofetch::set_enabled(on) {
                eprintln!("fsh: neofetch: {}", e);
                return 1;
            }
            let state = if on { green("neofetch on") } else { red("neofetch off") };
            let _ = writeln!(out, "status: {}", state);
            0
        }
        Some("preview") => {
            crate::neofetch::print(out);
            0
        }
        other => {
            let _ = writeln!(out, "{}", bold("\n Neofetch Manager"));
            let _ = writeln!(out, "{}", gray(" usage: neofetch <command>\n"));
            let _ = writeln!(out, " {}  {}", cyan("preview"), white("Show neofetch"));
            let _ = writeln!(out, " {}       {}", cyan("on"), white("Enable neofetch to show on every startup"));
            let _ = writeln!(out, " {}      {}\n", cyan("off"), white("Disable neofetch on startup"));
            // An unknown subcommand is an error; bare `neofetch` is not.
            i32::from(other.is_some())
        }
    }
}
