//! Small helpers: running commands, time, ids and JSON text.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Runs a command and returns its stdout, or None if it fails, exits non-zero
/// or takes longer than `timeout`.
pub fn run_capture(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    envs: &[(&str, &str)],
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    capture(cmd, timeout)
}

/// Like `run_capture`, for a program that must not reach the terminal: it
/// runs in a session of its own, so it has no terminal to take over.
pub fn run_capture_detached(program: &str, args: &[&str], envs: &[(&str, &str)], timeout: Duration) -> Option<String> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(program);
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    capture(cmd, timeout)
}

fn capture(mut cmd: Command, timeout: Duration) -> Option<String> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());

    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;

    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });

    match rx.recv_timeout(timeout) {
        Ok(buf) => {
            let status = child.wait().ok()?;
            if !status.success() {
                return None;
            }
            Some(String::from_utf8_lossy(&buf).into_owned())
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

/// Text of an I/O error without Rust's " (os error N)" suffix.
pub fn io_error_text(e: &std::io::Error) -> String {
    let s = e.to_string();
    match s.find(" (os error") {
        Some(idx) => s[..idx].to_string(),
        None => s,
    }
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn local_tm(ts_ms: u64) -> libc::tm {
    let t = (ts_ms / 1000) as libc::time_t;
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// Local time as "hh:mm AM", the format Node prints for the default locale.
pub fn local_hm(ts_ms: u64) -> String {
    let tm = local_tm(ts_ms);
    let (hour, suffix) = match tm.tm_hour {
        0 => (12, "AM"),
        h if h < 12 => (h, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{:02}:{:02} {}", hour, tm.tm_min, suffix)
}

/// Timestamp of the most recent local midnight, in milliseconds.
pub fn today_midnight_ms() -> u64 {
    let mut tm = local_tm(now_ms());
    tm.tm_hour = 0;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    let t = unsafe { libc::mktime(&mut tm) };
    if t < 0 {
        0
    } else {
        t as u64 * 1000
    }
}

fn to_base36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".to_string();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % 36) as usize]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// An id in the same shape the TypeScript version makes: the time in base 36
/// followed by four random base-36 characters.
pub fn make_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    // RandomState is seeded from the OS, which is plenty for a display id.
    let random = RandomState::new().build_hasher().finish();
    let tail = to_base36(random % (36 * 36 * 36 * 36));
    format!("{}{:0>4}", to_base36(now_ms()), tail)
}

/// Escapes a string for use inside JSON double quotes.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Replaces a leading `$HOME` with `~`.
pub fn homify(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() && path.starts_with(&home) {
        format!("~{}", &path[home.len()..])
    } else {
        path.to_string()
    }
}

/// Local time of day as "14:05".
pub fn clock_hm(ts_ms: u64) -> String {
    let tm = local_tm(ts_ms);
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// Local time as "Dec 13, 02:30 PM".
pub fn local_date_hm(ts_ms: u64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let tm = local_tm(ts_ms);
    let month = MONTHS[(tm.tm_mon.max(0) as usize).min(11)];
    format!("{} {}, {}", month, tm.tm_mday, local_hm(ts_ms))
}

/// A byte count as "12 B", "3.4 KB", "5.6 MB" or "1.25 GB".
pub fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", b / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", b / 1024.0 / 1024.0)
    } else {
        format!("{:.2} GB", b / 1024.0 / 1024.0 / 1024.0)
    }
}

/// Orders names the way a file manager does: punctuation first, then digits,
/// then letters, ignoring case (lowercase first when otherwise equal).
pub fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn key(c: char) -> (u8, char) {
        let class = if c.is_alphabetic() {
            2
        } else if c.is_numeric() {
            1
        } else {
            0
        };
        (class, c.to_lowercase().next().unwrap_or(c))
    }
    a.chars()
        .map(key)
        .cmp(b.chars().map(key))
        .then_with(|| b.cmp(a))
}

/// Splits a file name into base and extension, where the extension starts at
/// the last dot and a leading dot does not count (".bashrc" has none).
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(idx) if idx > 0 => name.split_at(idx),
        _ => (name, ""),
    }
}

/// Lowercase extension of the last path component, without the dot.
pub fn ext_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    split_ext(name).1.trim_start_matches('.').to_lowercase()
}

/// Joins a directory and a name with exactly one slash between them.
pub fn join_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{}{}", dir, name)
    } else {
        format!("{}/{}", dir, name)
    }
}

/// Directory part of an absolute path ("/" for a top-level entry).
pub fn parent_of(path: &str) -> String {
    match path.trim_end_matches('/').rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => path[..idx].to_string(),
    }
}

/// Last component of a path.
pub fn base_name(path: &str) -> String {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_string()
}

/// True when something exists at `path`, including a dangling symlink.
pub fn path_exists(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// True for the error `rename` gives when source and target are on different
/// filesystems.
pub fn is_cross_device(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::EXDEV)
}

/// Copies a file or a whole directory tree. Symlinks are copied as symlinks,
/// never followed.
pub fn copy_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(src)?;
        return std::os::unix::fs::symlink(target, dest);
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dest.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(src, dest).map(|_| ())
}

/// Deletes a file or a directory tree. A symlink is removed itself; whatever
/// it points to is left alone.
pub fn remove_recursive(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Moves a file or directory, copying across filesystems when a plain rename
/// is not possible.
pub fn move_path(src: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::rename(src, dest) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            copy_recursive(src, dest)?;
            remove_recursive(src)
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base36() {
        assert_eq!(to_base36(0), "0");
        assert_eq!(to_base36(35), "z");
        assert_eq!(to_base36(36), "10");
    }

    #[test]
    fn ids_have_time_and_four_random_chars() {
        let id = make_id();
        let time_part = to_base36(now_ms());
        assert_eq!(id.len(), time_part.len() + 4);
        assert!(id.chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()));
    }

    #[test]
    fn json_escaping() {
        assert_eq!(json_escape("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
        assert_eq!(json_escape("\u{01}"), "\\u0001");
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    fn sizes() {
        assert_eq!(fmt_size(12), "12 B");
        assert_eq!(fmt_size(1536), "1.5 KB");
        assert_eq!(fmt_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn names_sort_without_case() {
        assert_eq!(locale_cmp("apple", "Banana"), Ordering::Less);
        assert_eq!(locale_cmp("_x", "a"), Ordering::Less);
        assert_eq!(locale_cmp("a", "A"), Ordering::Less);
        assert_eq!(locale_cmp("a", "a"), Ordering::Equal);
    }

    #[test]
    fn extensions() {
        assert_eq!(split_ext("a.tar.gz"), ("a.tar", ".gz"));
        assert_eq!(split_ext(".bashrc"), (".bashrc", ""));
        assert_eq!(ext_of("/x/y/Photo.JPG"), "jpg");
        assert_eq!(ext_of("/x.d/file"), "");
    }

    #[test]
    fn path_parts() {
        assert_eq!(join_path("/", "a"), "/a");
        assert_eq!(join_path("/a", "b"), "/a/b");
        assert_eq!(parent_of("/a/b"), "/a");
        assert_eq!(parent_of("/a"), "/");
        assert_eq!(base_name("/a/b/"), "b");
    }

    #[test]
    fn symlinks_are_not_followed() {
        let dir = std::env::temp_dir().join(format!("fsh_util_{}", make_id()));
        let keep = dir.join("keep");
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::write(keep.join("precious.txt"), "x").unwrap();
        let tree = dir.join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        std::os::unix::fs::symlink(&keep, tree.join("link")).unwrap();

        let copy = dir.join("copy");
        copy_recursive(&tree, &copy).unwrap();
        assert!(std::fs::symlink_metadata(copy.join("link")).unwrap().file_type().is_symlink());

        remove_recursive(&tree).unwrap();
        remove_recursive(&copy.join("link")).unwrap();
        assert!(keep.join("precious.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
