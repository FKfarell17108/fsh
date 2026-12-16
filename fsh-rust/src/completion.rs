//! Tab-completion candidates (port of the non-TUI half of completion.ts).

use crate::exec_cache;
use crate::shell::{home_dir, Shell};
use std::cmp::Ordering;
use std::path::PathBuf;

const BUILTINS: &[&str] = &[
    "exit", "echo", "type", "pwd", "cd", "ls", "dir", "alias", "unalias", "clear", "history",
    "trash", "fsh", "fshrc", "neofetch", "bookmarks", "search", "helps", "source",
    "export", "unset", "jobs", "fg", "bg", "exec", "command", "umask", "wait", "open", "copy",
    "clipboard", "z", "extract", "archive",
];

/// What Tab completion needs to know about the end of the line.
struct Context {
    /// The complete words of the command the last word belongs to, its name
    /// first.
    words: Vec<String>,
    /// True when the last word is where a command name goes.
    is_command: bool,
    /// The last word as typed, quotes and backslashes included.
    raw: String,
    /// The last word with quotes and backslashes removed.
    partial: String,
}

/// Walks the line the way the parser does, far enough to find the word being
/// completed and the command it belongs to.
fn context(line: &str) -> Context {
    // Words of the current command that are complete.
    let mut words = 0;
    let mut done: Vec<String> = Vec::new();
    let mut in_word = false;
    let mut raw_start = line.len();
    let mut text = String::new();
    // True when the word in progress is the target of a redirect.
    let mut is_target = false;
    let mut after_redirect = false;
    let mut prev = ' ';

    let mut chars = line.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let ends_word = matches!(c, ' ' | '\t' | '|' | ';' | '&' | '<' | '>');
        if ends_word && in_word {
            in_word = false;
            if !is_target {
                words += 1;
                done.push(text.clone());
            }
        }
        match c {
            ' ' | '\t' => {}
            '|' | ';' => {
                words = 0;
                done.clear();
                after_redirect = false;
            }
            '&' => {
                // `>&2` and `&>file` are redirects, not the end of a command.
                let redirect = prev == '>' || chars.peek().map(|&(_, next)| next) == Some('>');
                if !redirect {
                    words = 0;
                    done.clear();
                    after_redirect = false;
                }
            }
            '<' | '>' => after_redirect = true,
            _ => {
                if !in_word {
                    in_word = true;
                    raw_start = index;
                    text.clear();
                    is_target = after_redirect;
                    after_redirect = false;
                }
                match c {
                    '\\' => {
                        if let Some((_, next)) = chars.next() {
                            text.push(next);
                        }
                    }
                    '\'' => {
                        for (_, next) in chars.by_ref() {
                            if next == '\'' {
                                break;
                            }
                            text.push(next);
                        }
                    }
                    '"' => {
                        while let Some((_, next)) = chars.next() {
                            if next == '"' {
                                break;
                            }
                            let escaped = chars.peek().map(|&(_, e)| e);
                            if next == '\\' && matches!(escaped, Some('$' | '`' | '"' | '\\')) {
                                text.push(escaped.unwrap_or('\\'));
                                chars.next();
                            } else {
                                text.push(next);
                            }
                        }
                    }
                    _ => text.push(c),
                }
            }
        }
        prev = c;
    }

    if in_word {
        Context {
            words: done,
            is_command: words == 0 && !is_target,
            raw: line[raw_start..].to_string(),
            partial: text,
        }
    } else {
        Context {
            words: done,
            is_command: words == 0 && !after_redirect,
            raw: String::new(),
            partial: String::new(),
        }
    }
}

/// Writes a file name the way it has to be typed: with a backslash before
/// every character the shell would otherwise act on. A leading `~/` stays.
fn escape(path: &str) -> String {
    let (head, rest) = match path.strip_prefix("~/") {
        Some(rest) => ("~/", rest),
        None => ("", path),
    };
    let mut out = String::from(head);
    for c in rest.chars() {
        let special = matches!(
            c,
            ' ' | '\t' | '\'' | '"' | '\\' | '$' | '`' | '|' | '&' | ';' | '<' | '>' | '(' | ')'
                | '*' | '?' | '[' | '#'
        );
        if special {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// What Tab found for the word being completed.
pub struct Completion {
    /// Each candidate replaces the whole word.
    pub candidates: Vec<String>,
    /// The word as it was typed.
    pub partial: String,
    /// False when the candidates were looked up from the word instead of
    /// spelled out from it (`z sh` finds `~/projects/shell`). What they have
    /// in common is then not something to type further.
    pub extends: bool,
}

/// Words that run the command that follows them.
const WRAPPERS: &[&str] = &["sudo", "command", "exec", "nohup", "time"];

/// The words of the command as the shell will run them: a word like `sudo`
/// in front is dropped with its options, and an alias is replaced by what it
/// stands for when that is plain words.
fn real_words(words: &[String], sh: &Shell) -> Vec<String> {
    let mut words = words.to_vec();
    while words.first().is_some_and(|w| WRAPPERS.contains(&w.as_str())) {
        words.remove(0);
        while words.first().is_some_and(|w| w.starts_with('-')) {
            words.remove(0);
        }
    }
    let alias = words.first().and_then(|name| sh.aliases.iter().find(|(n, _)| n == name));
    if let Some((_, value)) = alias {
        let plain = !value.chars().any(|c| matches!(c, '|' | ';' | '&' | '<' | '>' | '$' | '`' | '\'' | '"' | '\\'));
        if plain && !value.trim().is_empty() {
            let mut expanded: Vec<String> = value.split_whitespace().map(str::to_string).collect();
            expanded.extend(words.drain(1..));
            words = expanded;
        }
    }
    words
}

/// Returns the candidates for the word being completed.
///
/// Differences from the TypeScript version, all deliberate:
/// - The first word after `|`, `&&`, `||`, `;` and `&` completes as a command.
///   TS only treats the first word of the line that way.
/// - File names are completed with spaces and other special characters
///   escaped, and a word typed with quotes or backslashes is understood.
/// - A first word with a `/` in it (`./scr`) completes as a path.
/// - The words after a command are completed with what that command takes:
///   git subcommands and branches, folders for `cd`, known folders for `z`,
///   jobs for `fg` and `kill`, variable names after `$`.
pub fn complete(line: &str, sh: &Shell) -> Completion {
    let ctx = context(line);
    let partial = ctx.partial.as_str();
    let spelled = |candidates: Vec<String>| Completion { candidates, partial: ctx.raw.clone(), extends: true };
    let starting = |options: Vec<String>| -> Vec<String> {
        options.into_iter().filter(|o| o.starts_with(partial)).collect()
    };
    let files = || -> Vec<String> { file_candidates(partial).iter().map(|c| escape(c)).collect() };
    let folders = || -> Vec<String> {
        file_candidates(partial).iter().filter(|c| c.ends_with('/')).map(|c| escape(c)).collect()
    };

    // `$HO` is a variable name wherever it stands. A quoted word is left
    // alone: the candidate would replace the quote too.
    if ctx.raw == ctx.partial && partial.starts_with('$') && !partial.contains('/') {
        let names = variable_names().into_iter().map(|n| format!("${}", n)).collect();
        return spelled(starting(names));
    }

    if ctx.is_command && !partial.contains('/') {
        // Nothing typed yet would list every program on PATH.
        let candidates = if partial.is_empty() && !line.trim().is_empty() {
            Vec::new()
        } else {
            command_candidates(partial, sh)
        };
        return spelled(candidates);
    }

    let words = real_words(&ctx.words, sh);
    let Some(command) = words.first().map(|w| w.as_str()) else {
        // Only `sudo` and the like so far: a command name goes here.
        let wanted = !ctx.is_command && !partial.is_empty() && !partial.contains('/');
        return spelled(if wanted { command_candidates(partial, sh) } else { files() });
    };

    let fixed = |options: &[&str]| starting(options.iter().map(|s| s.to_string()).collect());
    let candidates = match command {
        "fshrc" => fixed(&["init", "reload", "path", "version"]),
        "neofetch" => fixed(&["on", "off", "preview"]),
        "fsh" => Vec::new(),
        "source" => fixed(&["~/.fshrc"]),
        "cd" | "rmdir" => folders(),
        "z" => {
            // A word that is spelled like a path is completed as one.
            if !partial.starts_with(['/', '~', '.']) {
                let mut wanted: Vec<String> = words[1..].to_vec();
                if !partial.is_empty() {
                    wanted.push(partial.to_string());
                }
                let mut known = crate::dirs::find(&wanted);
                known.truncate(60);
                if !known.is_empty() {
                    let candidates = known.iter().map(|p| escape(&crate::util::homify(p))).collect();
                    return Completion { candidates, partial: ctx.raw.clone(), extends: false };
                }
            }
            folders()
        }
        "which" | "type" if !partial.contains('/') => command_candidates(partial, sh),
        "unalias" => starting(sh.aliases.iter().map(|(name, _)| name.clone()).collect()),
        "export" | "unset" if !partial.contains('=') => starting(variable_names()),
        "fg" | "bg" | "wait" => starting(job_names(sh)),
        "kill" if partial.starts_with('%') || (partial.is_empty() && !sh.jobs.is_empty()) => starting(job_names(sh)),
        "extract" => file_candidates(partial)
            .iter()
            .filter(|c| c.ends_with('/') || crate::archive::is_archive(c))
            .map(|c| escape(c))
            .collect(),
        "git" => match git::candidates(&words, partial) {
            Some(found) => found,
            None => files(),
        },
        _ => files(),
    };
    spelled(candidates)
}

/// The jobs of the shell, written the way `fg` and `kill` take them.
fn job_names(sh: &Shell) -> Vec<String> {
    sh.jobs.iter().map(|job| format!("%{}", job.id)).collect()
}

/// Names of the variables in the environment, sorted.
fn variable_names() -> Vec<String> {
    let mut names: Vec<String> = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()).collect();
    names.sort();
    names
}

/// What the words after `git` can be.
mod git {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    /// How long git may take to answer before Tab gives up on it.
    const LIMIT: Duration = Duration::from_millis(1500);

    const SUBCOMMANDS: &[&str] = &[
        "add", "bisect", "blame", "branch", "checkout", "cherry-pick", "clean", "clone", "commit", "config",
        "diff", "fetch", "grep", "init", "log", "merge", "mv", "pull", "push", "rebase", "reflog", "remote",
        "reset", "restore", "revert", "rm", "show", "stash", "status", "switch", "tag", "worktree",
    ];

    /// Runs git and returns the lines it printed; nothing when it fails or
    /// takes too long. `dir` is the folder given with `-C`.
    fn lines(dir: Option<&str>, args: &[&str]) -> Vec<String> {
        let mut cmd = Command::new("git");
        if let Some(dir) = dir {
            cmd.args(["-C", dir]);
        }
        cmd.args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else {
            return Vec::new();
        };
        let Some(mut stdout) = child.stdout.take() else {
            return Vec::new();
        };
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        let started = Instant::now();
        let ok = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if started.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(4)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let text = reader.join().unwrap_or_default();
        if !ok {
            return Vec::new();
        }
        text.lines().map(str::to_string).collect()
    }

    /// Names in the repository: its own branches first, then those of its
    /// remotes, then tags, each kind only when asked for.
    fn refs(dir: Option<&str>, branches: bool, remote: bool, tags: bool) -> Vec<String> {
        let mut args = vec!["for-each-ref", "--format=%(refname)"];
        if branches {
            args.push("refs/heads");
        }
        if remote {
            args.push("refs/remotes");
        }
        if tags {
            args.push("refs/tags");
        }
        let mut found: Vec<String> = Vec::new();
        for line in lines(dir, &args) {
            let name = ["refs/heads/", "refs/remotes/", "refs/tags/"].iter().find_map(|p| line.strip_prefix(p));
            match name {
                Some(name) if !name.ends_with("/HEAD") && !found.iter().any(|f| f == name) => {
                    found.push(name.to_string())
                }
                _ => {}
            }
        }
        found
    }

    fn starting(options: Vec<String>, partial: &str) -> Vec<String> {
        options.into_iter().filter(|o| o.starts_with(partial)).collect()
    }

    fn fixed(options: &[&str], partial: &str) -> Vec<String> {
        starting(options.iter().map(|s| s.to_string()).collect(), partial)
    }

    /// Candidates for the word after `words` (`git` and what follows it), or
    /// None when the word is a file name.
    pub fn candidates(words: &[String], partial: &str) -> Option<Vec<String>> {
        let mut rest = words[1..].iter();
        let mut dir: Option<&str> = None;
        let mut sub: Option<String> = None;
        while let Some(word) = rest.next() {
            match word.as_str() {
                // The folder after `-C` is being typed: a file name.
                "-C" => dir = Some(rest.next()?.as_str()),
                "-c" => {
                    rest.next()?;
                }
                w if w.starts_with('-') => {}
                w => {
                    sub = Some(w.to_string());
                    break;
                }
            }
        }
        let args: Vec<&str> = rest.map(|s| s.as_str()).collect();

        let Some(mut sub) = sub else {
            if partial.starts_with('-') {
                return Some(Vec::new());
            }
            let mut names: Vec<String> = SUBCOMMANDS.iter().map(|s| s.to_string()).collect();
            for line in lines(dir, &["config", "--get-regexp", r"^alias\."]) {
                let name = line.strip_prefix("alias.").and_then(|l| l.split_whitespace().next());
                if let Some(name) = name {
                    names.push(name.to_string());
                }
            }
            names.sort();
            names.dedup();
            return Some(starting(names, partial));
        };

        // A name the user gave to a git command (`co` for `checkout`).
        if !SUBCOMMANDS.contains(&sub.as_str()) {
            let key = format!("alias.{}", sub);
            let meaning = lines(dir, &["config", "--get", &key]);
            let first = meaning.first().and_then(|l| l.split_whitespace().next());
            match first {
                Some(real) if SUBCOMMANDS.contains(&real) => sub = real.to_string(),
                _ => return None,
            }
        }

        if args.contains(&"--") || partial.starts_with('-') {
            return None;
        }
        // Words before this one that are not options.
        let given: Vec<&str> = args.iter().copied().filter(|a| !a.starts_with('-')).collect();

        match sub.as_str() {
            "checkout" | "diff" | "log" | "show" | "reset" | "switch" | "merge" | "rebase" | "branch"
            | "cherry-pick" | "tag" => {
                let tags = !matches!(sub.as_str(), "switch" | "branch");
                // `main..fea` completes the name after the dots.
                let cut = partial.rfind("..").map_or(0, |i| i + 2);
                let cut = if partial[cut..].starts_with('.') { cut + 1 } else { cut };
                let (head, name) = partial.split_at(cut);
                let found: Vec<String> = starting(refs(dir, sub != "tag", sub != "tag", tags), name)
                    .into_iter()
                    .map(|r| format!("{}{}", head, r))
                    .collect();
                // No branch is called that: it is a file name.
                if found.is_empty() { None } else { Some(found) }
            }
            "push" | "pull" | "fetch" => Some(if given.is_empty() {
                starting(lines(dir, &["remote"]), partial)
            } else {
                starting(refs(dir, true, false, false), partial)
            }),
            "stash" if given.is_empty() => Some(fixed(&["apply", "clear", "drop", "list", "pop", "push", "show"], partial)),
            "stash" => Some(Vec::new()),
            "remote" => Some(match given.first() {
                None => fixed(&["add", "get-url", "prune", "remove", "rename", "set-url", "show"], partial),
                Some(&"add") => Vec::new(),
                Some(_) if given.len() == 1 => starting(lines(dir, &["remote"]), partial),
                Some(_) => Vec::new(),
            }),
            _ => None,
        }
    }
}

/// The candidates and the word as typed, the way the tests read them.
#[cfg(test)]
fn get_candidates(line: &str, sh: &Shell) -> (Vec<String>, String) {
    let found = complete(line, sh);
    (found.candidates, found.partial)
}

fn command_candidates(partial: &str, sh: &Shell) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    for b in BUILTINS {
        if b.starts_with(partial) && seen.insert(b.to_string()) {
            candidates.push(b.to_string());
        }
    }
    for (name, _) in &sh.aliases {
        if name.starts_with(partial) && seen.insert(name.clone()) {
            candidates.push(name.clone());
        }
    }
    if let Some(names) = exec_cache::names_with_prefix(partial) {
        for name in names {
            if seen.insert(name.clone()) {
                candidates.push(name);
            }
        }
    } else {
        // The background scan has not finished yet: look on PATH directly.
        let path = std::env::var("PATH").unwrap_or_default();
        for dir in path.split(':') {
            let entries = match std::fs::read_dir(dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with(partial) || seen.contains(&name) {
                    continue;
                }
                if exec_cache::is_executable(&entry.path()) {
                    seen.insert(name.clone());
                    candidates.push(name);
                }
            }
        }
    }

    candidates.sort();
    candidates
}

fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn file_candidates(partial: &str) -> Vec<String> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let dir: PathBuf;
    let prefix: String;
    // Text to put back in front of each matched name.
    let head: String;

    if partial.is_empty() || partial == "." {
        dir = cwd;
        prefix = String::new();
        head = String::new();
    } else if let Some(rest) = partial.strip_prefix("~/") {
        let home = PathBuf::from(home_dir());
        match rest.rfind('/') {
            Some(ls) => {
                dir = home.join(&rest[..ls]);
                prefix = rest[ls + 1..].to_string();
                head = format!("~/{}", &rest[..ls + 1]);
            }
            None => {
                dir = home;
                prefix = rest.to_string();
                head = "~/".to_string();
            }
        }
    } else if let Some(ls) = partial.rfind('/') {
        let base = &partial[..ls];
        dir = if base.is_empty() {
            PathBuf::from("/")
        } else {
            cwd.join(base)
        };
        prefix = partial[ls + 1..].to_string();
        head = partial[..ls + 1].to_string();
    } else {
        dir = cwd;
        prefix = partial.to_string();
        head = String::new();
    }

    let mut found: Vec<(String, bool)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) {
                continue;
            }
            // Follows symlinks, so a link to a directory completes with "/".
            let is_dir = crate::preview::entry_is_dir(&entry);
            found.push((name, is_dir));
        }
    }

    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| compare_names(&a.0, &b.0)));

    found
        .into_iter()
        .map(|(name, is_dir)| format!("{}{}{}", head, name, if is_dir { "/" } else { "" }))
        .collect()
}

pub fn common_prefix(strs: &[String]) -> String {
    let mut prefix: Vec<char> = match strs.first() {
        Some(s) => s.chars().collect(),
        None => return String::new(),
    };
    for s in &strs[1..] {
        let chars: Vec<char> = s.chars().collect();
        let shared = prefix
            .iter()
            .zip(chars.iter())
            .take_while(|(a, b)| a == b)
            .count();
        prefix.truncate(shared);
        if prefix.is_empty() {
            break;
        }
    }
    // Never stop between a backslash and the character it escapes.
    let backslashes = prefix.iter().rev().take_while(|&&c| c == '\\').count();
    if backslashes % 2 == 1 {
        prefix.pop();
    }
    prefix.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_prefix_of_candidates() {
        let v = vec!["foobar".to_string(), "foobaz".to_string(), "foo".to_string()];
        assert_eq!(common_prefix(&v), "foo");
        assert_eq!(common_prefix(&[]), "");
    }

    #[test]
    fn subcommand_candidates() {
        let sh = Shell::new();
        let (c, p) = get_candidates("fshrc re", &sh);
        assert_eq!(c, vec!["reload".to_string()]);
        assert_eq!(p, "re");
        let (c, _) = get_candidates("source ", &sh);
        assert_eq!(c, vec!["~/.fshrc".to_string()]);
    }

    #[test]
    fn keeps_the_words_of_the_command() {
        assert_eq!(context("git checkout -b fe").words, vec!["git", "checkout", "-b"]);
        assert_eq!(context("ls | git ch").words, vec!["git"]);
        assert_eq!(context("echo x > out git ").words, vec!["echo", "x", "git"]);
        assert!(context("a; ").words.is_empty());
    }

    #[test]
    fn sees_through_wrappers_and_aliases() {
        let mut sh = Shell::new();
        sh.aliases.push(("gco".to_string(), "git checkout".to_string()));
        sh.aliases.push(("odd".to_string(), "a | b".to_string()));
        let words = |list: &[&str]| -> Vec<String> { list.iter().map(|s| s.to_string()).collect() };
        assert_eq!(real_words(&words(&["sudo", "-E", "git", "push"]), &sh), words(&["git", "push"]));
        assert_eq!(real_words(&words(&["gco", "-b"]), &sh), words(&["git", "checkout", "-b"]));
        assert_eq!(real_words(&words(&["odd", "x"]), &sh), words(&["odd", "x"]));
        assert!(real_words(&words(&["sudo"]), &sh).is_empty());
    }

    #[test]
    fn completes_by_command() {
        let mut sh = Shell::new();
        sh.aliases.push(("zzalias".to_string(), "echo hi".to_string()));
        assert_eq!(get_candidates("unalias zza", &sh).0, vec!["zzalias".to_string()]);
        assert_eq!(get_candidates("sudo unal", &sh).0, vec!["unalias".to_string()]);
        assert_eq!(get_candidates("type unal", &sh).0, vec!["unalias".to_string()]);
        assert!(get_candidates("fg ", &sh).0.is_empty());
        std::env::set_var("FSH_TEST_COMPLETE_NAME", "1");
        assert_eq!(get_candidates("echo $FSH_TEST_COMPLETE_N", &sh).0, vec!["$FSH_TEST_COMPLETE_NAME".to_string()]);
        assert_eq!(get_candidates("unset FSH_TEST_COMPLETE_N", &sh).0, vec!["FSH_TEST_COMPLETE_NAME".to_string()]);
        // Inside quotes the word is left alone.
        assert!(get_candidates("echo \"$FSH_TEST_COMPLETE_N", &sh).0.is_empty());
    }

    #[test]
    fn completes_git_words() {
        let dir = std::env::temp_dir().join(format!("fsh-git-complete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .args(["-C", &d, "-c", "user.name=t", "-c", "user.email=t@t.t", "-c", "init.defaultBranch=trunk"])
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&done.stderr));
        };
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&["branch", "feature-one"]);
        git(&["branch", "feature-two"]);
        git(&["tag", "v1"]);
        git(&["remote", "add", "upstream", "https://example.invalid/x.git"]);
        git(&["config", "alias.co", "checkout"]);

        let sh = Shell::new();
        let at = |rest: &str| get_candidates(&format!("git -C {} {}", d, rest), &sh).0;
        assert_eq!(at("che"), vec!["checkout", "cherry-pick"]);
        assert_eq!(at("c").first().map(String::as_str), Some("checkout"));
        assert!(at("c").contains(&"co".to_string()));
        assert_eq!(at("checkout fea"), vec!["feature-one", "feature-two"]);
        assert_eq!(at("co feature-t"), vec!["feature-two"]);
        assert_eq!(at("checkout "), vec!["feature-one", "feature-two", "trunk", "v1"]);
        assert_eq!(at("switch "), vec!["feature-one", "feature-two", "trunk"]);
        assert_eq!(at("diff trunk..fea"), vec!["trunk..feature-one", "trunk..feature-two"]);
        assert_eq!(at("log trunk...v"), vec!["trunk...v1"]);
        assert_eq!(at("push "), vec!["upstream"]);
        assert_eq!(at("push upstream tr"), vec!["trunk"]);
        assert_eq!(at("stash p"), vec!["pop", "push"]);
        assert_eq!(at("remote re"), vec!["remove", "rename"]);
        assert_eq!(at("remote remove "), vec!["upstream"]);
        assert_eq!(at("tag -d "), vec!["v1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_word_and_its_command() {
        let c = context("git sta");
        assert_eq!((c.words.first().map(String::as_str), c.is_command, c.raw.as_str()), (Some("git"), false, "sta"));
        let c = context("ls | gr");
        assert_eq!((c.words.first().map(String::as_str), c.is_command, c.partial.as_str()), (None, true, "gr"));
        assert!(context("cd x && ").is_command);
        assert!(context("a; b & ").is_command);
        assert!(!context("echo x > ").is_command);
        assert!(!context("echo x 2>&1 ").is_command);
        assert!(!context("make &> lo").is_command);
        assert!(!context("echo 'a; b' ").is_command);
        assert_eq!(context("fshrc ").words.first().map(String::as_str), Some("fshrc"));
    }

    #[test]
    fn reads_quoted_and_escaped_words() {
        let c = context(r"cat My\ Fi");
        assert_eq!((c.raw.as_str(), c.partial.as_str()), (r"My\ Fi", "My Fi"));
        let c = context("cat \"My Fi");
        assert_eq!((c.raw.as_str(), c.partial.as_str()), ("\"My Fi", "My Fi"));
        let c = context("cat 'a b'/c");
        assert_eq!((c.raw.as_str(), c.partial.as_str()), ("'a b'/c", "a b/c"));
    }

    #[test]
    fn escapes_special_characters() {
        assert_eq!(escape("My File (1).txt"), r"My\ File\ \(1\).txt");
        assert_eq!(escape("~/a b/"), r"~/a\ b/");
        assert_eq!(escape("plain-name_1.rs"), "plain-name_1.rs");
    }

    #[test]
    fn prefix_does_not_end_inside_an_escape() {
        let v = vec![r"a\ b".to_string(), r"a\$c".to_string()];
        assert_eq!(common_prefix(&v), "a");
    }
}
