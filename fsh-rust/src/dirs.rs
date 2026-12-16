//! Folders the shell has been in: the `z` jump and going back and forward.
//!
//! Two things are kept. For this session, a back list and a forward list
//! like a browser's, behind Alt+Left and Alt+Right. Across sessions, how
//! often and how lately each folder was visited, so that `z proj` can go to
//! the folder that is most likely meant.
//!
//! File: `~/.fsh_dirs`, one folder per line as `<visits>|<last ms>|<path>`.
//! It is new with the Rust edition.

use crate::shell::home_dir;
use crate::util::now_ms;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Folders kept in the file. Beyond it the least likely ones are dropped.
const MAX_ENTRIES: usize = 300;
/// Folders offered when `z` is typed by itself.
const PICKER_ENTRIES: usize = 60;

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;
const WEEK: u64 = 7 * DAY;

#[derive(Debug, Clone, PartialEq)]
pub struct Visit {
    pub path: String,
    pub count: u32,
    pub last: u64,
}

/// Only the shell at a terminal keeps track: `fsh -c "cd x"` and the copies
/// of the shell that run `$(...)` are not somebody moving around.
static TRACKING: AtomicBool = AtomicBool::new(false);

pub fn start_tracking() {
    TRACKING.store(true, Ordering::Relaxed);
}

// --- Back and forward -------------------------------------------------------

#[derive(Default)]
struct Trail {
    back: Vec<String>,
    forward: Vec<String>,
}

static TRAIL: Mutex<Trail> = Mutex::new(Trail { back: Vec::new(), forward: Vec::new() });

/// Called after every change of folder made the ordinary way (`cd`, `z`, a
/// bookmark, the file browser). Going somewhere new ends the forward list.
pub fn moved(from: &str, to: &str) {
    if from == to || !TRACKING.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut trail) = TRAIL.lock() {
        trail.back.push(from.to_string());
        trail.forward.clear();
    }
    record(to);
}

/// Alt+Left and Alt+Right: one step back or forward. Folders that are gone
/// are passed over. Returns false when there was nowhere to go.
pub fn step(back: bool) -> bool {
    let Ok(mut trail) = TRAIL.lock() else {
        return false;
    };
    let Ok(here) = std::env::current_dir() else {
        return false;
    };
    let here = here.to_string_lossy().into_owned();
    loop {
        let next = if back { trail.back.pop() } else { trail.forward.pop() };
        let Some(next) = next else {
            return false;
        };
        if std::env::set_current_dir(&next).is_err() {
            continue;
        }
        std::env::set_var("OLDPWD", &here);
        if back {
            trail.forward.push(here);
        } else {
            trail.back.push(here);
        }
        if let Ok(now) = std::env::current_dir() {
            std::env::set_var("PWD", now);
        }
        return true;
    }
}

// --- The file ---------------------------------------------------------------

fn file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_dirs")
}

pub fn parse(text: &str) -> Vec<Visit> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '|');
            let count = parts.next()?.parse().ok()?;
            let last = parts.next()?.parse().ok()?;
            let path = parts.next()?;
            path.starts_with('/').then(|| Visit { path: path.to_string(), count, last })
        })
        .collect()
}

pub fn serialize(visits: &[Visit]) -> String {
    visits.iter().map(|v| format!("{}|{}|{}\n", v.count, v.last, v.path)).collect()
}

fn load() -> Vec<Visit> {
    std::fs::read_to_string(file()).map(|text| parse(&text)).unwrap_or_default()
}

fn save(visits: &[Visit]) {
    let path = file();
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if std::fs::write(&tmp, serialize(visits)).is_err() || std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// How likely a folder is to be the one meant: visits, weighted by how long
/// ago the last one was.
pub fn score(visit: &Visit, now: u64) -> f64 {
    let age = now.saturating_sub(visit.last);
    let weight = if age < HOUR {
        4.0
    } else if age < DAY {
        2.0
    } else if age < WEEK {
        0.5
    } else {
        0.25
    };
    f64::from(visit.count) * weight
}

/// Adds a visit to `path`. The home folder and `/` are left out: there are
/// shorter ways to get to them.
pub fn add_visit(visits: &mut Vec<Visit>, path: &str, now: u64, home: &str) {
    if path == home || path == "/" || path.contains('\n') {
        return;
    }
    match visits.iter_mut().find(|v| v.path == path) {
        Some(visit) => {
            visit.count = visit.count.saturating_add(1);
            visit.last = now;
        }
        None => visits.push(Visit { path: path.to_string(), count: 1, last: now }),
    }
    if visits.len() > MAX_ENTRIES {
        visits.sort_by(|a, b| score(b, now).total_cmp(&score(a, now)));
        visits.truncate(MAX_ENTRIES);
    }
}

fn record(path: &str) {
    let mut visits = load();
    let before = visits.clone();
    add_visit(&mut visits, path, now_ms(), &home_dir());
    if visits != before {
        save(&visits);
    }
}

// --- Finding a folder -------------------------------------------------------

/// Whether `path` is what the words ask for: each word is found in the path,
/// in the order given, and the last word is in the folder's own name. A word
/// with a capital letter must match exactly; otherwise case does not matter.
pub fn matches(path: &str, words: &[String]) -> bool {
    let Some(last_word) = words.last() else {
        return true;
    };
    let exact = words.iter().any(|w| w.chars().any(char::is_uppercase));
    let fold = |s: &str| if exact { s.to_string() } else { s.to_lowercase() };

    let haystack = fold(path);
    let name_start = haystack.rfind('/').map_or(0, |i| i + 1);
    if !haystack[name_start..].contains(&fold(last_word)) {
        return false;
    }
    let mut from = 0;
    for word in words {
        let word = fold(word);
        match haystack[from..].find(&word) {
            Some(at) => from += at + word.len(),
            None => return false,
        }
    }
    true
}

/// Known folders that match the words, most likely first. Folders that no
/// longer exist and the one the shell is in are left out. Bookmarks count
/// as known folders too.
pub fn find(words: &[String]) -> Vec<String> {
    let now = now_ms();
    let here = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut visits = load();
    for bookmark in crate::bookmarks::load() {
        match visits.iter_mut().find(|v| v.path == bookmark.full_path) {
            // A folder that was marked by hand is worth more than its visits.
            Some(visit) => visit.count = visit.count.saturating_add(2),
            None => visits.push(Visit { path: bookmark.full_path, count: 2, last: now.saturating_sub(DAY) }),
        }
    }
    visits.retain(|v| v.path != here && matches(&v.path, words));
    visits.sort_by(|a, b| score(b, now).total_cmp(&score(a, now)).then_with(|| a.path.cmp(&b.path)));
    visits.into_iter().map(|v| v.path).filter(|p| std::path::Path::new(p).is_dir()).collect()
}

/// The folders for the picker `z` opens when typed by itself.
pub fn likely() -> Vec<String> {
    let mut found = find(&[]);
    found.truncate(PICKER_ENTRIES);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn file_round_trip() {
        let visits = vec![
            Visit { path: "/home/me/a|b".into(), count: 3, last: 10 },
            Visit { path: "/srv/x y".into(), count: 1, last: 20 },
        ];
        assert_eq!(parse(&serialize(&visits)), visits);
        // Broken lines are passed over.
        assert_eq!(parse("x|1|/a\n1|2\n2|3|relative\n4|5|/ok\n"), vec![Visit { path: "/ok".into(), count: 4, last: 5 }]);
    }

    #[test]
    fn words_must_fit_the_path() {
        let path = "/home/me/projects/shell/fsh-rust";
        assert!(matches(path, &words(&["fsh"])));
        assert!(matches(path, &words(&["FSH"])) == false);
        assert!(matches(path, &words(&["Rust"])) == false);
        assert!(matches(path, &words(&["proj", "rust"])));
        assert!(matches(path, &words(&["shell", "fsh"])));
        // The last word must be in the folder's own name.
        assert!(!matches(path, &words(&["shell"])));
        assert!(!matches(path, &words(&["rust", "proj"])));
        assert!(matches(path, &[]));
        assert!(matches("/home/me/Docs", &words(&["docs"])));
        assert!(matches("/home/me/Docs", &words(&["Docs"])));
    }

    #[test]
    fn recent_and_frequent_folders_score_higher() {
        let now = 100 * DAY;
        let visit = |count, age| Visit { path: "/x".into(), count, last: now - age };
        assert!(score(&visit(2, 0), now) > score(&visit(2, 2 * HOUR), now));
        assert!(score(&visit(2, 2 * HOUR), now) > score(&visit(2, 2 * DAY), now));
        assert!(score(&visit(2, 2 * DAY), now) > score(&visit(2, 30 * DAY), now));
        // Many old visits still beat one new one.
        assert!(score(&visit(40, 30 * DAY), now) > score(&visit(1, 0), now));
    }

    #[test]
    fn visits_are_counted_and_home_is_left_out() {
        let mut visits = Vec::new();
        add_visit(&mut visits, "/a", 1, "/home/me");
        add_visit(&mut visits, "/a", 5, "/home/me");
        add_visit(&mut visits, "/home/me", 6, "/home/me");
        add_visit(&mut visits, "/", 7, "/home/me");
        assert_eq!(visits, vec![Visit { path: "/a".into(), count: 2, last: 5 }]);
    }
}
