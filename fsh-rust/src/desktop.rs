//! Working with the desktop around the shell: telling the terminal where the
//! shell is and where each command starts, opening things with their
//! application, and the clipboard.
//!
//! Under WSL the desktop is Windows, reached through the programs Windows
//! itself ships (`explorer.exe`, `clip.exe`, `powershell.exe`). Elsewhere the
//! usual Linux tools are used when they are installed.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Name of the WSL distribution, when running under WSL.
pub fn wsl_distro() -> Option<String> {
    std::env::var("WSL_DISTRO_NAME").ok().filter(|name| !name.is_empty())
}

/// An absolute Linux path as Windows names it: `/mnt/c/Users` is
/// `C:\Users`, anything else is reached through `\\wsl.localhost\<distro>`.
pub fn windows_path(path: &str, distro: &str) -> String {
    let rest = path.strip_prefix("/mnt/").unwrap_or("");
    let mut parts = rest.splitn(2, '/');
    let drive = parts.next().unwrap_or("");
    if drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic() {
        let tail = parts.next().unwrap_or("").replace('/', "\\");
        return format!("{}:\\{}", drive.to_ascii_uppercase(), tail);
    }
    format!("\\\\wsl.localhost\\{}{}", distro, path.replace('/', "\\"))
}

// --- Marks for the terminal -------------------------------------------------

/// Whether the terminal is told about the folder and the prompts. Off when
/// output is not a terminal, on terminals known not to take such codes, and
/// with `FSH_NO_MARKS` set.
pub fn marks_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let term = std::env::var("TERM").unwrap_or_default();
        crate::term::is_tty(libc::STDOUT_FILENO)
            && !matches!(term.as_str(), "" | "dumb" | "linux")
            && std::env::var_os("FSH_NO_MARKS").is_none()
    })
}

/// Start of the prompt, end of the prompt (where typing starts), and start
/// of a command's output (OSC 133, "semantic prompt" marks). A terminal that
/// knows them can jump from command to command.
pub const PROMPT_START: &str = "\x1b]133;A\x07";
pub const PROMPT_END: &str = "\x1b]133;B\x07";
pub const OUTPUT_START: &str = "\x1b]133;C\x07";

/// End of a command, with its exit status.
pub fn command_end(code: i32) -> String {
    format!("\x1b]133;D;{}\x07", code)
}

/// Tells the terminal which folder the shell is in, so that a new tab or
/// pane can start there. Windows Terminal takes a Windows path (OSC 9;9);
/// other terminals a `file://` address (OSC 7).
pub fn folder_mark(cwd: &Path) -> String {
    let path = cwd.to_string_lossy();
    // A control character in a folder name must not end the code early.
    if path.chars().any(|c| c.is_control()) {
        return String::new();
    }
    match wsl_distro() {
        Some(distro) => format!("\x1b]9;9;{}\x1b\\", windows_path(&path, &distro)),
        None => {
            let mut address = String::new();
            for b in path.bytes() {
                if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
                    address.push(b as char);
                } else {
                    address.push_str(&format!("%{:02X}", b));
                }
            }
            format!("\x1b]7;file://{}\x1b\\", address)
        }
    }
}

// --- Helper programs --------------------------------------------------------

/// Finds `name` on PATH, or at `fallback`: WSL can be set up to leave the
/// Windows folders out of PATH.
fn helper(name: &str, fallback: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .chain((!fallback.is_empty()).then(|| PathBuf::from(fallback)))
        .find(|full| full.is_file())
}

fn explorer() -> Option<PathBuf> {
    helper("explorer.exe", "/mnt/c/Windows/explorer.exe")
}

/// The program that opens something with the application the desktop uses
/// for it: Explorer under WSL, `xdg-open` elsewhere.
pub fn opener() -> Option<PathBuf> {
    match wsl_distro() {
        Some(_) => explorer(),
        None => helper("xdg-open", ""),
    }
}

fn clip_exe() -> Option<PathBuf> {
    helper("clip.exe", "/mnt/c/Windows/System32/clip.exe")
}

fn powershell() -> Option<PathBuf> {
    helper("powershell.exe", "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe")
}

// --- open -------------------------------------------------------------------

/// True for something that is an address rather than a file: `https://x`,
/// `mailto:someone`.
fn is_address(target: &str) -> bool {
    let scheme_end = match target.find(':') {
        Some(i) if i > 1 => i,
        _ => return false,
    };
    let scheme = &target[..scheme_end];
    let rest = &target[scheme_end + 1..];
    scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && (rest.starts_with("//") || scheme == "mailto")
}

/// The `open` builtin: opens folders, files and addresses with the
/// application the desktop uses for them. Without arguments it opens the
/// current folder.
pub fn open(args: &[String]) -> i32 {
    let here = [".".to_string()];
    let targets = if args.is_empty() { &here[..] } else { args };
    let distro = wsl_distro();
    let program = match &distro {
        Some(_) => explorer(),
        None => helper("xdg-open", ""),
    };
    let Some(program) = program else {
        let name = if distro.is_some() { "explorer.exe" } else { "xdg-open" };
        eprintln!("fsh: open: {} was not found", name);
        return 127;
    };

    let mut code = 0;
    for target in targets {
        let what = if is_address(target) {
            target.clone()
        } else {
            let full = match std::fs::canonicalize(target) {
                Ok(full) => full.to_string_lossy().into_owned(),
                Err(e) => {
                    eprintln!("fsh: open: {}: {}", target, crate::util::io_error_text(&e));
                    code = 1;
                    continue;
                }
            };
            match &distro {
                Some(distro) => windows_path(&full, distro),
                None => full,
            }
        };
        let started = Command::new(&program)
            .arg(&what)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match started {
            // Explorer hands the request on and leaves at once; its exit
            // status says nothing, so it is not looked at. A Linux opener
            // may stay for as long as the application does, so it is left
            // to itself.
            Ok(mut child) => {
                if distro.is_some() {
                    let _ = child.wait();
                }
            }
            Err(e) => {
                eprintln!("fsh: open: {}: {}", target, crate::util::io_error_text(&e));
                code = 1;
            }
        }
    }
    code
}

// --- Clipboard --------------------------------------------------------------

/// Text as the Windows clipboard wants it from `clip.exe`: UTF-16 with a
/// byte order mark (plain UTF-8 turns every non-English letter into
/// nonsense) and Windows line ends.
fn windows_clip_bytes(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe];
    let mut previous = '\0';
    for c in text.chars() {
        if c == '\n' && previous != '\r' {
            bytes.extend_from_slice(&[b'\r', 0]);
        }
        let mut units = [0u16; 2];
        for unit in c.encode_utf16(&mut units) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        previous = c;
    }
    bytes
}

/// What was read back from the clipboard, as Linux text: no byte order mark,
/// Linux line ends, and one newline at the end.
fn clean_clipboard(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text).replace("\r\n", "\n");
    let mut text = text.trim_end_matches('\n').to_string();
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// Feeds `bytes` to a program's stdin and waits for it.
fn feed(program: &Path, args: &[&str], bytes: &[u8]) -> std::io::Result<bool> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(bytes)?;
    }
    Ok(child.wait()?.success())
}

/// `copy`: puts its input on the clipboard. The input is the files named,
/// or what is piped in. One newline at the end is left off, so that the
/// output of a command can be pasted without running or breaking a line.
///
/// Runs as its own process (the shell starts itself for it), which is what
/// lets it sit at the end of a pipeline.
pub fn copy_main(args: &[String]) -> i32 {
    let mut input = Vec::new();
    if args.is_empty() {
        if crate::term::is_tty(libc::STDIN_FILENO) {
            eprintln!("fsh: copy: nothing to copy (use `command | copy` or `copy FILE`)");
            return 1;
        }
        if let Err(e) = std::io::stdin().read_to_end(&mut input) {
            eprintln!("fsh: copy: {}", crate::util::io_error_text(&e));
            return 1;
        }
    }
    for name in args {
        match std::fs::read(name) {
            Ok(mut bytes) => input.append(&mut bytes),
            Err(e) => {
                eprintln!("fsh: copy: {}: {}", name, crate::util::io_error_text(&e));
                return 1;
            }
        }
    }

    let text = String::from_utf8_lossy(&input);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let text = text.strip_suffix('\r').unwrap_or(text);

    let done = if wsl_distro().is_some() {
        match clip_exe() {
            Some(clip) => feed(&clip, &[], &windows_clip_bytes(text)),
            None => {
                eprintln!("fsh: copy: clip.exe was not found");
                return 127;
            }
        }
    } else {
        let tools: [(&str, &[&str]); 3] =
            [("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["-ib"])];
        match tools.iter().find_map(|(name, args)| helper(name, "").map(|p| (p, *args))) {
            Some((tool, args)) => feed(&tool, args, text.as_bytes()),
            None => {
                eprintln!("fsh: copy: no clipboard program found (wl-copy, xclip or xsel)");
                return 127;
            }
        }
    };
    match done {
        Ok(true) => 0,
        Ok(false) => {
            eprintln!("fsh: copy: the clipboard program failed");
            1
        }
        Err(e) => {
            eprintln!("fsh: copy: {}", crate::util::io_error_text(&e));
            1
        }
    }
}

/// `clipboard`: prints the text on the clipboard.
pub fn clipboard_main() -> i32 {
    let output = if wsl_distro().is_some() {
        let Some(shell) = powershell() else {
            eprintln!("fsh: clipboard: powershell.exe was not found");
            return 127;
        };
        Command::new(shell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Get-Clipboard -Raw",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
    } else {
        let tools: [(&str, &[&str]); 3] =
            [("wl-paste", &["-n"]), ("xclip", &["-selection", "clipboard", "-o"]), ("xsel", &["-ob"])];
        match tools.iter().find_map(|(name, args)| helper(name, "").map(|p| (p, *args))) {
            Some((tool, args)) => Command::new(tool).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output(),
            None => {
                eprintln!("fsh: clipboard: no clipboard program found (wl-paste, xclip or xsel)");
                return 127;
            }
        }
    };
    match output {
        Ok(output) => {
            let text = clean_clipboard(&output.stdout);
            let mut stdout = std::io::stdout();
            let _ = stdout.write_all(text.as_bytes());
            let _ = stdout.flush();
            if output.status.success() {
                0
            } else {
                1
            }
        }
        Err(e) => {
            eprintln!("fsh: clipboard: {}", crate::util::io_error_text(&e));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_paths_as_windows_names_them() {
        assert_eq!(windows_path("/mnt/c/Users/me", "Ubuntu"), "C:\\Users\\me");
        assert_eq!(windows_path("/mnt/d", "Ubuntu"), "D:\\");
        assert_eq!(windows_path("/home/me/x y", "Ubuntu"), "\\\\wsl.localhost\\Ubuntu\\home\\me\\x y");
        assert_eq!(windows_path("/", "Ubuntu"), "\\\\wsl.localhost\\Ubuntu\\");
        // Not a drive: a folder that only looks like one.
        assert_eq!(windows_path("/mnt/data/x", "Deb"), "\\\\wsl.localhost\\Deb\\mnt\\data\\x");
        assert_eq!(windows_path("/mnt", "Deb"), "\\\\wsl.localhost\\Deb\\mnt");
    }

    #[test]
    fn tells_addresses_from_files() {
        assert!(is_address("https://example.com/a?b=1&c=2"));
        assert!(is_address("mailto:someone@example.com"));
        assert!(is_address("file:///tmp/x"));
        assert!(!is_address("notes.txt"));
        assert!(!is_address("a:b"));
        assert!(!is_address("dir/with:colon//x"));
        assert!(!is_address("c://x"));
    }

    #[test]
    fn clipboard_text_both_ways() {
        // BOM, then UTF-16LE, with \n turned into \r\n.
        assert_eq!(windows_clip_bytes("a\nb"), [0xff, 0xfe, b'a', 0, b'\r', 0, b'\n', 0, b'b', 0]);
        assert_eq!(windows_clip_bytes("a\r\nb"), [0xff, 0xfe, b'a', 0, b'\r', 0, b'\n', 0, b'b', 0]);
        assert_eq!(windows_clip_bytes("é"), [0xff, 0xfe, 0xe9, 0]);
        assert_eq!(windows_clip_bytes("😀").len(), 2 + 4);

        assert_eq!(clean_clipboard("\u{feff}one\r\ntwo\r\n\r\n".as_bytes()), "one\ntwo\n");
        assert_eq!(clean_clipboard(b""), "");
    }
}
