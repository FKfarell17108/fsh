//! Names of the executables on PATH, kept fresh by a background thread.
//!
//! The TypeScript version rescans PATH on the main thread. On WSL the PATH
//! includes Windows folders that are slow to list, so here the scan never
//! blocks typing: until the first scan finishes, lookups check PATH directly.

use std::collections::BTreeSet;
use std::ffi::CString;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(5);

struct State {
    names: BTreeSet<String>,
    loaded_at: Option<Instant>,
    /// PATH value the names were collected from.
    path: String,
    refreshing: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    names: BTreeSet::new(),
    loaded_at: None,
    path: String::new(),
    refreshing: false,
});

pub fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    match CString::new(path.as_os_str().as_encoded_bytes()) {
        Ok(c) => unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 },
        Err(_) => false,
    }
}

fn scan(path: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for dir in path.split(':') {
        if dir.is_empty() {
            continue;
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if is_executable(&entry.path()) {
                names.insert(entry.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names
}

/// Starts a background rescan when the cache is missing, older than five
/// seconds or was built from a different PATH.
pub fn refresh_if_stale() {
    let path = std::env::var("PATH").unwrap_or_default();
    {
        let mut st = match STATE.lock() {
            Ok(st) => st,
            Err(_) => return,
        };
        let fresh = st.path == path
            && st.loaded_at.map(|t| t.elapsed() < CACHE_TTL).unwrap_or(false);
        if fresh || st.refreshing {
            return;
        }
        st.refreshing = true;
    }

    std::thread::spawn(move || {
        let names = scan(&path);
        if let Ok(mut st) = STATE.lock() {
            st.names = names;
            st.path = path;
            st.loaded_at = Some(Instant::now());
            st.refreshing = false;
        }
    });
}

fn find_directly(name: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|d| !d.is_empty())
        .any(|dir| is_executable(&Path::new(dir).join(name)))
}

/// True when `name` is an executable somewhere on PATH.
pub fn contains(name: &str) -> bool {
    refresh_if_stale();
    if let Ok(st) = STATE.lock() {
        if st.loaded_at.is_some() {
            return st.names.contains(name);
        }
    }
    find_directly(name)
}

/// Executable names starting with `prefix`, or None while the first scan is
/// still running.
pub fn names_with_prefix(prefix: &str) -> Option<Vec<String>> {
    refresh_if_stale();
    let st = STATE.lock().ok()?;
    st.loaded_at?;
    Some(
        st.names
            .iter()
            .filter(|n| n.starts_with(prefix))
            .cloned()
            .collect(),
    )
}
