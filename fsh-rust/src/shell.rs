//! Shared shell state passed to the executor, builtins and line editor.

use crate::history::HistoryEntry;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum JobState {
    Running,
    Stopped,
}

/// A pipeline that is running in the background or was stopped with Ctrl+Z.
pub struct Job {
    /// The number shown as `[1]` and used as `%1`.
    pub id: usize,
    /// Process group of the job; 0 when job control is off.
    pub pgid: i32,
    /// Processes of the job that have not finished yet.
    pub pids: Vec<i32>,
    /// The last stage of the pipeline; its exit status is the job's.
    pub last_pid: i32,
    /// The command line, for `jobs` and status messages.
    pub cmd: String,
    pub state: JobState,
    /// Exit status of the last stage, once it has finished.
    pub last_code: i32,
    /// Terminal settings the job had when it was stopped, restored by `fg`.
    pub modes: Option<libc::termios>,
}

pub struct Shell {
    /// Aliases in definition order (TS uses a Map, which keeps insertion order).
    pub aliases: Vec<(String, String)>,
    /// Exit status of the last command; drives `$?` and the prompt arrow colour.
    pub last_exit: i32,
    /// Command history, newest first.
    pub history: Vec<HistoryEntry>,
    /// Background and stopped jobs, oldest first.
    pub jobs: Vec<Job>,
    /// True at an interactive terminal: jobs get their own process group, and
    /// Ctrl+Z, `fg` and `bg` work.
    pub job_control: bool,
    /// Process id of the last background job, for `$!`.
    pub last_bg_pid: i32,
    /// Text a builtin wants placed on the next prompt (for example a command
    /// chosen in the `history` view).
    pub pending_prefill: Option<String>,
    /// Time spent waiting for foreground programs since the last prompt.
    /// Screens of fsh itself are not counted.
    pub waited: std::time::Duration,
    /// `$0`: the shell's name, or the name given after `fsh -c 'command'`.
    pub arg0: String,
    /// `$1`, `$2`, ...: the words after that name in `fsh -c 'command' name a b`.
    pub params: Vec<String>,
}

impl Shell {
    pub fn new() -> Self {
        Shell {
            aliases: Vec::new(),
            last_exit: 0,
            history: Vec::new(),
            jobs: Vec::new(),
            job_control: false,
            last_bg_pid: 0,
            pending_prefill: None,
            waited: std::time::Duration::ZERO,
            arg0: "fsh".to_string(),
            params: Vec::new(),
        }
    }

    /// The lowest job number above every job in the list.
    pub fn next_job_id(&self) -> usize {
        self.jobs.iter().map(|j| j.id).max().unwrap_or(0) + 1
    }
}

pub fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}
