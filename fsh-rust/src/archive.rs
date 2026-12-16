//! Archives: packing files into one, unpacking one, and listing what is in
//! it. Used by `Z` and `E` in the file browser, by the preview panel, and by
//! the `archive` and `extract` commands.
//!
//! The work is done by the programs the system already has (`zip`, `unzip`,
//! `tar`, and `7z` or `unrar` when installed); this module knows which one
//! goes with which file name and where the result should end up.

use crate::util::{self, io_error_text, join_path};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Zip,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    SevenZ,
    Rar,
}

/// File name endings and the format each one means. Longer endings first,
/// so that `.tar.gz` is not taken for something else.
const ENDINGS: [(&str, Format); 12] = [
    (".tar.gz", Format::TarGz),
    (".tar.bz2", Format::TarBz2),
    (".tar.xz", Format::TarXz),
    (".tar.zst", Format::TarZst),
    (".tgz", Format::TarGz),
    (".tbz2", Format::TarBz2),
    (".txz", Format::TarXz),
    (".tar", Format::Tar),
    (".zip", Format::Zip),
    (".7z", Format::SevenZ),
    (".rar", Format::Rar),
    (".jar", Format::Zip),
];

/// The format a file name stands for, and the name without its ending.
pub fn split_name(name: &str) -> Option<(&str, Format)> {
    let lower = name.to_lowercase();
    ENDINGS.iter().find_map(|(ending, format)| {
        let stem_len = lower.strip_suffix(ending)?.len();
        // A bare ".zip" is a hidden file, not an archive of nothing.
        (stem_len > 0).then(|| (&name[..stem_len], *format))
    })
}

pub fn is_archive(name: &str) -> bool {
    split_name(name).is_some()
}

fn have(program: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|dir| !dir.is_empty() && Path::new(dir).join(program).is_file())
}

/// The first of the 7-Zip programs that is installed.
fn seven_zip() -> Option<&'static str> {
    ["7z", "7zz", "7za"].into_iter().find(|p| have(p))
}

fn missing(what: &str, package: &str) -> String {
    format!("{} needs a program that is not installed (sudo apt install {})", what, package)
}

/// Runs a program and waits for it. `cancelled` is asked now and then; when
/// it says yes the program is stopped. The error is the last line the
/// program wrote, which is where these tools put the reason.
fn run(mut cmd: Command, cancelled: &mut dyn FnMut() -> bool) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{}: {}", name, io_error_text(&e)))?;

    // Read on the side: a program that complains a lot would otherwise fill
    // the pipe and wait for ever.
    let mut stderr = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stderr.as_mut() {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            text = String::from_utf8_lossy(&bytes).into_owned();
        }
        text
    });

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(io_error_text(&e)),
        }
        if cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".to_string());
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let complaint = reader.join().unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let reason = complaint.lines().map(str::trim).filter(|l| !l.is_empty()).next_back();
    Err(reason.map(str::to_string).unwrap_or_else(|| format!("{} failed", name)))
}

/// A name for a program argument that cannot be taken for an option.
fn plain(name: &str) -> String {
    if name.starts_with('-') {
        format!("./{}", name)
    } else {
        name.to_string()
    }
}

/// Packs `names`, which are relative to `base`, into the new file `dest`.
/// The ending of `dest` decides the format.
pub fn create(dest: &str, base: &str, names: &[String], cancelled: &mut dyn FnMut() -> bool) -> Result<(), String> {
    let file = util::base_name(dest);
    let Some((_, format)) = split_name(&file) else {
        return Err(format!("{}: not an archive name (try .zip or .tar.gz)", file));
    };
    if util::path_exists(dest) {
        return Err(format!("'{}' already exists", file));
    }
    if names.is_empty() {
        return Err("nothing to archive".to_string());
    }
    let items = names.iter().map(|n| plain(n));

    let mut cmd;
    match format {
        Format::Zip => {
            if !have("zip") {
                return Err(missing("making a .zip", "zip"));
            }
            cmd = Command::new("zip");
            cmd.args(["-r", "-q", "-y"]).arg(dest).args(items);
        }
        Format::Tar | Format::TarGz | Format::TarBz2 | Format::TarXz | Format::TarZst => {
            cmd = Command::new("tar");
            match format {
                Format::TarGz => cmd.arg("-z"),
                Format::TarBz2 => cmd.arg("-j"),
                Format::TarXz => cmd.arg("-J"),
                Format::TarZst => cmd.arg("--zstd"),
                _ => &mut cmd,
            };
            cmd.arg("-cf").arg(dest).arg("--").args(items);
        }
        Format::SevenZ => {
            let Some(program) = seven_zip() else {
                return Err(missing("making a .7z", "7zip"));
            };
            cmd = Command::new(program);
            cmd.args(["a", "-bd", "-y"]).arg(dest).args(items);
        }
        Format::Rar => return Err("a .rar cannot be made here; use .zip or .7z".to_string()),
    }
    cmd.current_dir(base);

    let result = run(cmd, cancelled);
    if result.is_err() {
        // Half an archive is worse than none.
        let _ = std::fs::remove_file(dest);
    }
    result
}

/// The command that unpacks `archive` into the folder `into`.
fn unpack_command(archive: &str, format: Format, into: &str) -> Result<Command, String> {
    let mut cmd;
    match format {
        Format::Zip => {
            if !have("unzip") {
                return Err(missing("opening a .zip", "unzip"));
            }
            cmd = Command::new("unzip");
            cmd.args(["-q", "-o"]).arg(archive).arg("-d").arg(into);
        }
        Format::Tar | Format::TarGz | Format::TarBz2 | Format::TarXz | Format::TarZst => {
            // tar sees for itself how the file is compressed.
            cmd = Command::new("tar");
            cmd.arg("-xf").arg(archive).arg("-C").arg(into);
        }
        Format::SevenZ | Format::Rar => {
            if let Some(program) = seven_zip() {
                cmd = Command::new(program);
                cmd.args(["x", "-bd", "-y"]).arg(format!("-o{}", into)).arg(archive);
            } else if format == Format::Rar && have("unrar") {
                cmd = Command::new("unrar");
                cmd.args(["x", "-idq", "-y"]).arg(archive).arg(format!("{}/", into));
            } else {
                let kind = if format == Format::Rar { "opening a .rar" } else { "opening a .7z" };
                return Err(missing(kind, "7zip"));
            }
        }
    }
    Ok(cmd)
}

/// Unpacks `archive` next to the other things in `parent` without ever
/// writing over one of them. An archive that holds a single file or folder
/// gives that file or folder; anything else goes into a new folder named
/// after the archive. Returns the name of what was made.
pub fn extract(archive: &str, parent: &str, cancelled: &mut dyn FnMut() -> bool) -> Result<String, String> {
    let file = util::base_name(archive);
    let Some((stem, format)) = split_name(&file) else {
        return Err(format!("{}: not an archive", file));
    };
    if !Path::new(archive).is_file() {
        return Err(format!("{}: No such file", file));
    }

    // Unpacked out of sight first, so a failure or a cancel leaves nothing.
    let work = join_path(parent, &format!(".fsh-extract-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir(&work).map_err(|e| io_error_text(&e))?;

    let done = unpack_command(archive, format, &work).and_then(|cmd| run(cmd, cancelled));
    let placed = done.and_then(|()| place(&work, parent, stem));
    let _ = std::fs::remove_dir_all(&work);
    placed
}

/// Moves what was unpacked in `work` to its final name in `parent`.
fn place(work: &str, parent: &str, stem: &str) -> Result<String, String> {
    let inside: Vec<String> = std::fs::read_dir(work)
        .map_err(|e| io_error_text(&e))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let (from, name) = match inside.as_slice() {
        [] => return Err("the archive is empty".to_string()),
        [only] => (join_path(work, only), only.clone()),
        _ => (work.to_string(), stem.to_string()),
    };
    let dest = crate::file_ops::unique_dest(parent, &name);
    std::fs::rename(&from, &dest).map_err(|e| io_error_text(&e))?;
    Ok(util::base_name(&dest))
}

/// The names in an archive, for the preview panel. Gives up after `limit`,
/// since a large compressed archive has to be read to the end to be listed.
pub fn list(archive: &str, limit: Duration) -> Option<Vec<String>> {
    let (_, format) = split_name(&util::base_name(archive))?;
    let (program, args): (&str, &[&str]) = match format {
        Format::Zip => ("unzip", &["-Z1"]),
        Format::SevenZ | Format::Rar => return None,
        _ => ("tar", &["-tf"]),
    };
    if !have(program) {
        return None;
    }
    let args: Vec<&str> = args.iter().copied().chain([archive]).collect();
    let text = util::run_capture(program, &args, None, &[], limit)?;
    Some(text.lines().map(str::to_string).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_by_file_name() {
        assert_eq!(split_name("a.zip"), Some(("a", Format::Zip)));
        assert_eq!(split_name("Photos.ZIP"), Some(("Photos", Format::Zip)));
        assert_eq!(split_name("src.tar.gz"), Some(("src", Format::TarGz)));
        assert_eq!(split_name("src.tgz"), Some(("src", Format::TarGz)));
        assert_eq!(split_name("v1.2.tar.xz"), Some(("v1.2", Format::TarXz)));
        assert_eq!(split_name("b.tar"), Some(("b", Format::Tar)));
        assert_eq!(split_name("c.7z"), Some(("c", Format::SevenZ)));
        assert_eq!(split_name("d.rar"), Some(("d", Format::Rar)));
        assert_eq!(split_name("notes.txt"), None);
        assert_eq!(split_name(".zip"), None);
        assert_eq!(split_name("zip"), None);
        assert!(is_archive("x.tar.zst"));
    }

    #[test]
    fn names_that_look_like_options_are_made_safe() {
        assert_eq!(plain("-rf"), "./-rf");
        assert_eq!(plain("a-b"), "a-b");
    }

    fn scratch(tag: &str) -> String {
        let dir = std::env::temp_dir().join(format!("fsh-archive-{}-{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    #[test]
    fn packs_and_unpacks_without_writing_over_anything() {
        let dir = scratch("round");
        std::fs::create_dir(join_path(&dir, "docs")).unwrap();
        std::fs::write(join_path(&dir, "docs/a.txt"), "alpha").unwrap();
        std::fs::write(join_path(&dir, "b.txt"), "beta").unwrap();
        let mut never = || false;

        // Two things in the archive: they come out in a folder named after it.
        let tar = join_path(&dir, "both.tar.gz");
        create(&tar, &dir, &["docs".to_string(), "b.txt".to_string()], &mut never).unwrap();
        assert_eq!(list(&tar, Duration::from_secs(5)).unwrap().len(), 3);
        assert_eq!(extract(&tar, &dir, &mut never).unwrap(), "both");
        assert_eq!(std::fs::read_to_string(join_path(&dir, "both/docs/a.txt")).unwrap(), "alpha");
        // A second time, the first result is left alone.
        assert_eq!(extract(&tar, &dir, &mut never).unwrap(), "both (1)");

        // One folder in the archive: it comes out as itself, under a free name.
        let one = join_path(&dir, "one.tar");
        create(&one, &dir, &["docs".to_string()], &mut never).unwrap();
        assert_eq!(extract(&one, &dir, &mut never).unwrap(), "docs (1)");
        assert_eq!(std::fs::read_to_string(join_path(&dir, "docs/a.txt")).unwrap(), "alpha");

        // An existing archive is never replaced, and nothing is left behind.
        assert!(create(&one, &dir, &["b.txt".to_string()], &mut never).is_err());
        assert!(create(&join_path(&dir, "x.txt"), &dir, &["b.txt".to_string()], &mut never).is_err());
        let leftovers = std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".fsh-extract"));
        assert!(!leftovers);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_archive_leaves_nothing_behind() {
        let dir = scratch("broken");
        let bad = join_path(&dir, "bad.tar.gz");
        std::fs::write(&bad, "this is not an archive").unwrap();
        assert!(extract(&bad, &dir, &mut || false).is_err());
        let names: Vec<String> =
            std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["bad.tar.gz"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
