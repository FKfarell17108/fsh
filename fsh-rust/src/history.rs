//! Command history file (port of the storage half of historyManager.ts).
//!
//! File format, shared with the TypeScript version: one `<ms timestamp>|<cmd>`
//! per line, oldest first, at most 500 entries.
//!
//! Deliberate difference from the TypeScript version: a new command is added
//! to the end of the file instead of the whole file being written again, so
//! two shells open at once keep each other's commands. The file is brought
//! back to 500 entries when a shell starts.

use crate::shell::home_dir;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

pub const HISTORY_SIZE: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub cmd: String,
    pub ts: u64,
}

pub fn history_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_history")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_line(line: &str) -> HistoryEntry {
    if let Some(sep) = line.find('|') {
        let (ts_part, rest) = (&line[..sep], &line[sep + 1..]);
        if !ts_part.is_empty() && ts_part.bytes().all(|b| b.is_ascii_digit()) {
            return HistoryEntry {
                cmd: rest.to_string(),
                ts: ts_part.parse().unwrap_or(0),
            };
        }
    }
    // No timestamp: the whole line is the command (a pipe in it stays intact).
    HistoryEntry {
        cmd: line.to_string(),
        ts: 0,
    }
}

/// Parses file contents into entries, newest first. When a command appears
/// more than once the most recent occurrence wins.
pub fn parse(contents: &str) -> Vec<HistoryEntry> {
    let mut entries: Vec<HistoryEntry> = Vec::new();
    for line in contents.lines().rev() {
        if line.is_empty() {
            continue;
        }
        let entry = parse_line(line);
        if entry.cmd.is_empty() || entries.iter().any(|e| e.cmd == entry.cmd) {
            continue;
        }
        entries.push(entry);
        if entries.len() == HISTORY_SIZE {
            break;
        }
    }
    entries
}

pub fn load() -> Vec<HistoryEntry> {
    match std::fs::read(history_file()) {
        Ok(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        Err(_) => Vec::new(),
    }
}

pub fn serialize(entries: &[HistoryEntry]) -> String {
    let mut out = String::new();
    let mut seen: Vec<&str> = Vec::new();
    let mut clean: Vec<&HistoryEntry> = Vec::new();
    for e in entries {
        if e.cmd.is_empty() || seen.contains(&e.cmd.as_str()) {
            continue;
        }
        seen.push(&e.cmd);
        clean.push(e);
    }
    for e in clean.iter().rev() {
        out.push_str(&format!("{}|{}\n", e.ts, e.cmd));
    }
    out
}

/// Replaces the whole file with `entries`. The new contents are written to a
/// second file first, so a crash cannot leave the history half written.
pub fn save(entries: &[HistoryEntry]) {
    let path = history_file();
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, serialize(entries)).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = std::fs::write(&path, serialize(entries));
}

/// Adds one entry to the end of the file, leaving what other shells wrote.
pub fn append(entry: &HistoryEntry) {
    use std::io::Write;
    let line = format!("{}|{}\n", entry.ts, entry.cmd);
    let file = std::fs::OpenOptions::new().append(true).create(true).open(history_file());
    if let Ok(mut file) = file {
        // One write, so lines from two shells cannot interleave.
        let _ = file.write_all(line.as_bytes());
    }
}

/// Loads the history at startup, and rewrites the file when appended lines
/// have let it grow well past `HISTORY_SIZE`.
pub fn load_and_compact() -> Vec<HistoryEntry> {
    let contents = match std::fs::read(history_file()) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => return Vec::new(),
    };
    let entries = parse(&contents);
    if contents.lines().count() > HISTORY_SIZE * 2 {
        save(&entries);
    }
    entries
}

/// Puts `cmd` at the front with the current time and drops older duplicates.
pub fn push(entries: &mut Vec<HistoryEntry>, cmd: &str) {
    entries.retain(|e| e.cmd != cmd);
    entries.insert(
        0,
        HistoryEntry {
            cmd: cmd.to_string(),
            ts: now_ms(),
        },
    );
    entries.truncate(HISTORY_SIZE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_newest_first_and_keeps_latest_duplicate() {
        let entries = parse("1|ls\n2|pwd\n3|ls\n");
        assert_eq!(
            entries,
            vec![
                HistoryEntry { cmd: "ls".into(), ts: 3 },
                HistoryEntry { cmd: "pwd".into(), ts: 2 },
            ]
        );
    }

    #[test]
    fn line_without_timestamp_keeps_its_pipe() {
        let entries = parse("cat a | grep b\n");
        assert_eq!(entries[0].cmd, "cat a | grep b");
        assert_eq!(entries[0].ts, 0);
    }

    #[test]
    fn round_trip_is_oldest_first() {
        let entries = parse("1|a\n2|b\n");
        assert_eq!(serialize(&entries), "1|a\n2|b\n");
    }

    #[test]
    fn push_moves_duplicate_to_front() {
        let mut entries = parse("1|a\n2|b\n");
        push(&mut entries, "a");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].cmd, "a");
        assert_eq!(entries[1].cmd, "b");
    }
}
