//! The applications a file or folder can be opened with (Rust edition only):
//! the editors that run in the terminal, and the desktop applications that
//! are installed, which under WSL are those of Windows.
//!
//! Nothing is searched for by scanning: each known application is looked
//! for where it installs itself. `FSH_OPEN_WITH` adds others, as
//! `Name=/path/to/program` pairs split by commas.

use crate::desktop;
use crate::shell::home_dir;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Editors that run in the terminal, in the order they are offered.
const TERMINAL_EDITORS: [&str; 8] = ["nvim", "vim", "vi", "nano", "emacs", "micro", "hx", "helix"];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How {
    /// Runs in the terminal and takes it over until it is closed.
    Terminal,
    /// A program that takes the path as Linux writes it. The launchers that
    /// VS Code, Cursor and Zed install for WSL are of this kind.
    Linux,
    /// A Windows program: the path is given the way Windows writes it.
    Windows,
    /// Whatever the desktop uses for this kind of file.
    Default,
}

#[derive(Clone, PartialEq, Debug)]
pub struct App {
    pub name: String,
    pub program: String,
    pub how: How,
    /// True when it can open a folder as well as a file.
    pub folders: bool,
}

/// A desktop application and the places it may be installed in.
struct Known {
    name: &'static str,
    /// Its name on PATH, for a Linux desktop. Empty when it has none.
    on_path: &'static str,
    /// Under the folder of a Windows user.
    in_user: &'static str,
    /// Under the Windows drive.
    in_drive: &'static str,
    how: How,
    folders: bool,
}

const KNOWN: [Known; 6] = [
    Known {
        name: "VS Code",
        on_path: "code",
        in_user: "AppData/Local/Programs/Microsoft VS Code/bin/code",
        in_drive: "Program Files/Microsoft VS Code/bin/code",
        how: How::Linux,
        folders: true,
    },
    Known {
        name: "Cursor",
        on_path: "cursor",
        in_user: "AppData/Local/Programs/cursor/resources/app/bin/cursor",
        in_drive: "",
        how: How::Linux,
        folders: true,
    },
    Known {
        name: "Zed",
        on_path: "zed",
        in_user: "AppData/Local/Programs/Zed/bin/zed",
        in_drive: "Program Files/Zed/bin/zed",
        how: How::Linux,
        folders: true,
    },
    Known {
        name: "Sublime Text",
        on_path: "subl",
        in_user: "",
        in_drive: "Program Files/Sublime Text/sublime_text.exe",
        how: How::Windows,
        folders: true,
    },
    Known {
        name: "Notepad++",
        on_path: "",
        in_user: "",
        in_drive: "Program Files/Notepad++/notepad++.exe",
        how: How::Windows,
        folders: false,
    },
    Known {
        name: "Notepad",
        on_path: "",
        in_user: "",
        in_drive: "Windows/System32/notepad.exe",
        how: How::Windows,
        folders: false,
    },
];

fn on_path(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| Path::new(dir).join(name))
        .find(|full| crate::exec_cache::is_executable(full))
}

/// Where the Windows drive is. Tests point this at a folder of their own.
fn windows_drive() -> PathBuf {
    PathBuf::from(std::env::var("FSH_WINDOWS_DRIVE").unwrap_or_else(|_| "/mnt/c".to_string()))
}

/// The folders of the Windows users, the one named like the Linux user first.
fn windows_users(drive: &Path) -> Vec<PathBuf> {
    let me = std::env::var("USER").unwrap_or_default().to_lowercase();
    let mut users: Vec<PathBuf> = std::fs::read_dir(drive.join("Users"))
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    users.sort_by_key(|p| {
        let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        (!(me.starts_with(&name) || name.starts_with(&me)), name)
    });
    users
}

/// Reads `FSH_OPEN_WITH`. A program that ends in `.exe` is a Windows one.
pub fn parse_custom(setting: &str) -> Vec<App> {
    setting
        .split(',')
        .filter_map(|pair| {
            let (name, program) = pair.split_once('=')?;
            let (name, program) = (name.trim(), program.trim());
            if name.is_empty() || program.is_empty() {
                return None;
            }
            let how = if program.to_lowercase().ends_with(".exe") { How::Windows } else { How::Linux };
            Some(App { name: name.to_string(), program: program.to_string(), how, folders: true })
        })
        .collect()
}

/// The editors that run in the terminal and are installed.
pub fn terminal_apps() -> Vec<App> {
    TERMINAL_EDITORS
        .iter()
        .filter(|name| on_path(name).is_some())
        .map(|name| App { name: name.to_string(), program: name.to_string(), how: How::Terminal, folders: false })
        .collect()
}

/// The desktop applications that are installed, the user's own first, and
/// last the application the desktop itself would pick.
pub fn desktop_apps() -> Vec<App> {
    let mut apps = parse_custom(&std::env::var("FSH_OPEN_WITH").unwrap_or_default());
    apps.retain(|app| Path::new(&app.program).is_file());

    let wsl = desktop::wsl_distro().is_some();
    let drive = windows_drive();
    let users = if wsl { windows_users(&drive) } else { Vec::new() };
    for known in &KNOWN {
        if apps.iter().any(|a| a.name.eq_ignore_ascii_case(known.name)) {
            continue;
        }
        let mut places: Vec<PathBuf> = on_path(known.on_path).into_iter().collect();
        if wsl {
            if !known.in_user.is_empty() {
                places.extend(users.iter().map(|user| user.join(known.in_user)));
            }
            if !known.in_drive.is_empty() {
                places.push(drive.join(known.in_drive));
            }
        }
        if let Some(found) = places.into_iter().find(|p| p.is_file()) {
            // Found on PATH it is a Linux program, whatever it is elsewhere.
            let how = if found.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) { known.how } else { How::Linux };
            apps.push(App {
                name: known.name.to_string(),
                program: found.to_string_lossy().into_owned(),
                how,
                folders: known.folders,
            });
        }
    }

    if let Some(opener) = desktop::opener() {
        apps.push(App {
            name: "Default app".to_string(),
            program: opener.to_string_lossy().into_owned(),
            how: How::Default,
            folders: true,
        });
    }
    apps
}

/// The name an application is shown under for this kind of target: for a
/// folder the default application of Windows is File Explorer.
pub fn label(app: &App, folder: bool) -> &str {
    if app.how == How::Default && folder && desktop::wsl_distro().is_some() {
        "File Explorer"
    } else {
        &app.name
    }
}

/// Starts a desktop application on `path` and leaves it to itself.
pub fn launch(app: &App, path: &str) -> Result<(), String> {
    use std::os::unix::process::CommandExt;

    let distro = desktop::wsl_distro();
    let target = match (app.how, &distro) {
        (How::Windows | How::Default, Some(distro)) => desktop::windows_path(path, distro),
        _ => path.to_string(),
    };
    let started = Command::new(&app.program)
        .arg(&target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own group: Ctrl+C at the prompt is not meant for it.
        .process_group(0)
        .spawn();
    match started {
        Ok(mut child) => {
            // Collected whenever it ends, so that nothing is left behind.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok(())
        }
        Err(e) => Err(crate::util::io_error_text(&e)),
    }
}

// --- The last choice ----------------------------------------------------------

fn choice_file() -> PathBuf {
    PathBuf::from(home_dir()).join(".fsh_open_with")
}

/// The application chosen last time for a file or for a folder.
pub fn last_choice(folder: bool) -> Option<String> {
    let text = std::fs::read_to_string(choice_file()).ok()?;
    let key = if folder { "folder|" } else { "file|" };
    text.lines().find_map(|line| line.strip_prefix(key)).map(str::to_string)
}

pub fn remember_choice(folder: bool, name: &str) {
    let other = last_choice(!folder);
    let mut text = String::new();
    for (is_folder, value) in [(folder, Some(name.to_string())), (!folder, other)] {
        if let Some(value) = value {
            text.push_str(&format!("{}|{}\n", if is_folder { "folder" } else { "file" }, value));
        }
    }
    let _ = std::fs::write(choice_file(), text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_users_own_applications() {
        let apps = parse_custom("Mine=/opt/mine/run, Pad = /mnt/c/x/Pad.EXE,broken,=x,y=");
        assert_eq!(apps.len(), 2);
        assert_eq!((apps[0].name.as_str(), apps[0].program.as_str(), apps[0].how), ("Mine", "/opt/mine/run", How::Linux));
        assert_eq!((apps[1].name.as_str(), apps[1].how), ("Pad", How::Windows));
        assert!(parse_custom("").is_empty());
    }

    #[test]
    fn the_matching_windows_user_comes_first() {
        let drive = std::env::temp_dir().join(format!("fsh-openwith-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&drive);
        for user in ["Public", "aaa", std::env::var("USER").unwrap_or_else(|_| "zz".to_string()).as_str()] {
            std::fs::create_dir_all(drive.join("Users").join(user)).unwrap();
        }
        let users = windows_users(&drive);
        assert_eq!(users.len(), 3);
        if let Ok(me) = std::env::var("USER") {
            assert_eq!(users[0], drive.join("Users").join(me));
        }
        let _ = std::fs::remove_dir_all(&drive);
    }
}
