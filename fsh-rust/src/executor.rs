//! Runs parsed statements (port of executor.ts).
//!
//! Differences from the TypeScript version, all deliberate:
//! - Redirects also apply to builtins.
//! - A redirect that cannot be opened cancels the command (exit 1).
//! - Errors go to stderr; exit codes follow POSIX (127 not found, 126 not
//!   executable, 128+N when killed by signal N).
//! - No PTY layer. Node needed one to hand the terminal to vim, ssh and
//!   friends; a native process simply lets the child inherit the terminal.

use crate::builtins;
use crate::parser::{Command, Pipeline, RedirOp, Seg, Statement, Word};
use crate::shell::{home_dir, Shell};
use crate::term;
use crate::util::io_error_text;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::process::{Child, Command as OsCommand, Stdio};

pub fn execute(stmt: &Statement, sh: &mut Shell) {
    match stmt {
        Statement::Pipeline(p) => run_pipeline(p, sh),
        Statement::Seq(left, right) => {
            execute(left, sh);
            execute(right, sh);
        }
        Statement::And(left, right) => {
            execute(left, sh);
            if sh.last_exit == 0 {
                execute(right, sh);
            }
        }
        Statement::Or(left, right) => {
            execute(left, sh);
            if sh.last_exit != 0 {
                execute(right, sh);
            }
        }
    }
}

/// Expands a word. Returns None when an unquoted word expands to nothing
/// (for example an unset variable), in which case the word is dropped.
fn expand_word(word: &Word, sh: &Shell) -> Option<String> {
    let mut s = String::new();
    for seg in &word.segs {
        match seg {
            Seg::Lit(text) => s.push_str(text),
            Seg::Var(name) if name == "?" => s.push_str(&sh.last_exit.to_string()),
            Seg::Var(name) => s.push_str(&std::env::var(name).unwrap_or_default()),
            Seg::Home => s.push_str(&home_dir()),
        }
    }
    if s.is_empty() && !word.quoted {
        None
    } else {
        Some(s)
    }
}

fn expand_argv(cmd: &Command, sh: &Shell) -> Vec<String> {
    cmd.words
        .iter()
        .filter_map(|w| expand_word(w, sh))
        .collect()
}

struct Redirs {
    stdin: Option<File>,
    stdout: Option<File>,
}

/// Opens every redirect in order; the last one of each kind wins. Prints the
/// error and returns Err when a file cannot be opened.
fn open_redirs(cmd: &Command, sh: &Shell) -> Result<Redirs, ()> {
    let mut redirs = Redirs {
        stdin: None,
        stdout: None,
    };

    for r in &cmd.redirects {
        let path = match expand_word(&r.file, sh) {
            Some(p) => p,
            None => {
                eprintln!("fsh: ambiguous redirect");
                return Err(());
            }
        };
        let opened = match r.op {
            RedirOp::In => File::open(&path),
            RedirOp::Out => File::create(&path),
            RedirOp::Append => OpenOptions::new().append(true).create(true).open(&path),
        };
        match opened {
            Ok(file) => match r.op {
                RedirOp::In => redirs.stdin = Some(file),
                _ => redirs.stdout = Some(file),
            },
            Err(e) => {
                eprintln!("fsh: {}: {}", path, io_error_text(&e));
                return Err(());
            }
        }
    }

    Ok(redirs)
}

fn report_spawn_error(name: &str, e: &io::Error) -> i32 {
    match e.kind() {
        io::ErrorKind::NotFound => {
            eprintln!("fsh: {}: command not found", name);
            127
        }
        io::ErrorKind::PermissionDenied => {
            eprintln!("fsh: {}: Permission denied", name);
            126
        }
        _ => {
            eprintln!("fsh: {}: {}", name, io_error_text(e));
            126
        }
    }
}

/// Waits for a child and returns its exit status.
fn wait_pid(pid: i32) -> i32 {
    loop {
        let mut status: libc::c_int = 0;
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) };
        if r < 0 {
            if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return 1;
        }
        if libc::WIFSTOPPED(status) {
            // No job control: a child that stops itself (vim's :suspend, for
            // example) would hang the shell forever, so resume it right away.
            unsafe { libc::kill(pid, libc::SIGCONT) };
            continue;
        }
        if libc::WIFEXITED(status) {
            return libc::WEXITSTATUS(status);
        }
        if libc::WIFSIGNALED(status) {
            let sig = libc::WTERMSIG(status);
            if sig == libc::SIGINT && term::is_tty(libc::STDOUT_FILENO) {
                let _ = io::stdout().write_all(b"\n");
            }
            return 128 + sig;
        }
    }
}

/// Collects finished background jobs so they do not linger as zombies.
pub fn reap_background(sh: &mut Shell) {
    sh.background.retain(|&pid| {
        let mut status: libc::c_int = 0;
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        r == 0
    });
}

fn show_cursor() {
    if term::is_tty(libc::STDOUT_FILENO) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[?25h");
        let _ = out.flush();
    }
}

fn spawn(argv: &[String], stdin: Stdio, stdout: Stdio) -> io::Result<Child> {
    OsCommand::new(&argv[0])
        .args(&argv[1..])
        .stdin(stdin)
        .stdout(stdout)
        .spawn()
}

fn run_pipeline(pipeline: &Pipeline, sh: &mut Shell) {
    if pipeline.commands.len() == 1 {
        run_single(&pipeline.commands[0], pipeline.background, sh);
    } else {
        run_multi(pipeline, sh);
    }
}

fn run_single(cmd: &Command, background: bool, sh: &mut Shell) {
    let argv = expand_argv(cmd, sh);
    let redirs = match open_redirs(cmd, sh) {
        Ok(r) => r,
        Err(()) => {
            sh.last_exit = 1;
            return;
        }
    };
    if argv.is_empty() {
        sh.last_exit = 0;
        return;
    }

    if builtins::handles(&argv, redirs.stdout.is_some()) {
        let _ = io::stdout().flush();
        let code = match redirs.stdout {
            Some(mut file) => builtins::run(&argv[0], &argv[1..], sh, &mut file),
            None => {
                let stdout = io::stdout();
                let mut lock = stdout.lock();
                let code = builtins::run(&argv[0], &argv[1..], sh, &mut lock);
                let _ = lock.flush();
                code
            }
        };
        sh.last_exit = code;
        return;
    }

    let stdin = match redirs.stdin {
        Some(file) => Stdio::from(file),
        None if background => Stdio::null(),
        None => Stdio::inherit(),
    };
    let stdout = match redirs.stdout {
        Some(file) => Stdio::from(file),
        None => Stdio::inherit(),
    };

    match spawn(&argv, stdin, stdout) {
        Ok(child) => {
            let pid = child.id() as i32;
            if background {
                println!("[{}]", pid);
                sh.background.push(pid);
                sh.last_exit = 0;
            } else {
                sh.last_exit = wait_pid(pid);
                show_cursor();
            }
        }
        Err(e) => sh.last_exit = report_spawn_error(&argv[0], &e),
    }
}

fn run_multi(pipeline: &Pipeline, sh: &mut Shell) {
    let count = pipeline.commands.len();
    let mut pids: Vec<i32> = Vec::new();
    // Keeps the Child handles alive until every stage has been waited for.
    let mut children: Vec<Child> = Vec::new();
    let mut prev_stdout: Option<std::process::ChildStdout> = None;
    let mut last_pid: Option<i32> = None;
    let mut last_code = 0;

    for (i, cmd) in pipeline.commands.iter().enumerate() {
        let is_first = i == 0;
        let is_last = i == count - 1;
        let upstream = prev_stdout.take();

        let argv = expand_argv(cmd, sh);
        let redirs = match open_redirs(cmd, sh) {
            Ok(r) => r,
            Err(()) => {
                if is_last {
                    last_code = 1;
                }
                continue;
            }
        };
        if argv.is_empty() {
            continue;
        }

        let stdin = match (redirs.stdin, upstream) {
            (Some(file), _) => Stdio::from(file),
            (None, Some(pipe)) => Stdio::from(pipe),
            (None, None) if is_first && !pipeline.background => Stdio::inherit(),
            (None, None) => Stdio::null(),
        };
        let stdout = match redirs.stdout {
            Some(file) => Stdio::from(file),
            None if is_last => Stdio::inherit(),
            None => Stdio::piped(),
        };

        match spawn(&argv, stdin, stdout) {
            Ok(mut child) => {
                let pid = child.id() as i32;
                prev_stdout = child.stdout.take();
                pids.push(pid);
                if is_last {
                    last_pid = Some(pid);
                }
                children.push(child);
            }
            Err(e) => {
                let code = report_spawn_error(&argv[0], &e);
                if is_last {
                    last_code = code;
                }
            }
        }
    }
    drop(prev_stdout);

    if pipeline.background {
        if let Some(pid) = last_pid.or(pids.last().copied()) {
            println!("[{}]", pid);
        }
        sh.background.extend(pids);
        sh.last_exit = 0;
        return;
    }

    for pid in pids {
        let code = wait_pid(pid);
        if Some(pid) == last_pid {
            last_code = code;
        }
    }
    drop(children);

    sh.last_exit = last_code;
    show_cursor();
}

/// Runs a program in the foreground with the terminal, outside any pipeline.
/// Returns its exit status.
pub fn run_program(argv: &[String]) -> i32 {
    match spawn(argv, Stdio::inherit(), Stdio::inherit()) {
        Ok(child) => {
            let code = wait_pid(child.id() as i32);
            show_cursor();
            code
        }
        Err(e) => report_spawn_error(&argv[0], &e),
    }
}
