//! The startup banner with the FSH logo (port of neofetch.ts).
//!
//! `~/.fsh_neofetch` holds "on" or "off". The TypeScript version also had
//! code for CPU, GPU, RAM, disk, uptime and IP, but never printed any of it;
//! this prints the same lines it did.

use crate::builtins::VERSION;
use crate::shell::home_dir;
use crate::term::{bold, cyan, dim, gray, white};
use std::io::Write;
use std::path::PathBuf;

const LOGO: [&str; 6] = [
    "  ███████╗███████╗██╗  ██╗ ",
    "  ██╔════╝██╔════╝██║  ██║ ",
    "  █████╗  ███████╗███████║ ",
    "  ██╔══╝  ╚════██║██╔══██║ ",
    "  ██║     ███████║██║  ██║ ",
    "  ╚═╝     ╚══════╝╚═╝  ╚═╝ ",
];
const LOGO_WIDTH: usize = 27;

fn state_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_neofetch")
}

/// True when neofetch is shown at startup.
pub fn is_enabled() -> bool {
    std::fs::read_to_string(state_file())
        .map(|s| s.trim() == "on")
        .unwrap_or(false)
}

pub fn set_enabled(on: bool) -> std::io::Result<()> {
    std::fs::write(state_file(), if on { "on" } else { "off" })
}

fn read_trimmed(path: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// PRETTY_NAME from os-release text.
fn pretty_name(os_release: &str) -> Option<String> {
    os_release.lines().find_map(|line| {
        let value = line.strip_prefix("PRETTY_NAME=")?;
        Some(value.trim().trim_matches('"').to_string())
    })
}

fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|text| pretty_name(&text))
        .unwrap_or_else(|| "Linux".to_string())
}

fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".to_string())
}

pub fn print(out: &mut dyn Write) {
    let kernel = read_trimmed("/proc/sys/kernel/osrelease").unwrap_or_else(|| "unknown".to_string());
    let host = read_trimmed("/proc/sys/kernel/hostname").unwrap_or_else(|| "localhost".to_string());
    let sep = dim(&"─".repeat(40));
    let row = |label: &str, value: &str| format!("  {} {}", cyan(&format!("{:<7}", label)), white(value));

    let info = [
        format!("  {}{}{}", bold(&cyan(&user_name())), gray("@"), bold(&cyan(&host))),
        format!("  {}", sep),
        row("OS", &os_name()),
        row("Kernel", &kernel),
        row("Shell", &format!("fsh v{} (rust)", VERSION)),
        format!("  {}", sep),
        format!("  {}", gray("by Farell Kurniawan · github.com/FKfarell17108")),
    ];

    let _ = writeln!(out);
    for (i, line) in info.iter().enumerate() {
        let logo = match LOGO.get(i) {
            Some(row) => cyan(row),
            None => " ".repeat(LOGO_WIDTH),
        };
        let _ = writeln!(out, "{}  {}", logo, line);
    }
    let _ = writeln!(out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_os_name() {
        let text = "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nID=ubuntu\n";
        assert_eq!(pretty_name(text).as_deref(), Some("Ubuntu 24.04.1 LTS"));
        assert_eq!(pretty_name("NAME=x\n"), None);
    }

    #[test]
    fn logo_rows_are_the_same_width() {
        for row in LOGO {
            assert_eq!(row.chars().count(), LOGO_WIDTH);
        }
    }
}
