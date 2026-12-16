//! Keyboard input decoding, shared by the line editor and every TUI screen.

use crate::term::WINCH;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Char(char),
    /// Ctrl plus a letter, given in lowercase (`Ctrl('c')`).
    Ctrl(char),
    /// Alt plus a character.
    Alt(char),
    AltBackspace,
    Enter,
    Tab,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Ctrl or Alt with Left / Right.
    WordLeft,
    WordRight,
    /// Alt+Left and Alt+Right. At the prompt they move by a word like the
    /// Ctrl ones, except on an empty line, where they go back and forward
    /// through the folders.
    AltLeft,
    AltRight,
    /// Ctrl or Alt with Delete.
    WordDelete,
    Esc,
    /// The terminal is about to send pasted text; `read_paste` collects it.
    Paste,
    /// The terminal was resized.
    Resize,
    /// Input was closed.
    Eof,
    Unknown,
}

enum Rd {
    Byte(u8),
    Timeout,
    Eof,
    Interrupted,
}

/// How long to wait for the rest of an escape sequence. A lone Esc key press
/// is reported once this passes with nothing following.
const ESC_TIMEOUT_MS: i32 = 50;

/// Reads one byte from stdin. A `timeout_ms` of -1 waits forever.
fn read_byte(timeout_ms: i32) -> Rd {
    unsafe {
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let r = libc::poll(&mut pfd, 1, timeout_ms);
        if r < 0 {
            return match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::EINTR) => Rd::Interrupted,
                _ => Rd::Eof,
            };
        }
        if r == 0 {
            return Rd::Timeout;
        }
        let mut b = [0u8; 1];
        let n = libc::read(libc::STDIN_FILENO, b.as_mut_ptr() as *mut libc::c_void, 1);
        if n == 1 {
            Rd::Byte(b[0])
        } else if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            Rd::Interrupted
        } else {
            Rd::Eof
        }
    }
}

fn read_csi() -> Key {
    let mut params = String::new();
    let final_byte = loop {
        match read_byte(ESC_TIMEOUT_MS) {
            Rd::Byte(b) if (0x40..=0x7e).contains(&b) => break b,
            Rd::Byte(b) => {
                params.push(b as char);
                if params.len() > 32 {
                    return Key::Unknown;
                }
            }
            Rd::Eof => return Key::Eof,
            _ => return Key::Unknown,
        }
    };

    // A modifier parameter: ";5" is Ctrl, ";3" is Alt.
    let word_mod = params.ends_with(";5") || params.ends_with(";3");
    match final_byte {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' if params.ends_with(";3") => Key::AltRight,
        b'D' if params.ends_with(";3") => Key::AltLeft,
        b'C' if word_mod => Key::WordRight,
        b'D' if word_mod => Key::WordLeft,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'~' => match params.as_str() {
            "1" | "7" => Key::Home,
            "4" | "8" => Key::End,
            "3" => Key::Delete,
            "3;5" | "3;3" => Key::WordDelete,
            "5" => Key::PageUp,
            "6" => Key::PageDown,
            "200" => Key::Paste,
            _ => Key::Unknown,
        },
        _ => Key::Unknown,
    }
}

fn read_escape() -> Key {
    match read_byte(ESC_TIMEOUT_MS) {
        Rd::Timeout | Rd::Interrupted => Key::Esc,
        Rd::Eof => Key::Eof,
        Rd::Byte(b'[') => read_csi(),
        Rd::Byte(b'O') => match read_byte(ESC_TIMEOUT_MS) {
            Rd::Byte(b'A') => Key::Up,
            Rd::Byte(b'B') => Key::Down,
            Rd::Byte(b'C') => Key::Right,
            Rd::Byte(b'D') => Key::Left,
            Rd::Byte(b'H') => Key::Home,
            Rd::Byte(b'F') => Key::End,
            Rd::Eof => Key::Eof,
            _ => Key::Unknown,
        },
        Rd::Byte(0x7f) | Rd::Byte(0x08) => Key::AltBackspace,
        Rd::Byte(0x1b) => Key::Esc,
        Rd::Byte(b) if (0x20..0x7f).contains(&b) => Key::Alt(b as char),
        Rd::Byte(_) => Key::Unknown,
    }
}

fn read_utf8(first: u8) -> Key {
    let extra = if first >> 5 == 0b110 {
        1
    } else if first >> 4 == 0b1110 {
        2
    } else if first >> 3 == 0b11110 {
        3
    } else {
        return Key::Unknown;
    };
    let mut bytes = vec![first];
    for _ in 0..extra {
        match read_byte(ESC_TIMEOUT_MS) {
            Rd::Byte(b) => bytes.push(b),
            Rd::Eof => return Key::Eof,
            _ => return Key::Unknown,
        }
    }
    match std::str::from_utf8(&bytes).ok().and_then(|s| s.chars().next()) {
        Some(c) => Key::Char(c),
        None => Key::Unknown,
    }
}

/// Reads pasted text up to the marker the terminal sends after it. Call this
/// right after `Key::Paste`.
pub fn read_paste() -> String {
    const END: &[u8] = b"\x1b[201~";
    // Far more than anyone pastes on a command line.
    const LIMIT: usize = 1 << 20;
    let mut bytes: Vec<u8> = Vec::new();
    loop {
        match read_byte(1000) {
            Rd::Byte(b) => {
                bytes.push(b);
                if bytes.ends_with(END) {
                    bytes.truncate(bytes.len() - END.len());
                    break;
                }
                if bytes.len() > LIMIT {
                    break;
                }
            }
            Rd::Interrupted => continue,
            Rd::Timeout | Rd::Eof => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Blocks until a key is pressed, the terminal is resized or input closes.
/// The terminal must be in raw mode.
pub fn read_key() -> Key {
    loop {
        if let Some(key) = read_key_timeout(-1) {
            return key;
        }
    }
}

/// Like `read_key`, but gives up after `timeout_ms` and returns None. It can
/// also return None early when a signal interrupts the wait.
pub fn read_key_timeout(timeout_ms: i32) -> Option<Key> {
    let b = match read_byte(timeout_ms) {
        Rd::Byte(b) => b,
        Rd::Eof => return Some(Key::Eof),
        Rd::Interrupted | Rd::Timeout => {
            if WINCH.swap(false, Ordering::Relaxed) {
                return Some(Key::Resize);
            }
            return None;
        }
    };
    Some(match b {
        0x09 => Key::Tab,
        0x0a | 0x0d => Key::Enter,
        0x1b => read_escape(),
        0x7f => Key::Backspace,
        0x01..=0x1a => Key::Ctrl((b + 0x60) as char),
        0x00 | 0x1c..=0x1f => Key::Unknown,
        0x20..=0x7e => Key::Char(b as char),
        _ => read_utf8(b),
    })
}
