//! Terminal helpers: raw mode, size, signals and chalk-compatible colours.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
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
/// that is running while the shell itself survives. SIGTSTP is ignored so that
/// Ctrl+Z stops the running job and never the shell.
pub fn install_signals() {
    unsafe {
        set_handler(libc::SIGINT, on_noop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        set_handler(libc::SIGQUIT, on_noop as extern "C" fn(libc::c_int) as libc::sighandler_t);
        set_handler(libc::SIGWINCH, on_winch as extern "C" fn(libc::c_int) as libc::sighandler_t);
        set_handler(libc::SIGTSTP, libc::SIG_IGN);
    }
}

/// Descriptor of the controlling terminal while job control is on, else -1.
static TTY_FD: AtomicI32 = AtomicI32::new(-1);
/// The shell's own process group.
static SHELL_PGID: AtomicI32 = AtomicI32::new(0);

/// Turns job control on when the shell owns a terminal: every job then runs
/// in its own process group and Ctrl+Z, `fg` and `bg` work. Returns whether it
/// is on.
pub fn init_job_control() -> bool {
    unsafe {
        if libc::isatty(libc::STDIN_FILENO) == 0 {
            return false;
        }
        let pgid = libc::getpgrp();
        // Only a shell in the foreground may hand the terminal around.
        if libc::tcgetpgrp(libc::STDIN_FILENO) != pgid {
            return false;
        }
        // A private copy, so jobs with redirected stdin can still be given
        // the terminal. It is closed in every program the shell starts.
        let fd = libc::fcntl(libc::STDIN_FILENO, libc::F_DUPFD_CLOEXEC, 10);
        if fd < 0 {
            return false;
        }
        // The shell takes the terminal back from a job while it is itself in
        // the background; without this it would be stopped for doing so.
        set_handler(libc::SIGTTOU, libc::SIG_IGN);
        set_handler(libc::SIGTTIN, libc::SIG_IGN);
        TTY_FD.store(fd, Ordering::Relaxed);
        SHELL_PGID.store(pgid, Ordering::Relaxed);
    }
    true
}

pub fn tty_fd() -> i32 {
    TTY_FD.load(Ordering::Relaxed)
}

/// Makes `pgid` the terminal's foreground group.
pub fn give_terminal(pgid: i32) {
    let fd = tty_fd();
    if fd >= 0 {
        unsafe { libc::tcsetpgrp(fd, pgid) };
    }
}

/// Gives the terminal back to the shell.
pub fn take_terminal() {
    give_terminal(SHELL_PGID.load(Ordering::Relaxed));
}

/// The terminal's current settings (echo, line mode and so on).
pub fn terminal_modes() -> Option<libc::termios> {
    let fd = tty_fd();
    if fd < 0 {
        return None;
    }
    unsafe {
        let mut modes: libc::termios = std::mem::zeroed();
        (libc::tcgetattr(fd, &mut modes) == 0).then_some(modes)
    }
}

pub fn set_terminal_modes(modes: &libc::termios) {
    let fd = tty_fd();
    if fd >= 0 {
        unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, modes) };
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
/// Colours `s` with an SGR foreground code, such as `34` or `38;2;255;128;0`.
pub fn colored(code: &str, s: &str) -> String {
    paint(code, "39", s)
}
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
        // An OSC code (`ESC ] ... BEL` or `ESC ] ... ESC \`): the marks the
        // prompt carries for the terminal. It takes no room on the screen.
        if chars[i] == '\x1b' && chars.get(i + 1) == Some(&']') {
            let mut j = i + 2;
            while j < chars.len() && chars[j] != '\x07' && !(chars[j] == '\x1b' && chars.get(j + 1) == Some(&'\\')) {
                j += 1;
            }
            if j < chars.len() {
                i = if chars[j] == '\x07' { j + 1 } else { j + 2 };
                continue;
            }
        }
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
        assert_eq!(strip_ansi("\x1b]133;A\x07fsh > \x1b]133;B\x07x"), "fsh > x");
        assert_eq!(strip_ansi("\x1b]9;9;C:\\x\x1b\\y"), "y");
    }
}
