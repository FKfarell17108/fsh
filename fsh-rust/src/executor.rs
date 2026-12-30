//! Runs parsed statements (port of executor.ts).
//!
//! Differences from the TypeScript version, all deliberate:
//! - Redirects also apply to builtins.
//! - A redirect that cannot be opened cancels the command (exit 1).
//! - Errors go to stderr; exit codes follow POSIX (127 not found, 126 not
//!   executable, 128+N when killed by signal N).
//! - No PTY layer. Node needed one to hand the terminal to vim, ssh and
//!   friends; a native process simply lets the child inherit the terminal.
//!
//! Not in the TypeScript version at all:
//! - Wildcards, `$(command)`, `${NAME}`, `NAME=value command`.
//! - Redirecting stderr: `2>`, `2>>`, `2>&1`, `>&2`, `&>`.
//! - Job control: at a terminal every pipeline runs in its own process
//!   group, Ctrl+Z stops it, and `jobs`, `fg`, `bg` and `kill %N` manage it.
//!
//! Every variable is an environment variable: `NAME=value` on its own sets
//! one, exactly like `export NAME=value`.

use crate::builtins;
use crate::glob::{self, Pat};
use crate::parser::{Command, Pipeline, RedirOp, Seg, Statement, Word};
use crate::shell::{home_dir, Job, JobState, Shell};
use crate::term;
use crate::util::io_error_text;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command as OsCommand, Stdio};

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

// --- Expansion -------------------------------------------------------------

fn var_value(name: &str, sh: &Shell) -> String {
    match name {
        "?" => sh.last_exit.to_string(),
        "$" => std::process::id().to_string(),
        "!" if sh.last_bg_pid > 0 => sh.last_bg_pid.to_string(),
        "!" => String::new(),
        "0" => sh.arg0.clone(),
        "#" => sh.params.len().to_string(),
        "@" | "*" => sh.params.join(" "),
        _ if name.chars().all(|c| c.is_ascii_digit()) => name
            .parse::<usize>()
            .ok()
            .and_then(|n| sh.params.get(n.wrapping_sub(1)))
            .cloned()
            .unwrap_or_default(),
        _ => std::env::var(name).unwrap_or_default(),
    }
}

/// Runs the text of a `$(...)` in a shell of its own and returns what it
/// printed, without the trailing newlines.
fn substitute(text: &str) -> String {
    // This very program, even if the file on disk was replaced meanwhile.
    let output = OsCommand::new("/proc/self/exe")
        .arg("-c")
        .arg(text)
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output();
    match output {
        Ok(out) => String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string(),
        Err(e) => {
            eprintln!("fsh: command substitution: {}", io_error_text(&e));
            String::new()
        }
    }
}

/// The text of a segment that is neither a wildcard nor a substitution.
fn plain_text(seg: &Seg, sh: &Shell) -> String {
    match seg {
        Seg::Lit(text) => text.clone(),
        Seg::Var(name) => var_value(name, sh),
        Seg::VarOr(name, default) => {
            let value = var_value(name, sh);
            if value.is_empty() {
                default.clone()
            } else {
                value
            }
        }
        Seg::Home => home_dir(),
        Seg::Wild(c) => c.to_string(),
        Seg::Cmd(text, _) => substitute(text),
    }
}

/// Expands a word to one string: no wildcards, no splitting. Used for the
/// value of `NAME=value`.
fn expand_text(word: &Word, sh: &Shell) -> String {
    word.segs.iter().map(|seg| plain_text(seg, sh)).collect()
}

/// Expands a word into the arguments it stands for: usually one, none for an
/// unquoted word that expands to nothing, several for a wildcard that matches
/// or an unquoted `$(...)` that printed several words.
fn expand_fields(word: &Word, sh: &Shell) -> Vec<String> {
    // `$@` on its own is each parameter as its own argument, none if empty.
    if let [Seg::Var(name)] = word.segs.as_slice() {
        if name == "@" {
            return sh.params.clone();
        }
    }
    let mut fields: Vec<Vec<Pat>> = vec![Vec::new()];
    for seg in &word.segs {
        let last = fields.len() - 1;
        match seg {
            Seg::Wild('*') => fields[last].push(Pat::Star),
            Seg::Wild('?') => fields[last].push(Pat::Any),
            Seg::Wild(_) => fields[last].push(Pat::Open),
            Seg::Cmd(text, false) => {
                for (i, piece) in substitute(text).split_whitespace().enumerate() {
                    if i > 0 {
                        fields.push(Vec::new());
                    }
                    let last = fields.len() - 1;
                    fields[last].extend(piece.chars().map(Pat::Char));
                }
            }
            seg => fields[last].extend(plain_text(seg, sh).chars().map(Pat::Char)),
        }
    }

    let mut out = Vec::new();
    for field in &fields {
        let found = glob::expand(field);
        if found.is_empty() {
            out.push(glob::text(field));
        } else {
            out.extend(found);
        }
    }
    if out.len() == 1 && out[0].is_empty() && !word.quoted {
        out.clear();
    }
    out
}

fn expand_argv(cmd: &Command, sh: &Shell) -> Vec<String> {
    cmd.words.iter().flat_map(|w| expand_fields(w, sh)).collect()
}

// --- Redirects -------------------------------------------------------------

/// Where one of the two output streams of a command goes.
enum Out {
    /// Where it would go without a redirect: for stdout the terminal or the
    /// next stage of the pipeline, for stderr the shell's stderr.
    Default,
    File(File),
    /// Where the other stream would go without a redirect (`2>&1`, `>&2`).
    Other,
}

struct Redirs {
    stdin: Option<File>,
    stdout: Out,
    stderr: Out,
}

/// Opens every redirect in order; the last one of each kind wins. Prints the
/// error and returns Err when a file cannot be opened.
fn open_redirs(cmd: &Command, sh: &Shell) -> Result<Redirs, ()> {
    let mut redirs = Redirs {
        stdin: None,
        stdout: Out::Default,
        stderr: Out::Default,
    };

    for r in &cmd.redirects {
        if let RedirOp::DupOut(target) = r.op {
            if target == r.fd {
                continue;
            }
            let source = if target == 1 { &redirs.stdout } else { &redirs.stderr };
            let copy = match source {
                Out::Default => Out::Other,
                Out::Other => Out::Default,
                Out::File(file) => match file.try_clone() {
                    Ok(clone) => Out::File(clone),
                    Err(e) => {
                        eprintln!("fsh: {}", io_error_text(&e));
                        return Err(());
                    }
                },
            };
            if r.fd == 1 {
                redirs.stdout = copy;
            } else {
                redirs.stderr = copy;
            }
            continue;
        }

        let mut targets = expand_fields(&r.file, sh);
        if targets.len() != 1 {
            eprintln!("fsh: ambiguous redirect");
            return Err(());
        }
        let path = targets.remove(0);
        let opened = match r.op {
            RedirOp::In => File::open(&path),
            RedirOp::Append => OpenOptions::new().append(true).create(true).open(&path),
            _ => File::create(&path),
        };
        match opened {
            Ok(file) => match (r.op, r.fd) {
                (RedirOp::In, _) => redirs.stdin = Some(file),
                (_, 2) => redirs.stderr = Out::File(file),
                _ => redirs.stdout = Out::File(file),
            },
            Err(e) => {
                eprintln!("fsh: {}: {}", path, io_error_text(&e));
                return Err(());
            }
        }
    }

    Ok(redirs)
}

/// A second handle on descriptor `fd` that is closed in the programs the
/// shell starts.
fn dup_fd(fd: i32) -> io::Result<OwnedFd> {
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if copy < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(copy) })
    }
}

/// A pipe as (read end, write end).
fn make_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as libc::c_int; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Stdout and stderr for one stage. `pipe` is the write end towards the next
/// stage, when there is one.
fn output_stdio(stdout: Out, stderr: Out, pipe: Option<&OwnedFd>) -> io::Result<(Stdio, Stdio)> {
    let out = match stdout {
        Out::Default => match pipe {
            Some(write_end) => Stdio::from(write_end.try_clone()?),
            None => Stdio::inherit(),
        },
        Out::File(file) => Stdio::from(file),
        Out::Other => Stdio::from(dup_fd(libc::STDERR_FILENO)?),
    };
    let err = match stderr {
        Out::Default => Stdio::inherit(),
        Out::File(file) => Stdio::from(file),
        Out::Other => match pipe {
            Some(write_end) => Stdio::from(write_end.try_clone()?),
            None => Stdio::from(dup_fd(libc::STDOUT_FILENO)?),
        },
    };
    Ok((out, err))
}

/// Points the shell's own stderr somewhere else until dropped, so that the
/// messages of a builtin follow its redirect.
struct StderrSwap {
    saved: Option<OwnedFd>,
}

impl StderrSwap {
    fn to(target: i32) -> StderrSwap {
        let _ = io::stderr().flush();
        let saved = dup_fd(libc::STDERR_FILENO).ok();
        if saved.is_some() {
            unsafe { libc::dup2(target, libc::STDERR_FILENO) };
        }
        StderrSwap { saved }
    }
}

impl Drop for StderrSwap {
    fn drop(&mut self) {
        if let Some(saved) = self.saved.take() {
            let _ = io::stderr().flush();
            unsafe { libc::dup2(saved.as_raw_fd(), libc::STDERR_FILENO) };
        }
    }
}

// --- Starting programs -----------------------------------------------------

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

fn show_cursor() {
    if term::is_tty(libc::STDOUT_FILENO) {
        let mut out = io::stdout();
        let _ = out.write_all(b"\x1b[?25h");
        let _ = out.flush();
    }
}

struct Launch<'a> {
    argv: &'a [String],
    envs: Vec<(String, String)>,
    stdin: Stdio,
    stdout: Stdio,
    stderr: Stdio,
}

/// Starts a program and returns its process id.
///
/// `group` is None to leave the program in the shell's process group, or the
/// group to join (0 for a new one) and whether that group gets the terminal.
fn spawn(launch: Launch, group: Option<(i32, bool)>) -> io::Result<i32> {
    let mut cmd = OsCommand::new(&launch.argv[0]);
    cmd.args(&launch.argv[1..])
        .envs(launch.envs)
        .stdin(launch.stdin)
        .stdout(launch.stdout)
        .stderr(launch.stderr);

    if let Some((pgid, foreground)) = group {
        let tty = term::tty_fd();
        // Runs in the new process just before the program starts.
        unsafe {
            cmd.pre_exec(move || {
                libc::setpgid(0, pgid);
                if foreground && tty >= 0 {
                    // Take the terminal here too, so the program cannot run
                    // before the shell has handed it over.
                    libc::signal(libc::SIGTTOU, libc::SIG_IGN);
                    libc::tcsetpgrp(tty, libc::getpgrp());
                }
                // The shell ignores these; a program must not inherit that.
                for sig in [libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU] {
                    libc::signal(sig, libc::SIG_DFL);
                }
                Ok(())
            });
        }
    }

    let pid = cmd.spawn()?.id() as i32;
    if let Some((pgid, _)) = group {
        // Set from this side as well; whichever runs first wins the race.
        unsafe { libc::setpgid(pid, if pgid == 0 { pid } else { pgid }) };
    }
    Ok(pid)
}

// --- Waiting ---------------------------------------------------------------

enum Wait {
    Done { code: i32, signaled: bool },
    /// Stopped by the given signal (Ctrl+Z sends SIGTSTP).
    Stopped(i32),
}

/// Exit status for a `waitpid` status of a process that has ended.
fn exit_code(status: libc::c_int) -> i32 {
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else {
        128 + libc::WTERMSIG(status)
    }
}

/// Records that `pid` of `job` ended with `status`.
fn mark_ended(job: &mut Job, pid: i32, status: libc::c_int) {
    job.pids.retain(|&p| p != pid);
    if pid == job.last_pid {
        job.last_code = exit_code(status);
    }
}

/// Waits until every process of the job has ended, or the job is stopped.
fn wait_job(job: &mut Job, job_control: bool) -> Wait {
    let mut signaled = false;
    let mut interrupted = false;

    while !job.pids.is_empty() {
        let target = if job.pgid > 0 { -job.pgid } else { job.pids[0] };
        let mut status: libc::c_int = 0;
        let pid = unsafe { libc::waitpid(target, &mut status, libc::WUNTRACED) };
        if pid < 0 {
            if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            job.pids.clear();
            break;
        }
        if libc::WIFSTOPPED(status) {
            if job_control && job.pgid > 0 {
                collect_stops(job);
                return Wait::Stopped(libc::WSTOPSIG(status));
            }
            // Without job control a stopped program would hang the shell
            // forever, so it is resumed right away.
            unsafe { libc::kill(pid, libc::SIGCONT) };
            continue;
        }
        if libc::WIFSIGNALED(status) {
            signaled = true;
            interrupted |= libc::WTERMSIG(status) == libc::SIGINT;
        }
        mark_ended(job, pid, status);
    }

    if interrupted && term::is_tty(libc::STDOUT_FILENO) {
        // Ctrl+C leaves the cursor after "^C"; start the prompt on a new line.
        let _ = io::stdout().write_all(b"\n");
    }
    Wait::Done { code: job.last_code, signaled }
}

/// After one process of a job stopped, takes in the stop reports of the
/// others, so that they are not mistaken for a new stop after `fg`.
fn collect_stops(job: &mut Job) {
    if job.pids.len() < 2 {
        return;
    }
    for _ in 0..10 {
        loop {
            let mut status: libc::c_int = 0;
            let pid = unsafe { libc::waitpid(-job.pgid, &mut status, libc::WNOHANG | libc::WUNTRACED) };
            if pid <= 0 {
                break;
            }
            if !libc::WIFSTOPPED(status) {
                mark_ended(job, pid, status);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn announce(job: &Job, state: &str) {
    println!("[{}]+  {:<10}  {}", job.id, state, job.cmd);
}

/// Waits for a job that owns the terminal, then takes the terminal back.
/// `shell_modes` are the terminal settings to return to; `resumed` is true
/// for a job continued with `fg`.
fn wait_foreground(mut job: Job, shell_modes: Option<libc::termios>, resumed: bool, sh: &mut Shell) -> i32 {
    let outcome = wait_job(&mut job, sh.job_control);
    let job_modes = term::terminal_modes();
    if sh.job_control {
        term::take_terminal();
    }
    // A program that exits normally leaves the settings as it wants them
    // (`stty`); one that was stopped or killed had no chance to tidy up.
    let restore = |modes: &Option<libc::termios>| {
        if let Some(modes) = modes {
            term::set_terminal_modes(modes);
        }
    };

    match outcome {
        Wait::Done { code, signaled } => {
            if signaled || resumed {
                restore(&shell_modes);
            }
            code
        }
        Wait::Stopped(sig) => {
            restore(&shell_modes);
            job.state = JobState::Stopped;
            job.modes = job_modes;
            println!();
            announce(&job, "Stopped");
            sh.jobs.push(job);
            128 + sig
        }
    }
}

/// Takes in finished and stopped background jobs, and reports them when job
/// control is on. Called before every prompt.
pub fn reap_background(sh: &mut Shell) {
    let mut i = 0;
    while i < sh.jobs.len() {
        let job = &mut sh.jobs[i];
        let was_stopped = job.state == JobState::Stopped;
        for pid in job.pids.clone() {
            let mut status: libc::c_int = 0;
            let flags = libc::WNOHANG | libc::WUNTRACED | libc::WCONTINUED;
            let r = unsafe { libc::waitpid(pid, &mut status, flags) };
            if r == 0 {
                continue;
            }
            if r < 0 {
                // Not ours any more; nothing further will be reported.
                job.pids.retain(|&p| p != pid);
            } else if libc::WIFSTOPPED(status) {
                job.state = JobState::Stopped;
            } else if libc::WIFCONTINUED(status) {
                job.state = JobState::Running;
            } else {
                mark_ended(job, pid, status);
            }
        }

        if job.pids.is_empty() {
            let job = sh.jobs.remove(i);
            if sh.job_control {
                let state = match job.last_code {
                    0 => "Done".to_string(),
                    130 => "Interrupt".to_string(),
                    137 => "Killed".to_string(),
                    143 => "Terminated".to_string(),
                    code => format!("Exit {}", code),
                };
                announce(&job, &state);
            }
            continue;
        }
        if sh.job_control && !was_stopped && job.state == JobState::Stopped {
            announce(job, "Stopped");
        }
        i += 1;
    }
}

// --- Pipelines -------------------------------------------------------------

fn run_pipeline(pipeline: &Pipeline, sh: &mut Shell) {
    // Expand every stage once, up front: a `$(...)` must not run twice.
    let stages: Vec<(Vec<String>, &Command)> = pipeline
        .commands
        .iter()
        .map(|cmd| (expand_argv(cmd, sh), cmd))
        .collect();

    // `command name ...` runs `name` itself: an alias was not expanded
    // (the word after `command` is not where a command starts), and `ls`
    // and `dir` are the system programs, not the file browser.
    let mut stages = stages;
    let mut plain = false;
    for (argv, _) in stages.iter_mut() {
        while argv.len() > 1 && argv[0] == "command" && !argv[1].starts_with('-') {
            argv.remove(0);
            plain = true;
        }
    }

    if let [(argv, cmd)] = stages.as_slice() {
        if argv.is_empty() {
            run_assignments(cmd, sh);
            return;
        }
        let browser = plain && matches!(argv[0].as_str(), "ls" | "dir");
        if !browser && run_builtin(argv, cmd, sh) {
            return;
        }
    }
    run_job(&stages, pipeline.background, sh);
}

/// A command without a command name: `NAME=value`, a bare redirect, or both.
fn run_assignments(cmd: &Command, sh: &mut Shell) {
    // A bare `> file` still creates the file.
    if open_redirs(cmd, sh).is_err() {
        sh.last_exit = 1;
        return;
    }
    for (name, value) in &cmd.assigns {
        std::env::set_var(name, expand_text(value, sh));
    }
    sh.last_exit = 0;
}

/// Runs the command inside the shell when it is a builtin. Returns false
/// when it is not one.
fn run_builtin(argv: &[String], cmd: &Command, sh: &mut Shell) -> bool {
    let redirs = match open_redirs(cmd, sh) {
        Ok(r) => r,
        Err(()) => {
            sh.last_exit = 1;
            return true;
        }
    };
    if !builtins::handles(argv, !matches!(redirs.stdout, Out::Default)) {
        return false;
    }

    // `NAME=value builtin` sets the variable for this one command.
    let saved: Vec<(String, Option<String>)> = cmd
        .assigns
        .iter()
        .map(|(name, value)| {
            let previous = std::env::var(name).ok();
            std::env::set_var(name, expand_text(value, sh));
            (name.clone(), previous)
        })
        .collect();

    let _ = io::stdout().flush();
    let _stderr = match &redirs.stderr {
        Out::Default => None,
        Out::File(file) => Some(StderrSwap::to(file.as_raw_fd())),
        Out::Other => Some(StderrSwap::to(libc::STDOUT_FILENO)),
    };
    let code = if argv[0] == "exec" {
        exec_program(&argv[1..], redirs.stdin, redirs.stdout, sh.job_control)
    } else {
        run_builtin_with(argv, redirs.stdout, sh)
    };

    for (name, previous) in saved {
        match previous {
            Some(value) => std::env::set_var(&name, value),
            None => std::env::remove_var(&name),
        }
    }
    sh.last_exit = code;
    true
}

/// `exec program ...`: the program takes the place of the shell. Only comes
/// back when it could not be started.
fn exec_program(argv: &[String], stdin: Option<File>, stdout: Out, job_control: bool) -> i32 {
    let Some(name) = argv.first() else {
        return 0;
    };
    // Looked up first: once the shell has let go of its signal handling and
    // its output, there is little left to come back to.
    let Some(program) = builtins::find_program(name) else {
        let missing = if name.contains('/') { !std::path::Path::new(name).exists() } else { true };
        if missing {
            eprintln!("fsh: exec: {}: not found", name);
            return 127;
        }
        eprintln!("fsh: exec: {}: Permission denied", name);
        return 126;
    };

    let mut cmd = OsCommand::new(&program);
    cmd.arg0(name).args(&argv[1..]);
    if let Some(file) = stdin {
        cmd.stdin(Stdio::from(file));
    }
    match stdout {
        Out::File(file) => {
            cmd.stdout(Stdio::from(file));
        }
        Out::Other => unsafe {
            cmd.pre_exec(|| {
                libc::dup2(libc::STDERR_FILENO, libc::STDOUT_FILENO);
                Ok(())
            });
        },
        Out::Default => {}
    }

    // What the shell ignores stays ignored across exec unless it is undone.
    const OWN: [libc::c_int; 5] = [libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU];
    for sig in OWN {
        unsafe { libc::signal(sig, libc::SIG_DFL) };
    }
    show_cursor();
    let error = cmd.exec();

    term::install_signals();
    if job_control {
        for sig in [libc::SIGTTIN, libc::SIGTTOU] {
            unsafe { libc::signal(sig, libc::SIG_IGN) };
        }
    }
    eprintln!("fsh: exec: {}: {}", name, io_error_text(&error));
    126
}

/// Runs a builtin with its output going where the redirects say.
fn run_builtin_with(argv: &[String], stdout: Out, sh: &mut Shell) -> i32 {
    let code = match stdout {
        Out::File(mut file) => builtins::run_piped(&argv[0], &argv[1..], sh, &mut file),
        Out::Other => builtins::run_piped(&argv[0], &argv[1..], sh, &mut io::stderr()),
        Out::Default => {
            let stdout = io::stdout();
            let mut lock = stdout.lock();
            let code = builtins::run(&argv[0], &argv[1..], sh, &mut lock);
            let _ = lock.flush();
            code
        }
    };
    code
}

/// Starts every stage of a pipeline as one job, then waits for it or leaves
/// it in the background.
fn run_job(stages: &[(Vec<String>, &Command)], background: bool, sh: &mut Shell) {
    let count = stages.len();
    let job_control = sh.job_control;
    let shell_modes = if job_control && !background { term::terminal_modes() } else { None };

    let mut pgid = 0;
    let mut pids: Vec<i32> = Vec::new();
    let mut last_pid = 0;
    let mut last_code = 0;
    // Read end of the pipe from the stage before.
    let mut upstream: Option<OwnedFd> = None;

    for (i, (argv, cmd)) in stages.iter().enumerate() {
        let is_last = i == count - 1;
        let input = upstream.take();
        // Made before anything can fail, so that the next stage reads
        // end-of-file rather than the terminal if this one does not start.
        let mut pipe_out = None;
        if !is_last {
            match make_pipe() {
                Ok((read_end, write_end)) => {
                    upstream = Some(read_end);
                    pipe_out = Some(write_end);
                }
                Err(e) => eprintln!("fsh: pipe: {}", io_error_text(&e)),
            }
        }
        // Records the exit status of a stage that did not start a program.
        let mut finish = |code: i32| {
            if is_last {
                last_code = code;
            }
        };

        let redirs = match open_redirs(cmd, sh) {
            Ok(r) => r,
            Err(()) => {
                finish(1);
                continue;
            }
        };
        if argv.is_empty() {
            continue;
        }

        // A builtin that only prints (`alias | grep x`, `export | sort`)
        // runs here in the shell, and its text is passed down the pipe.
        if builtins::prints_text(&argv[0]) {
            let mut text = Vec::new();
            let _swap = match &redirs.stderr {
                Out::File(file) => Some(StderrSwap::to(file.as_raw_fd())),
                _ => None,
            };
            finish(builtins::run_piped(&argv[0], &argv[1..], sh, &mut text));
            match (redirs.stdout, pipe_out.take()) {
                (Out::File(mut file), _) => {
                    let _ = file.write_all(&text);
                }
                (Out::Other, _) => {
                    let _ = io::stderr().write_all(&text);
                }
                // Written from a thread: a pipe only holds so much, and the
                // reader has not been started yet.
                (Out::Default, Some(write_end)) => {
                    std::thread::spawn(move || {
                        let _ = File::from(write_end).write_all(&text);
                    });
                }
                (Out::Default, None) => {
                    let _ = io::stdout().write_all(&text);
                }
            }
            continue;
        }

        let stdin = match (redirs.stdin, input) {
            (Some(file), _) => Stdio::from(file),
            (None, Some(pipe)) => Stdio::from(pipe),
            (None, None) if i == 0 && !background => Stdio::inherit(),
            (None, None) => Stdio::null(),
        };
        let (stdout, stderr) = match output_stdio(redirs.stdout, redirs.stderr, pipe_out.as_ref()) {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("fsh: {}", io_error_text(&e));
                finish(1);
                continue;
            }
        };
        let envs = cmd
            .assigns
            .iter()
            .map(|(name, value)| (name.clone(), expand_text(value, sh)))
            .collect();

        // `copy` and `clipboard` are this shell, started as a small program.
        let own: Vec<String>;
        let argv = match argv[0].as_str() {
            name @ ("copy" | "clipboard") => {
                own = ["/proc/self/exe".to_string(), format!("--internal-{}", name)]
                    .into_iter()
                    .chain(argv[1..].iter().cloned())
                    .collect();
                &own
            }
            _ => argv,
        };
        let launch = Launch { argv, envs, stdin, stdout, stderr };
        match spawn(launch, job_control.then_some((pgid, !background))) {
            Ok(pid) => {
                if job_control && pgid == 0 {
                    pgid = pid;
                }
                pids.push(pid);
                if is_last {
                    last_pid = pid;
                }
            }
            Err(e) => finish(report_spawn_error(&argv[0], &e)),
        }
    }
    drop(upstream);

    let Some(&newest) = pids.last() else {
        // Nothing started; a stage that failed may have taken the terminal.
        if job_control && !background {
            term::take_terminal();
        }
        sh.last_exit = last_code;
        return;
    };

    let cmd = stages.iter().map(|(argv, _)| argv.join(" ")).collect::<Vec<_>>().join(" | ");
    let job = Job {
        id: sh.next_job_id(),
        pgid,
        pids,
        last_pid,
        cmd,
        state: JobState::Running,
        last_code,
        modes: None,
    };

    if background {
        sh.last_bg_pid = newest;
        if job_control {
            println!("[{}] {}", job.id, newest);
        } else {
            println!("[{}]", newest);
        }
        sh.jobs.push(job);
        sh.last_exit = 0;
        return;
    }

    if job_control {
        term::give_terminal(pgid);
    }
    let started = std::time::Instant::now();
    sh.last_exit = wait_foreground(job, shell_modes, false, sh);
    sh.waited += started.elapsed();
    show_cursor();
}

/// Runs a program in the foreground with the terminal, outside any pipeline.
/// Returns its exit status.
pub fn run_program(argv: &[String]) -> i32 {
    let launch = Launch {
        argv,
        envs: Vec::new(),
        stdin: Stdio::inherit(),
        stdout: Stdio::inherit(),
        stderr: Stdio::inherit(),
    };
    match spawn(launch, None) {
        Ok(pid) => {
            let mut job = Job {
                id: 0,
                pgid: 0,
                pids: vec![pid],
                last_pid: pid,
                cmd: String::new(),
                state: JobState::Running,
                last_code: 0,
                modes: None,
            };
            wait_job(&mut job, false);
            show_cursor();
            job.last_code
        }
        Err(e) => report_spawn_error(&argv[0], &e),
    }
}

// --- jobs, fg, bg, kill ----------------------------------------------------

/// Finds the job a `%N` argument names. Without an argument it is the newest
/// job, or the newest stopped one when `stopped_only`.
fn find_job(sh: &Shell, spec: Option<&str>, stopped_only: bool) -> Result<usize, String> {
    let newest = |stopped: bool| {
        sh.jobs
            .iter()
            .rposition(|j| !stopped || j.state == JobState::Stopped)
            .ok_or_else(|| "no current job".to_string())
    };
    let Some(spec) = spec else {
        return newest(stopped_only);
    };
    let name = spec.strip_prefix('%').unwrap_or(spec);
    if matches!(name, "" | "%" | "+") {
        return newest(false);
    }
    name.parse::<usize>()
        .ok()
        .and_then(|id| sh.jobs.iter().position(|j| j.id == id))
        .ok_or_else(|| format!("{}: no such job", spec))
}

/// The `jobs` builtin.
pub fn list_jobs(sh: &mut Shell, out: &mut dyn Write) -> i32 {
    reap_background(sh);
    let count = sh.jobs.len();
    for (i, job) in sh.jobs.iter().enumerate() {
        let mark = match count - i {
            1 => '+',
            2 => '-',
            _ => ' ',
        };
        let (state, tail) = match job.state {
            JobState::Running => ("Running", " &"),
            JobState::Stopped => ("Stopped", ""),
        };
        let _ = writeln!(out, "[{}]{}  {:<10}  {}{}", job.id, mark, state, job.cmd, tail);
    }
    0
}

/// The `wait` builtin: waits for background jobs to end. Without arguments
/// it is every running job; otherwise each `%N` or process id given. Ctrl+C
/// ends the wait, not the jobs. Returns the status of the last job waited for.
pub fn wait_jobs(args: &[String], sh: &mut Shell) -> i32 {
    reap_background(sh);

    let mut ids: Vec<usize> = Vec::new();
    if args.is_empty() {
        ids.extend(sh.jobs.iter().filter(|j| j.state == JobState::Running).map(|j| j.id));
    }
    let mut code = 0;
    for arg in args {
        let found = match arg.parse::<i32>() {
            Ok(pid) => sh.jobs.iter().position(|j| j.pids.contains(&pid)),
            Err(_) => find_job(sh, Some(arg), false).ok(),
        };
        match found {
            Some(index) => ids.push(sh.jobs[index].id),
            None => {
                eprintln!("fsh: wait: {}: not a job of this shell", arg);
                code = 127;
            }
        }
    }

    for id in ids {
        loop {
            let Some(index) = sh.jobs.iter().position(|j| j.id == id) else {
                break;
            };
            let job = &mut sh.jobs[index];
            if job.state == JobState::Stopped {
                eprintln!("fsh: wait: job {} is stopped", id);
                code = 1;
                break;
            }
            let target = if job.pgid > 0 { -job.pgid } else { job.pids[0] };
            let mut status: libc::c_int = 0;
            let pid = unsafe { libc::waitpid(target, &mut status, libc::WUNTRACED) };
            if pid < 0 {
                if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    // Ctrl+C: the jobs go on, the wait does not.
                    println!();
                    return 130;
                }
                job.pids.clear();
            } else if libc::WIFSTOPPED(status) {
                job.state = JobState::Stopped;
                continue;
            } else {
                mark_ended(job, pid, status);
            }
            if job.pids.is_empty() {
                code = job.last_code;
                sh.jobs.remove(index);
                break;
            }
        }
    }
    code
}

/// The `fg` and `bg` builtins: continues a job, in the foreground or not.
pub fn resume_job(sh: &mut Shell, spec: Option<&str>, foreground: bool) -> i32 {
    let name = if foreground { "fg" } else { "bg" };
    if !sh.job_control {
        eprintln!("fsh: {}: no job control", name);
        return 1;
    }
    reap_background(sh);
    let index = match find_job(sh, spec, !foreground) {
        Ok(index) => index,
        Err(e) => {
            eprintln!("fsh: {}: {}", name, e);
            return 1;
        }
    };

    if !foreground {
        let job = &mut sh.jobs[index];
        unsafe { libc::kill(-job.pgid, libc::SIGCONT) };
        job.state = JobState::Running;
        println!("[{}]+ {} &", job.id, job.cmd);
        return 0;
    }

    let mut job = sh.jobs.remove(index);
    println!("{}", job.cmd);
    let shell_modes = term::terminal_modes();
    if let Some(modes) = job.modes.take() {
        term::set_terminal_modes(&modes);
    }
    term::give_terminal(job.pgid);
    unsafe { libc::kill(-job.pgid, libc::SIGCONT) };
    job.state = JobState::Running;
    let started = std::time::Instant::now();
    let code = wait_foreground(job, shell_modes, true, sh);
    sh.waited += started.elapsed();
    show_cursor();
    code
}

const SIGNALS: [(&str, i32); 12] = [
    ("HUP", libc::SIGHUP),
    ("INT", libc::SIGINT),
    ("QUIT", libc::SIGQUIT),
    ("KILL", libc::SIGKILL),
    ("USR1", libc::SIGUSR1),
    ("USR2", libc::SIGUSR2),
    ("TERM", libc::SIGTERM),
    ("CONT", libc::SIGCONT),
    ("STOP", libc::SIGSTOP),
    ("TSTP", libc::SIGTSTP),
    ("PIPE", libc::SIGPIPE),
    ("ALRM", libc::SIGALRM),
];

fn signal_number(name: &str) -> Option<i32> {
    if let Ok(number) = name.parse::<i32>() {
        return (0..=64).contains(&number).then_some(number);
    }
    let upper = name.to_uppercase();
    let short = upper.strip_prefix("SIG").unwrap_or(&upper);
    SIGNALS.iter().find(|(n, _)| *n == short).map(|&(_, number)| number)
}

/// `kill` when one of its targets is a job (`kill %1`, `kill -9 %2 1234`).
/// The system `kill` does not know the shell's jobs.
pub fn kill_jobs(args: &[String], sh: &mut Shell) -> i32 {
    reap_background(sh);
    let mut signal = libc::SIGTERM;
    let mut failed = false;
    let mut args = args.iter();

    while let Some(arg) = args.next() {
        let named = match arg.as_str() {
            "-s" => args.next().map(|s| s.as_str()),
            a if a.starts_with('-') => Some(&a[1..]),
            _ => None,
        };
        if arg == "-s" || arg.starts_with('-') {
            match named.and_then(signal_number) {
                Some(number) => signal = number,
                None => {
                    eprintln!("fsh: kill: {}: invalid signal", named.unwrap_or(""));
                    return 1;
                }
            }
            continue;
        }

        if arg.starts_with('%') {
            match find_job(sh, Some(arg), false) {
                Ok(index) => {
                    let job = &sh.jobs[index];
                    let targets: Vec<i32> = if job.pgid > 0 { vec![-job.pgid] } else { job.pids.clone() };
                    for target in targets {
                        unsafe {
                            libc::kill(target, signal);
                            // A stopped job only acts on a signal once it runs.
                            if job.state == JobState::Stopped && signal != libc::SIGSTOP {
                                libc::kill(target, libc::SIGCONT);
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("fsh: kill: {}", e);
                    failed = true;
                }
            }
        } else {
            let sent = arg.parse::<i32>().ok().map(|pid| unsafe { libc::kill(pid, signal) });
            match sent {
                Some(0) => {}
                Some(_) => {
                    eprintln!("fsh: kill: ({}) - {}", arg, io_error_text(&io::Error::last_os_error()));
                    failed = true;
                }
                None => {
                    eprintln!("fsh: kill: {}: arguments must be process or job IDs", arg);
                    failed = true;
                }
            }
        }
    }
    i32::from(failed)
}
