//! Terminal helpers: raw mode, size, signals and chalk-compatible colours.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// Set by the SIGWINCH handler; the line editor redraws when it sees it.
pub static WINCH: AtomicBool = AtomicBool::new(false);

pub fn is_tty(fd: i32) -> bool {
    unsafe { libc::isatty(fd) == 1 }
}

/// Terminal size as (columns, rows), falling back to 80x24.
pub fn size() -> (usize, usize) {
    unsafe {
        let mut ws: libc::winsize = std::mem::zeroed();
        if libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) == 0
            && ws.ws_col > 0
            && ws.ws_row > 0
        {
            return (ws.ws_col as usize, ws.ws_row as usize);
        }
    }
    (80, 24)
}

/// Puts the terminal in raw mode until dropped.
pub struct RawMode {
    orig: libc::termios,
}

impl RawMode {
    pub fn enable() -> Option<RawMode> {
        unsafe {
            let mut orig: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut orig) != 0 {
                return None;
            }
            let mut raw = orig;
            raw.c_iflag &= !(libc::BRKINT | libc::ICRNL | libc::INPCK | libc::ISTRIP | libc::IXON);
            raw.c_cflag |= libc::CS8;
            raw.c_lflag &= !(libc::ECHO | libc::ICANON | libc::IEXTEN | libc::ISIG);
            raw.c_cc[libc::VMIN] = 1;
            raw.c_cc[libc::VTIME] = 0;
            // TCSADRAIN keeps pending input, so type-ahead and pasted lines survive.
            if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &raw) != 0 {
                return None;
            }
            Some(RawMode { orig })
        }
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &self.orig);
        }
    }
}

extern "C" fn on_noop(_sig: libc::c_int) {}

extern "C" fn on_winch(_sig: libc::c_int) {
    WINCH.store(true, Ordering::Relaxed);
}

unsafe fn set_handler(sig: libc::c_int, handler: libc::sighandler_t) {
    let mut sa: libc::sigaction = std::mem::zeroed();
    sa.sa_sigaction = handler;
    libc::sigemptyset(&mut sa.sa_mask);
    sa.sa_flags = 0;
    libc::sigaction(sig, &sa, std::ptr::null_mut());
}

/// Installs the shell's signal handling.
///
/// SIGINT and SIGQUIT get a do-nothing handler rather than SIG_IGN: handlers
/// reset to the default in child processes, so Ctrl+C still kills the command
/// that is running while the shell itself survives. SIGTSTP is ignored because
/// there is no job control.
pub fn install_signals() {
    unsafe {
        set_handler(libc::SIGINT, on_noop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        set_handler(libc::SIGQUIT, on_noop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        set_handler(libc::SIGWINCH, on_winch as extern "C" fn(libc::c_int) as libc::sighandler_t);
        set_handler(libc::SIGTSTP, libc::SIG_IGN);
    }
}

fn color_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| is_tty(libc::STDOUT_FILENO) && std::env::var_os("NO_COLOR").is_none())
}

fn paint(open: &str, close: &str, s: &str) -> String {
    if color_enabled() {
        format!("\x1b[{}m{}\x1b[{}m", open, s, close)
    } else {
        s.to_string()
    }
}

// Same SGR codes chalk emits, so output matches the TypeScript version.
pub fn bold(s: &str) -> String {
    paint("1", "22", s)
}
pub fn red(s: &str) -> String {
    paint("31", "39", s)
}
pub fn green(s: &str) -> String {
    paint("32", "39", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", "39", s)
}
pub fn blue(s: &str) -> String {
    paint("34", "39", s)
}
pub fn magenta(s: &str) -> String {
    paint("35", "39", s)
}
pub fn cyan(s: &str) -> String {
    paint("36", "39", s)
}
pub fn white(s: &str) -> String {
    paint("37", "39", s)
}
pub fn gray(s: &str) -> String {
    paint("90", "39", s)
}
pub fn dim(s: &str) -> String {
    paint("2", "22", s)
}

/// Removes SGR colour sequences (`ESC [ ... m`), like `stripAnsi` in main.ts.
pub fn strip_ansi(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\x1b' && chars.get(i + 1) == Some(&'[') {
            let mut j = i + 2;
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == ';') {
                j += 1;
            }
            if chars.get(j) == Some(&'m') {
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_colour_codes() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[0m x"), "red x");
        assert_eq!(strip_ansi("plain"), "plain");
    }
}
