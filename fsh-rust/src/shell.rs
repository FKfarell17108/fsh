//! Shared shell state passed to the executor, builtins and line editor.

use crate::history::HistoryEntry;

pub struct Shell {
    /// Aliases in definition order (TS uses a Map, which keeps insertion order).
    pub aliases: Vec<(String, String)>,
    /// Exit status of the last command; drives `$?` and the prompt arrow colour.
    pub last_exit: i32,
    /// Command history, newest first.
    pub history: Vec<HistoryEntry>,
    /// Pids of background jobs that have not been reaped yet.
    pub background: Vec<i32>,
    /// Text a builtin wants placed on the next prompt (for example a command
    /// chosen in the `history` view).
    pub pending_prefill: Option<String>,
}

impl Shell {
    pub fn new() -> Self {
        Shell {
            aliases: Vec::new(),
            last_exit: 0,
            history: Vec::new(),
            background: Vec::new(),
            pending_prefill: None,
        }
    }
}

pub fn home_dir() -> String {
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}
