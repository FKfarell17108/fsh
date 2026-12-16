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
    "export", "unset", "jobs", "fg", "bg", "exec", "command", "umask", "wait", "open", "copy",
    "clipboard", "z", "extract", "archive",
];

/// True when `name` is handled inside the shell process.
pub fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "exit" | "echo" | "type" | "pwd" | "cd" | "alias" | "unalias" | "clear" | "cls"
            | "source" | "fshrc" | "fsh" | "bookmarks" | "history" | "trash" | "neofetch"
            | "search" | "helps" | "export" | "unset" | "jobs" | "fg" | "bg" | "exec"
            | "command" | "umask" | "wait" | "open" | "z" | "extract" | "archive"
    )
}

/// Builtins that only print text, and so can be a stage of a pipeline
/// (`alias | grep x`). `echo` is left out: in a pipeline it is the system
/// program, which knows `-n` and `-e`.
pub fn prints_text(name: &str) -> bool {
    matches!(
        name,
        "pwd" | "type" | "alias" | "export" | "jobs" | "neofetch" | "fsh" | "history" | "command" | "umask"
    )
}

/// Runs a builtin whose output does not go to the terminal (a pipe or a
/// file). Only `history` differs: it prints the command history as text
/// where at the terminal it opens the activity log.
pub fn run_piped(name: &str, args: &[String], sh: &mut Shell, out: &mut dyn Write) -> i32 {
    match name {
        "history" => history_text(args, sh, out),
        _ => run(name, args, sh, out),
    }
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
            let _ = out.write_all(echo_text(args).as_bytes());
            0
        }
        "umask" => umask(args, out),
        "open" => crate::desktop::open(args),
        "z" => z(args, out),
        "extract" => extract(args, out),
        "archive" => archive(args, out),
        "wait" => crate::executor::wait_jobs(args, sh),
        "command" => command_v(args, sh, out),
        // `exec` is run by the executor, which holds its redirects.
        "exec" => 0,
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

/// `extract a.zip b.tar.gz`: unpacks each archive into the current folder,
/// under a new name, never over something that is there.
fn extract(args: &[String], out: &mut dyn Write) -> i32 {
    if args.is_empty() {
        eprintln!("fsh: extract: usage: extract ARCHIVE...");
        return 2;
    }
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).to_string_lossy().into_owned();
    let mut code = 0;
    for arg in args {
        let full = resolve_path(arg).to_string_lossy().into_owned();
        match crate::archive::extract(&full, &here, &mut || false) {
            Ok(made) => {
                let slash = if Path::new(&here).join(&made).is_dir() { "/" } else { "" };
                crate::activity::log_event("extract", &crate::util::base_name(arg), &format!("→ {}{}", made, slash));
                let _ = writeln!(out, "Extracted: {}  →  {}{}", arg, made, slash);
            }
            Err(e) => {
                eprintln!("fsh: extract: {}", e);
                code = 1;
            }
        }
    }
    code
}

/// `archive out.zip a b`: packs files and folders into a new archive. The
/// ending of the name decides the format.
fn archive(args: &[String], out: &mut dyn Write) -> i32 {
    let Some((dest, items)) = args.split_first().filter(|(_, items)| !items.is_empty()) else {
        eprintln!("fsh: archive: usage: archive NAME.zip FILE...  (also .tar.gz, .tar.xz, .7z)");
        return 2;
    };
    if let Some(gone) = items.iter().find(|item| !crate::util::path_exists(item)) {
        eprintln!("fsh: archive: {}: No such file or directory", gone);
        return 1;
    }
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")).to_string_lossy().into_owned();
    let full = resolve_path(dest).to_string_lossy().into_owned();
    match crate::archive::create(&full, &here, items, &mut || false) {
        Ok(()) => {
            let count = items.len();
            let plural = if count > 1 { "s" } else { "" };
            crate::activity::log_event("archive", &crate::util::base_name(dest), &format!("{} item{}", count, plural));
            let _ = writeln!(out, "Archived: {} item{}  →  {}", count, plural, dest);
            0
        }
        Err(e) => {
            eprintln!("fsh: archive: {}", e);
            1
        }
    }
}

/// The `z` builtin: goes to a folder the shell has been in before, by a few
/// letters of its name. `z` alone shows the likely folders to pick from,
/// `z -l words` lists the matches, and a real path works as with `cd`.
fn z(args: &[String], out: &mut dyn Write) -> i32 {
    if args.first().map(|a| a.as_str()) == Some("-l") {
        for path in crate::dirs::find(&args[1..]) {
            let _ = writeln!(out, "{}", crate::util::homify(&path));
        }
        return 0;
    }

    if args.is_empty() {
        let folders = crate::dirs::likely();
        if !term::is_tty(libc::STDIN_FILENO) || !term::is_tty(libc::STDOUT_FILENO) {
            for path in folders {
                let _ = writeln!(out, "{}", crate::util::homify(&path));
            }
            return 0;
        }
        if folders.is_empty() {
            eprintln!("fsh: z: no folders known yet; they are learned as you move around");
            return 1;
        }
        let shown: Vec<String> = folders.iter().map(|p| crate::util::homify(p)).collect();
        let _ = out.flush();
        return match crate::picker::show(&shown) {
            crate::picker::PickerResult::Selected(chosen) => {
                let index = shown.iter().position(|s| *s == chosen).unwrap_or(0);
                change_dir(&folders[index])
            }
            _ => 0,
        };
    }

    // Something that is a folder as it stands is not looked up.
    if args.len() == 1 {
        let arg = args[0].as_str();
        if arg == "-" || arg == "~" || resolve_path(arg).is_dir() {
            return cd(args, out);
        }
    }

    // Tab completion puts the folder it found after the words that were typed.
    if let Some(last) = args.last().filter(|a| args.len() > 1 && a.starts_with('/')) {
        if Path::new(last).is_dir() {
            return cd(&[last.clone()], out);
        }
    }

    match crate::dirs::find(args).first() {
        Some(path) => {
            let code = change_dir(path);
            if code == 0 {
                let _ = writeln!(out, "{}", crate::util::homify(path));
            }
            code
        }
        None => {
            eprintln!("fsh: z: no match for: {}", args.join(" "));
            1
        }
    }
}

/// Changes the working directory and keeps PWD/OLDPWD in step. Returns the
/// exit status.
pub fn change_dir(target: &str) -> i32 {
    let previous = std::env::current_dir().ok();
    match std::env::set_current_dir(target) {
        Ok(()) => {
            // Keep PWD/OLDPWD in step for programs that read them.
            if let Some(prev) = &previous {
                std::env::set_var("OLDPWD", prev);
            }
            if let Ok(now) = std::env::current_dir() {
                if let Some(prev) = &previous {
                    crate::dirs::moved(&prev.to_string_lossy(), &now.to_string_lossy());
                }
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

/// What `echo` prints. `-n` leaves out the newline, `-e` turns on the
/// backslash escapes and `-E` turns them off again; anything else, and
/// everything after the first word that is not an option, is text.
fn echo_text(args: &[String]) -> String {
    let mut newline = true;
    let mut escapes = false;
    let mut rest = args;
    while let Some(arg) = rest.first() {
        let flags = match arg.strip_prefix('-') {
            Some(f) if !f.is_empty() && f.chars().all(|c| matches!(c, 'n' | 'e' | 'E')) => f,
            _ => break,
        };
        for c in flags.chars() {
            match c {
                'n' => newline = false,
                'e' => escapes = true,
                _ => escapes = false,
            }
        }
        rest = &rest[1..];
    }

    let text = rest.join(" ");
    let mut out = String::new();
    if escapes {
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('a') => out.push('\x07'),
                Some('b') => out.push('\x08'),
                Some('e') => out.push('\x1b'),
                Some('f') => out.push('\x0c'),
                Some('v') => out.push('\x0b'),
                Some('\\') => out.push('\\'),
                // `\c` ends the output right there, newline included.
                Some('c') => return out,
                Some(kind @ ('0' | 'x')) => {
                    let (radix, max) = if kind == '0' { (8, 3) } else { (16, 2) };
                    let mut value = 0u32;
                    let mut digits = 0;
                    while digits < max {
                        match chars.peek().and_then(|d| d.to_digit(radix)) {
                            Some(d) => {
                                value = value * radix + d;
                                digits += 1;
                                chars.next();
                            }
                            None => break,
                        }
                    }
                    if kind == 'x' && digits == 0 {
                        out.push_str("\\x");
                    } else if let Some(ch) = char::from_u32(value) {
                        out.push(ch);
                    }
                }
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        }
    } else {
        out = text;
    }
    if newline {
        out.push('\n');
    }
    out
}

/// `umask` prints the mask for new files, `umask 022` sets it.
fn umask(args: &[String], out: &mut dyn Write) -> i32 {
    match args.first() {
        None => {
            // The only way to read it is to set it, so it is put straight back.
            let current = unsafe { libc::umask(0) };
            unsafe { libc::umask(current) };
            let _ = writeln!(out, "{:04o}", current);
            0
        }
        Some(arg) => match u32::from_str_radix(arg, 8) {
            Ok(mask) if mask <= 0o777 => {
                unsafe { libc::umask(mask as libc::mode_t) };
                0
            }
            _ => {
                eprintln!("fsh: umask: {}: octal number out of range", arg);
                1
            }
        },
    }
}

/// `command -v name` says what `name` would run: the alias, the builtin's
/// name, or the path of the program. `command name ...`, which runs the
/// program past any alias and the file browser, is done by the executor.
fn command_v(args: &[String], sh: &Shell, out: &mut dyn Write) -> i32 {
    let Some(flag) = args.first() else {
        return 0;
    };
    if flag != "-v" && flag != "-V" {
        eprintln!("fsh: command: {}: invalid option", flag);
        return 2;
    }
    let mut code = 0;
    for name in &args[1..] {
        if let Some(value) = aliases::get(&sh.aliases, name) {
            let _ = writeln!(out, "alias {}='{}'", name, value);
        } else if BUILTIN_NAMES.contains(&name.as_str()) {
            let _ = writeln!(out, "{}", name);
        } else if name.contains('/') && crate::exec_cache::is_executable(Path::new(name)) {
            let _ = writeln!(out, "{}", name);
        } else if let Some(full) = find_in_path(name) {
            let _ = writeln!(out, "{}", full.display());
        } else {
            code = 1;
        }
    }
    code
}

/// The command history as numbered lines, oldest first; `history 10` gives
/// the last ten.
fn history_text(args: &[String], sh: &Shell, out: &mut dyn Write) -> i32 {
    let total = sh.history.len();
    let count = match args.first() {
        None => total,
        Some(arg) => match arg.parse::<usize>() {
            Ok(n) => n.min(total),
            Err(_) => {
                eprintln!("fsh: history: {}: numeric argument required", arg);
                return 1;
            }
        },
    };
    // The list is kept newest first.
    for (i, entry) in sh.history[..count].iter().enumerate().rev() {
        let _ = writeln!(out, "{:>5}  {}", total - i, entry.cmd);
    }
    0
}

/// The program `name` would start, looked up the way the system does.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return crate::exec_cache::is_executable(&path).then_some(path);
    }
    find_in_path(name).filter(|p| crate::exec_cache::is_executable(p))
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

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn echo_options_and_escapes() {
        assert_eq!(echo_text(&words(&["a", "b"])), "a b\n");
        assert_eq!(echo_text(&words(&["-n", "a"])), "a");
        assert_eq!(echo_text(&words(&["-e", "a\\tb\\n"])), "a\tb\n\n");
        assert_eq!(echo_text(&words(&["-ne", "x\\x41\\0101"])), "xAA");
        assert_eq!(echo_text(&words(&["-e", "one\\ctwo"])), "one");
        // Without -e a backslash is only a backslash.
        assert_eq!(echo_text(&words(&["a\\nb"])), "a\\nb\n");
        // Not options: printed as they are.
        assert_eq!(echo_text(&words(&["-x", "a"])), "-x a\n");
        assert_eq!(echo_text(&words(&["-"])), "-\n");
        assert_eq!(echo_text(&words(&["a", "-n"])), "a -n\n");
    }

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
