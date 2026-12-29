//! Update notice and `fsh update` (Rust edition only).
//!
//! Once a day an interactive shell asks GitHub, in the background, for the
//! latest release and keeps the answer in `~/.cache/fsh/update.json`. When
//! that release is newer than this binary, the next terminal that opens says
//! so, with the release title and the first lines of what changed. Nothing is
//! installed until the user runs `fsh update`, which shows everything that
//! changed, asks, downloads the binary for this machine, checks it against the
//! release's SHA256SUMS and replaces the running binary in place.
//!
//! The network is reached through `curl`, so the shell needs no HTTP or TLS
//! code of its own. `FSH_UPDATE=off` stops the daily check and the notice;
//! `fsh update` still works when typed. `FSH_UPDATE_API` and `FSH_UPDATE_BASE`
//! point the check and the downloads elsewhere (the tests use `file://`).

use crate::builtins::VERSION;
use crate::shell::home_dir;
use crate::term::{bold, cyan, gray, green, red, yellow};
use crate::util;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use unicode_width::UnicodeWidthChar;

const REPO: &str = "FKfarell17108/fsh";
/// How long an answer from GitHub is trusted before asking again.
const CHECK_EVERY_MS: u64 = 24 * 60 * 60 * 1000;
/// Lines of the release notes shown in the notice.
const NOTICE_LINES: usize = 3;

/// A published release, as much of it as fsh uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    /// "3.11.0", without the leading "v".
    pub version: String,
    /// "Updates": the words after the dash in "fsh v3.11.0 - Updates".
    pub title: String,
    /// The changelog entry: a list of "- ..." lines.
    pub notes: String,
}

fn api_url() -> String {
    std::env::var("FSH_UPDATE_API")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{}/releases/latest", REPO))
}

fn download_base() -> String {
    std::env::var("FSH_UPDATE_BASE")
        .unwrap_or_else(|_| format!("https://github.com/{}/releases/download", REPO))
}

fn cache_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".cache").join("fsh").join("update.json")
}

/// True when `FSH_UPDATE=off` (or `0`, `no`, `false`) turns the check off.
fn disabled() -> bool {
    matches!(
        std::env::var("FSH_UPDATE").unwrap_or_default().to_lowercase().as_str(),
        "off" | "0" | "no" | "false"
    )
}

/// True when version `a` is newer than version `b`. Versions are dotted
/// numbers; anything after a `-` (a pre-release) is ignored.
pub fn is_newer(a: &str, b: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        let v = v.trim().trim_start_matches('v');
        let v = v.split('-').next().unwrap_or(v);
        v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
    }
    let (mut a, mut b) = (parts(a), parts(b));
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

/// Reads GitHub's answer for the latest release.
pub fn parse_release(json: &str) -> Option<Release> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let tag = value.get("tag_name")?.as_str()?;
    let version = tag.trim_start_matches('v').to_string();
    if version.is_empty() {
        return None;
    }
    let name = value.get("name").and_then(|n| n.as_str()).unwrap_or("");
    // "fsh v3.11.0 - Updates" -> "Updates"; a name of another shape is kept.
    let title = match name.split_once(" - ") {
        Some((_, rest)) => rest.trim().to_string(),
        None => name.trim().to_string(),
    };
    let body = value.get("body").and_then(|b| b.as_str()).unwrap_or("");
    Some(Release { version, title, notes: notes_only(body) })
}

/// The changelog part of a release text: everything before the "---" that
/// starts the install lines the release workflow adds under it.
fn notes_only(body: &str) -> String {
    let body = body.replace("\r\n", "\n");
    let mut out = Vec::new();
    for line in body.lines() {
        if line.trim() == "---" {
            break;
        }
        out.push(line);
    }
    out.join("\n").trim().to_string()
}

/// Markdown that reads badly in a terminal, made plain: `**bold**` loses
/// its stars.
fn plain(line: &str) -> String {
    line.replace("**", "")
}

/// Cuts `text` to `width` columns, ending with "…" when it was longer.
fn fit(text: &str, width: usize) -> String {
    if text.chars().map(|c| c.width().unwrap_or(0)).sum::<usize>() <= width {
        return text.to_string();
    }
    let mut used = 0;
    let mut out = String::new();
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width.saturating_sub(1) {
            out.push('…');
            return out;
        }
        used += w;
        out.push(c);
    }
    out
}

// ── Cache ────────────────────────────────────────────────────────────────────

struct Cache {
    checked_ms: u64,
    release: Option<Release>,
}

fn read_cache() -> Option<Cache> {
    let text = std::fs::read_to_string(cache_file()).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let checked_ms = value.get("checked").and_then(|c| c.as_u64()).unwrap_or(0);
    let field = |k: &str| value.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let version = field("version");
    let release = if version.is_empty() {
        None
    } else {
        Some(Release { version, title: field("title"), notes: field("notes") })
    };
    Some(Cache { checked_ms, release })
}

fn write_cache(release: Option<&Release>) {
    let path = cache_file();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let value = match release {
        Some(r) => serde_json::json!({
            "checked": util::now_ms(),
            "version": r.version,
            "title": r.title,
            "notes": r.notes,
        }),
        None => serde_json::json!({ "checked": util::now_ms() }),
    };
    // Written beside and renamed, so a shell reading it never sees half.
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    if std::fs::write(&tmp, value.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

// ── Asking GitHub ────────────────────────────────────────────────────────────

fn fetch_release(timeout: Duration) -> Option<Release> {
    let secs = timeout.as_secs().max(1).to_string();
    let url = api_url();
    let out = util::run_capture_detached(
        "curl",
        &["-fsSL", "--max-time", &secs, "-H", "Accept: application/vnd.github+json", &url],
        &[],
        timeout + Duration::from_secs(2),
    )?;
    parse_release(&out)
}

/// Starts the daily check in the background, when it is due. The answer is
/// for the next terminal: this one never waits for the network.
pub fn check_in_background() {
    if disabled() {
        return;
    }
    if let Some(cache) = read_cache() {
        if util::now_ms().saturating_sub(cache.checked_ms) < CHECK_EVERY_MS {
            return;
        }
    }
    std::thread::spawn(|| {
        let previous = read_cache().and_then(|c| c.release);
        match fetch_release(Duration::from_secs(15)) {
            Some(release) => write_cache(Some(&release)),
            // Offline, or no release yet: try again tomorrow, keeping what
            // was known, so every new terminal does not ask again.
            None => write_cache(previous.as_ref()),
        }
    });
}

/// The lines shown when a terminal opens and a newer release is known.
pub fn notice_text(release: &Release, current: &str, width: usize) -> Option<String> {
    if !is_newer(&release.version, current) {
        return None;
    }
    let width = width.max(20);
    let mut head = format!("fsh v{} is available (this is v{})", release.version, current);
    if !release.title.is_empty() {
        head.push_str(": ");
        head.push_str(&release.title);
    }
    let mut out = format!("  {}\n", yellow(&fit(&head, width - 2)));
    let lines: Vec<&str> = release.notes.lines().filter(|l| !l.trim().is_empty()).collect();
    for line in lines.iter().take(NOTICE_LINES) {
        out.push_str(&format!("  {}\n", gray(&fit(&plain(line.trim()), width - 2))));
    }
    if lines.len() > NOTICE_LINES {
        out.push_str(&format!("  {}\n", gray(&format!("  and {} more", lines.len() - NOTICE_LINES))));
    }
    out.push_str(&format!(
        "  {} {} {}\n",
        gray("Run"),
        cyan("fsh update"),
        gray("to see everything that changed and install it.")
    ));
    Some(out)
}

/// Prints the notice when the cache knows of a newer release.
pub fn print_notice(out: &mut impl Write) {
    if disabled() {
        return;
    }
    let Some(release) = read_cache().and_then(|c| c.release) else {
        return;
    };
    let (cols, _) = crate::term::size();
    if let Some(text) = notice_text(&release, VERSION, cols) {
        let _ = write!(out, "{}", text);
        let _ = out.flush();
    }
}

// ── fsh update ───────────────────────────────────────────────────────────────

/// Name of the release file for this machine.
fn asset_name() -> Option<String> {
    match std::env::consts::ARCH {
        arch @ ("x86_64" | "aarch64") => Some(format!("fsh-{}-linux", arch)),
        _ => None,
    }
}

fn download(url: &str, to: &Path) -> Result<(), String> {
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "--max-time", "300", "-o"])
        .arg(to)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|_| "curl is not installed".to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("could not download {}", url))
    }
}

/// SHA-256 of a file in hex, through `sha256sum` or `shasum -a 256`.
fn sha256_of(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    let out = util::run_capture("sha256sum", &[path], None, &[], Duration::from_secs(30))
        .or_else(|| util::run_capture("shasum", &["-a", "256", path], None, &[], Duration::from_secs(30)))?;
    let hash = out.split_whitespace().next()?.to_lowercase();
    (hash.len() == 64).then_some(hash)
}

/// The hash SHA256SUMS lists for `name`.
pub fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        (file == name).then(|| hash.to_lowercase())
    })
}

fn ask(question: &str) -> bool {
    print!("{} ", question);
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Downloads `release`, checks it and puts it where `exe` is.
fn install(release: &Release, exe: &Path) -> Result<(), String> {
    let asset = asset_name()
        .ok_or_else(|| format!("there is no release for this machine ({})", std::env::consts::ARCH))?;
    let dir = exe.parent().ok_or("cannot tell where fsh is installed")?;
    let base = format!("{}/v{}", download_base().trim_end_matches('/'), release.version);

    // Downloaded beside the binary, so the final step is a rename on one
    // filesystem: a terminal opening in between sees the old or the new
    // binary, never half of one.
    let tmp = dir.join(format!(".fsh-update-{}", std::process::id()));
    let sums_tmp = dir.join(format!(".fsh-update-{}.sums", std::process::id()));
    let cleanup = || {
        let _ = std::fs::remove_file(&tmp);
        let _ = std::fs::remove_file(&sums_tmp);
    };

    let result = (|| {
        std::fs::write(&tmp, b"").map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                format!("{} is not writable; run: sudo {} update", dir.display(), exe.display())
            } else {
                format!("cannot write in {}: {}", dir.display(), util::io_error_text(&e))
            }
        })?;
        println!("{}", gray(&format!("  downloading {}", asset)));
        download(&format!("{}/{}", base, asset), &tmp)?;
        download(&format!("{}/SHA256SUMS", base), &sums_tmp)?;

        let sums = std::fs::read_to_string(&sums_tmp).map_err(|_| "cannot read SHA256SUMS".to_string())?;
        let expected = sum_for(&sums, &asset).ok_or_else(|| format!("SHA256SUMS has no line for {}", asset))?;
        let actual = sha256_of(&tmp).ok_or("cannot compute the checksum (sha256sum is missing)")?;
        if actual != expected {
            return Err(format!("checksum mismatch for {}: the download is not the published file", asset));
        }
        println!("{}", gray("  checksum matches"));

        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| util::io_error_text(&e))?;
        let reported = util::run_capture(tmp.to_str().unwrap_or(""), &["--version"], None, &[], Duration::from_secs(10))
            .unwrap_or_default();
        if !reported.contains(&format!("v{}", release.version)) {
            return Err(format!("the downloaded binary does not start as v{}", release.version));
        }
        std::fs::rename(&tmp, exe).map_err(|e| format!("cannot replace {}: {}", exe.display(), util::io_error_text(&e)))
    })();
    cleanup();
    result
}

/// `fsh update [--check] [--yes]`. Returns the exit status.
pub fn update_main(args: &[String]) -> i32 {
    let check_only = args.iter().any(|a| a == "--check");
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    if let Some(other) = args.iter().find(|a| !matches!(a.as_str(), "--check" | "--yes" | "-y")) {
        eprintln!("fsh: update: unknown option {}", other);
        eprintln!("usage: fsh update [--check] [--yes]");
        return 2;
    }

    println!("{}", gray("  checking for a new version..."));
    let Some(release) = fetch_release(Duration::from_secs(30)) else {
        eprintln!("fsh: update: could not reach GitHub (is curl installed and the network up?)");
        return 1;
    };
    write_cache(Some(&release));

    if !is_newer(&release.version, VERSION) {
        println!("  {}", green(&format!("fsh v{} is the latest version.", VERSION)));
        return 0;
    }

    let mut head = format!("fsh v{}", release.version);
    if !release.title.is_empty() {
        head.push_str(&format!(" - {}", release.title));
    }
    println!();
    println!("  {}  {}", bold(&head), gray(&format!("(you have v{})", VERSION)));
    println!();
    for line in release.notes.lines() {
        println!("  {}", plain(line));
    }
    println!();
    if check_only {
        println!("  {} {}", gray("Install it with"), cyan("fsh update"));
        return 0;
    }

    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(_) => {
            eprintln!("fsh: update: cannot tell where fsh is installed");
            return 1;
        }
    };
    let interactive = crate::term::is_tty(libc::STDIN_FILENO);
    if !yes {
        if !interactive {
            eprintln!("fsh: update: not a terminal; run fsh update --yes to install without asking");
            return 1;
        }
        if !ask(&format!("  Install fsh v{} into {}? [y/N]", release.version, exe.display())) {
            println!("  {}", gray("Not installed."));
            return 0;
        }
    }

    match install(&release, &exe) {
        Ok(()) => {
            println!("  {}", green(&format!("Updated to fsh v{}.", release.version)));
            println!("  {}", gray("Open a new terminal to use it."));
            0
        }
        Err(message) => {
            eprintln!("{} {}", red("fsh: update:"), message);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert!(is_newer("3.11.0", "3.10.1"));
        assert!(is_newer("v3.10.10", "3.10.9"));
        assert!(is_newer("4.0", "3.99.99"));
        assert!(!is_newer("3.10.1", "3.10.1"));
        assert!(!is_newer("3.10.0", "3.10.1"));
        assert!(!is_newer("3.10.1-rc1", "3.10.1"));
        assert!(!is_newer("3.10", "3.10.0"));
    }

    #[test]
    fn release_from_github() {
        let json = r#"{"tag_name":"v3.11.0","name":"fsh v3.11.0 - Updates",
            "body":"- One\r\n- Two\r\n\r\n---\r\n\r\n**Install:** `curl ...`"}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.version, "3.11.0");
        assert_eq!(r.title, "Updates");
        assert_eq!(r.notes, "- One\n- Two");
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_none());
        assert!(parse_release("not json").is_none());
    }

    #[test]
    fn notice_only_for_a_newer_release() {
        let r = Release {
            version: "3.11.0".into(),
            title: "Updates".into(),
            notes: "- **First** thing\n- Second\n\n- Third\n- Fourth\n- Fifth".into(),
        };
        let text = crate::term::strip_ansi(&notice_text(&r, "3.10.1", 80).unwrap());
        assert!(text.contains("fsh v3.11.0 is available (this is v3.10.1): Updates"));
        assert!(text.contains("- First thing"));
        assert!(text.contains("- Third"));
        assert!(!text.contains("- Fourth"));
        assert!(text.contains("and 2 more"));
        assert!(text.contains("fsh update"));
        assert!(notice_text(&r, "3.11.0", 80).is_none());
        assert!(notice_text(&r, "3.12.0", 80).is_none());
    }

    #[test]
    fn long_lines_are_cut() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(fit("abcd", 4), "abcd");
    }

    #[test]
    fn checksum_lines() {
        let sums = "aaaa  fsh-x86_64-linux\nBBBB *fsh-aarch64-linux\n";
        assert_eq!(sum_for(sums, "fsh-x86_64-linux").as_deref(), Some("aaaa"));
        assert_eq!(sum_for(sums, "fsh-aarch64-linux").as_deref(), Some("bbbb"));
        assert_eq!(sum_for(sums, "fsh-riscv-linux"), None);
    }
}
