//! FSH (FK Shell), Rust edition. Port of fsh-typescript.

mod activity;
mod activity_view;
mod aliases;
mod archive;
mod bookmarks;
mod browser;
mod builtins;
mod completion;
mod env_sync;
mod exec_cache;
mod executor;
mod file_ops;
mod desktop;
mod dirs;
mod file_ops_log;
mod fshrc;
mod git_status;
mod glob;
mod helps;
mod highlight;
mod history;
mod history_manager;
mod keys;
mod line_editor;
mod neofetch;
mod openwith;
mod parser;
mod picker;
mod preview;
mod prompt;
mod search;
mod shell;
mod sort;
mod term;
mod trash;
mod trash_view;
mod tui;
mod update;
mod util;

use line_editor::{Hotkey, ReadResult};
use picker::PickerResult;
use shell::Shell;
use std::io::{BufRead, Write};

/// Expands aliases, parses and runs one line of input.
fn run_line(line: &str, sh: &mut Shell) {
    let expanded = aliases::expand(line, &sh.aliases);
    match parser::parse(&expanded) {
        Ok(Some(stmt)) => executor::execute(&stmt, sh),
        Ok(None) => {}
        Err(message) => {
            eprintln!("fsh: {}", message);
            sh.last_exit = 2;
        }
    }
    let _ = std::io::stdout().flush();
}

/// Trims the input and removes colour escape codes, like the TS prompt does.
fn clean_input(input: &str) -> String {
    term::strip_ansi(input.trim())
}

/// Opens the history manager and returns the command to put on the prompt.
fn open_history_manager(sh: &mut Shell) -> String {
    // Read the file again first: other shells may have added to it.
    sh.history = history::load();
    if sh.history.is_empty() {
        println!("{}", term::gray("  (no command history yet)"));
        return String::new();
    }
    let before = sh.history.clone();
    let picked = history_manager::show(&mut sh.history);
    // Only a deletion needs the file written again.
    if sh.history != before {
        history::save(&sh.history);
    }
    picked.unwrap_or_default()
}

/// Shows the view a hotkey asked for. Returns the text for the next prompt.
fn handle_hotkey(hotkey: Hotkey, line: String, sh: &mut Shell) -> String {
    match hotkey {
        Hotkey::Bookmarks => {
            if let Some(dir) = bookmarks::show_picker() {
                builtins::change_dir(&dir);
            }
            line
        }
        Hotkey::Activity => activity_view::show().unwrap_or(line),
        Hotkey::Search => match search::show(&sh.history, &sh.aliases) {
            search::Outcome::Line(text) => text,
            search::Outcome::Cancelled => line,
        },
        Hotkey::HistoryManager => open_history_manager(sh),
        Hotkey::FolderBack => {
            dirs::step(true);
            line
        }
        Hotkey::FolderForward => {
            dirs::step(false);
            line
        }
        Hotkey::Complete { candidates, partial } => match picker::show(&candidates) {
            PickerResult::Selected(chosen) => {
                format!("{}{}", &line[..line.len() - partial.len()], chosen)
            }
            PickerResult::Cancelled => line,
            PickerResult::History => open_history_manager(sh),
        },
    }
}

fn interactive_loop(sh: &mut Shell) {
    let mut prefill = String::new();
    let marks = desktop::marks_enabled();
    // Status of the command that ran since the last prompt, for its end mark.
    let mut ran: Option<i32> = None;
    // False when the prompt comes back from a screen of fsh, such as the
    // completion picker: its upper lines are still on the terminal then.
    let mut fresh = true;

    loop {
        executor::reap_background(sh);
        env_sync::refresh_if_changed();
        exec_cache::refresh_if_stale();

        let mut prompt = prompt::build(sh.last_exit, sh.waited);
        sh.waited = std::time::Duration::ZERO;
        // The line editor draws one line again and again; the lines above
        // it are written once, further down.
        let mut above = String::new();
        if let Some((upper, last)) = prompt.rsplit_once('\n') {
            if fresh {
                above = format!("{}\r\n", upper.replace('\n', "\r\n"));
            }
            prompt = last.to_string();
        }
        if marks {
            // Once per prompt: where the last command ended and which folder
            // the shell is in. The start and end of the prompt travel with
            // its text, because the line editor draws it again and again.
            let mut note = ran.take().map(desktop::command_end).unwrap_or_default();
            if let Ok(cwd) = std::env::current_dir() {
                note.push_str(&desktop::folder_mark(&cwd));
            }
            print!("{}", note);
            prompt = format!("{}{}{}", desktop::PROMPT_START, prompt, desktop::PROMPT_END);
        }
        print!("{}", above);
        let result = line_editor::read_line(&prompt, sh, &prefill);
        prefill.clear();
        fresh = !matches!(result, ReadResult::Hotkey(..));

        match result {
            ReadResult::Eof => break,
            ReadResult::Interrupted => {
                sh.last_exit = 0;
            }
            ReadResult::Hotkey(hotkey, line) => {
                prefill = handle_hotkey(hotkey, line, sh);
            }
            ReadResult::Line(input) => {
                let line = clean_input(&input);
                if line.is_empty() {
                    continue;
                }
                // Again here: the tool may have been installed from another
                // terminal while this prompt was waiting.
                env_sync::refresh_if_changed();
                // A command typed with a space in front is run but not kept,
                // which is how a line holding a password stays out of the
                // history file and the activity log.
                if !input.starts_with(' ') {
                    history::push(&mut sh.history, &line);
                    history::append(&sh.history[0]);
                    activity::log_event("command", &line, "");
                }
                run_line(&line, sh);
                ran = Some(sh.last_exit);
                if let Some(text) = sh.pending_prefill.take() {
                    prefill = text;
                }
            }
        }
    }
}

/// Runs commands from stdin when it is not a terminal (a pipe or a file).
fn batch_loop(sh: &mut Shell) {
    let stdin = std::io::stdin();
    let mut input = String::new();
    loop {
        input.clear();
        match stdin.lock().read_line(&mut input) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let line = clean_input(&input);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        run_line(&line, sh);
    }
}

fn main() {
    // A login-shell flag is accepted and ignored, so `fsh -l -c "cmd"` works.
    let args: Vec<String> = std::env::args()
        .enumerate()
        .filter(|(i, a)| *i == 0 || (a != "-l" && a != "--login"))
        .map(|(_, a)| a)
        .collect();
    if args.get(1).map(|a| a.as_str()) == Some("--version") {
        println!("fsh v{} (rust)", builtins::VERSION);
        return;
    }
    // `copy` and `clipboard` are the shell started again as a small program
    // of its own, so that they can be a stage of a pipeline.
    match args.get(1).map(|a| a.as_str()) {
        Some("--internal-copy") => std::process::exit(desktop::copy_main(&args[2..])),
        Some("--internal-clipboard") => std::process::exit(desktop::clipboard_main()),
        // `fsh update`: shows what a new release changes and installs it.
        Some("update") => std::process::exit(update::update_main(&args[2..])),
        _ => {}
    }

    let from_other_shell = env_sync::started_from_other_shell();
    term::install_signals();

    let mut sh = Shell::new();
    env_sync::sync_from_login_shell(false);
    fshrc::load(&mut sh);

    // `fsh -c "command" [name [args...]]` runs one command line and exits.
    // Like sh, the word after the command is `$0` and the rest are `$1`...
    if args.get(1).map(|a| a.as_str()) == Some("-c") {
        std::env::set_var("FSH_IN_SHELL", "true");
        if let Some(name) = args.get(3) {
            sh.arg0 = name.clone();
        }
        sh.params = args.iter().skip(4).cloned().collect();
        if let Some(command) = args.get(2) {
            let line = clean_input(command);
            if !line.is_empty() {
                run_line(&line, &mut sh);
            }
        }
        std::process::exit(sh.last_exit);
    }

    let interactive = term::is_tty(libc::STDIN_FILENO) && term::is_tty(libc::STDOUT_FILENO);

    if interactive {
        sh.job_control = term::init_job_control();
        dirs::start_tracking();
        sh.history = history::load_and_compact();
        exec_cache::refresh_if_stale();
        if from_other_shell {
            builtins::print_banner(&mut std::io::stdout());
        } else if neofetch::is_enabled() {
            neofetch::print(&mut std::io::stdout());
        }
        // What the last daily check found, then the next check, which runs
        // in the background and is for the next terminal.
        update::print_notice(&mut std::io::stdout());
        update::check_in_background();
    }

    std::env::set_var("FSH_IN_SHELL", "true");

    if interactive {
        interactive_loop(&mut sh);
    } else {
        batch_loop(&mut sh);
    }

    std::process::exit(sh.last_exit);
}
