//! The `helps` reference screen (port of helps.ts). The entries are the
//! TypeScript ones, reworded where this version behaves differently.

use crate::keys::{read_key, Key};
use crate::tui::{self, at, dim, hex, nav, sty, Screen, ACTIVE};

enum Help {
    Section(&'static str),
    Item(&'static str, &'static str),
}

use Help::{Item as I, Section as S};

#[rustfmt::skip]
const HELP_DATA: &[Help] = &[
    S("Shell Core"),
    I("cmd1 | cmd2", "pipe — stdout of cmd1 goes to stdin of cmd2"),
    I("cmd > file", "redirect stdout to file (overwrite)"),
    I("cmd >> file", "redirect stdout to file (append)"),
    I("cmd < file", "redirect stdin from file"),
    I("cmd 2> file", "redirect error messages (stderr) to file; 2>> appends"),
    I("cmd 2>&1  /  cmd &> file", "send stderr where stdout goes; &> sends both to a file"),
    I("cmd >&2", "send stdout where stderr goes"),
    I("cmd1 && cmd2", "run cmd2 only if cmd1 succeeds (exit 0)"),
    I("cmd1 || cmd2", "run cmd2 only if cmd1 fails (non-zero exit)"),
    I("cmd1 ; cmd2", "run both commands sequentially regardless of exit code"),
    I("cmd &", "run command in background (non-blocking)"),
    I("Ctrl+Z", "stop the running command and return to the prompt"),
    I("jobs", "list background and stopped jobs"),
    I("fg [%N]  /  bg [%N]", "continue a job in the foreground / in the background"),
    I("kill %N", "end a job by its number (kill -9 %N to force)"),
    I("$HOME  $USER  $PATH", "environment variable expansion in any argument"),
    I("${NAME}  ${NAME:-text}", "variable with braces; with a default when unset or empty"),
    I("$?  $$  $!", "last exit status, shell pid, pid of the last background job"),
    I("NAME=value  /  export NAME=value", "set an environment variable; unset NAME removes it"),
    I("NAME=value cmd", "set a variable for that one command only"),
    I("$(cmd)  /  `cmd`", "command substitution — replaced by what cmd prints"),
    I("*.txt  file?.md  [abc]*", "wildcards — expand to the matching file names"),
    I("cmd # note", "everything after # is a comment"),
    I("vim / htop / ssh", "interactive TUI apps get the terminal directly"),
    I("\\$var  'no expand'", "escape or single-quote to suppress variable expansion"),
    S("Built-in Commands"),
    I("ls", "interactive file browser — grid layout, preview, git status"),
    I("dir", "interactive directory-only browser — same features as ls"),
    I("ls -la / ls | cmd", "with arguments, a pipe or a redirect, ls and dir are the system programs"),
    I("cd [path]", "change directory — supports ~, ~/path, and relative paths"),
    I("cd -", "go back to the previous directory"),
    I("clear / cls", "clear screen and scrollback buffer"),
    I("alias [name=value]", "create, list, or show aliases; no args = list all"),
    I("unalias <name>", "remove a defined alias by name"),
    I("history", "open general activity log (commands + file ops + trash)"),
    I("trash", "open trash manager — browse, preview, restore, delete"),
    I("search", "open fuzzy search (same as Ctrl+R from the prompt)"),
    I("bookmarks", "open bookmark picker to jump to a saved directory"),
    I("fshrc init", "generate a default ~/.fshrc configuration file"),
    I("fshrc reload", "hot-reload ~/.fshrc without restarting the shell"),
    I("fshrc path", "print the full path to the active config file"),
    I("fshrc version", "show the current fsh version"),
    I("neofetch preview", "display system info with the FSH ASCII logo"),
    I("neofetch on / off", "enable or disable neofetch display on every startup"),
    I("fsh", "show FSH shell info: developer, version, and tips"),
    I("source ~/.fshrc", "re-source the fshrc file to apply config changes"),
    I("echo / pwd / type", "standard shell utilities built into fsh"),
    I("history | grep x", "print the command history as text when piped or redirected"),
    I("command <name>", "run the program itself, past an alias or the file browser"),
    I("exec <program>", "replace the shell with another program"),
    I("wait", "wait for background jobs to finish (Ctrl+C stops waiting)"),
    I("umask [mode]", "show or set the permission mask for new files"),
    I("open [target]", "open a folder, file or web address with its desktop application"),
    I("command | copy", "put the output of a command, or a file, on the clipboard"),
    I("clipboard", "print the text that is on the clipboard"),
    I("extract <archive>", "unpack .zip, .tar.gz, .tar.xz, .7z … into a new folder"),
    I("archive <name.zip> <files>", "pack files and folders; the ending of the name decides the format"),
    I("z <words>", "jump to a folder visited before, by a few letters of its name"),
    I("z", "pick from the folders visited most and most lately"),
    I("Alt+Left / Alt+Right", "on an empty line: back and forward through the folders"),
    I("helps", "open this keyboard shortcut reference screen"),
    I("exit", "exit fsh and return to the parent shell or session"),
    S("Prompt Shortcuts"),
    I("Tab  (empty line)", "open the visual command history picker"),
    I("Tab  (with text)", "auto-complete command, path, or alias inline"),
    I("Tab  (multi-match)", "show interactive completion picker when many candidates match"),
    I("Ctrl+R", "fuzzy search across history, visited folders, files, dirs, builtins, executables"),
    I("Ctrl+H", "open general activity log (commands + file ops + trash)"),
    I("Ctrl+B", "open bookmark picker and cd to selected folder"),
    I("Ctrl+C", "cancel current input line and return a fresh prompt"),
    I("↑ ↓  (at prompt)", "navigate through command history inline"),
    S("ls / dir — File & Directory Browser"),
    I("↑ ↓ ← →", "navigate the file grid"),
    I("Home / End", "jump to first or last item in the grid"),
    I("Enter  (file)", "open with editor picker (choose from installed editors)"),
    I("Enter  (dir)", "enter directory — stays in browser, no alt-screen exit"),
    I("Enter  (image)", "open image in feh window (auto-sized and centered)"),
    I("Tab", "go to parent directory"),
    I("Space", "toggle selection on item at cursor"),
    I("A", "select all items / deselect all if all already selected"),
    I("C", "copy selected item(s) to clipboard"),
    I("X", "cut selected item(s) to clipboard"),
    I("V", "paste clipboard contents into the current directory"),
    I("R", "rename item at cursor with an inline text input"),
    I("M", "move mode — navigate to destination, press Y to confirm"),
    I("Z", "zip — pack the selection (or the item at the cursor) into an archive; the name decides the format"),
    I("W", "open with: terminal editors and desktop apps (VS Code, Zed, Notepad, default app); works on folders too"),
    I("E  (on archive)", "extract the archive at the cursor into a new folder next to it"),
    I("D", "move selected item(s) to trash (asks before trashing)"),
    I("N", "create new folder with inline text input"),
    I("T", "create new file with inline text input (ls only)"),
    I("S", "open sort picker overlay"),
    I("B", "toggle bookmark on directory at cursor (gold = bookmarked)"),
    I("Ctrl+B", "open bookmark picker and cd to selected folder"),
    I("/", "open quick search — recursive fuzzy search through subdirectories"),
    I("O  (on dir/preview)", "enter browse mode — navigate inside the preview panel"),
    I("O  (on image)", "open image in feh window"),
    I("O  (on text)", "enter preview mode — full cursor navigation inside the file"),
    I("P", "toggle between split preview and overlay preview mode"),
    I(".", "toggle hidden files (dotfiles) on or off"),
    I("PgUp / PgDn", "scroll preview panel content up or down (5 lines)"),
    I("H", "open file operations log (copy / move / rename history)"),
    I("Esc  (clipboard)", "cancel active clipboard without leaving the browser"),
    I("Esc  (search)", "clear search query and return to normal view"),
    I("Esc  (selection)", "deselect all selected items"),
    I("Esc  (base)", "quit the browser and return to the shell prompt"),
    S("Preview Panel  (ls and dir)"),
    I("split mode", "terminal ≥ 110 cols — preview occupies right 40% of screen"),
    I("overlay mode", "terminal < 110 cols — preview in the bottom rows of the screen"),
    I("P", "manually toggle between split and overlay mode"),
    I("PgUp / PgDn", "scroll the preview panel body without leaving the grid"),
    I("file preview", "shows syntax-highlighted content with line numbers"),
    I("file metadata", "size, modified date, path, file type — sticky header"),
    I("dir preview", "shows item count, dirs/files breakdown, size, and sorted listing"),
    I("image preview", "shows dimensions, size, modified date, and type in the panel"),
    I("video selection", "shows a 'Video Not Supported' overlay popup instead of crashing"),
    I("sticky headers", "file and directory metadata headers remain visible when scrolling"),
    S("Browse Mode  (O inside ls or dir)"),
    I("O", "enter browse mode — navigate preview panel with keyboard"),
    I("↑ ↓", "move cursor through directory listing in the preview panel"),
    I("PgUp / PgDn", "fast scroll 5 lines up or down in browse mode"),
    I("Enter  (on dir)", "drill into subdirectory without leaving the main browser"),
    I("Enter  (on file)", "open the file with the editor picker"),
    I("Enter  (on image)", "open image in feh window"),
    I("Space", "cd into the directory currently shown in the preview panel"),
    I("Tab", "go up one level in the preview panel directory"),
    I("Esc", "exit browse mode and return to normal grid navigation"),
    S("Preview Mode  (O on a text file)"),
    I("O  (on text file)", "enter full preview mode with editor-like cursor navigation"),
    I("↑ ↓", "move cursor row by row through file content"),
    I("← →", "move cursor column by column with horizontal scrolling"),
    I("wrap + edge scroll", "cursor wraps to next/prev line at line boundaries"),
    I("Esc", "exit preview mode and return to grid navigation"),
    S("Quick Search  (/ inside ls or dir)"),
    I("/", "open search — the list filters live while you type"),
    I("type to filter", "fuzzy match across all subdirectories in real time (depth 4)"),
    I("↑ ↓ ← →", "navigate filtered results while search mode is active"),
    I("Enter", "confirm — close search bar while keeping filter active"),
    I("Enter  (on dir)", "navigate into the matched directory and clear the search"),
    I("Enter  (on file)", "open the matched file with the editor picker"),
    I("Esc", "clear the search query and return to normal view"),
    I("result paths", "results show relative path from current dir (e.g. src/main.ts)"),
    I("max 200 results", "capped at 200 results to keep performance fast"),
    I("auto-skipped dirs", "node_modules · .git · dist · build · .next · __pycache__"),
    S("Clipboard & Multi-Select"),
    I("Space", "toggle selection on the item at cursor"),
    I("A", "select all / deselect all"),
    I("C  (multi-select)", "copy all selected items into a single clipboard operation"),
    I("X  (multi-select)", "cut all selected items into a single clipboard operation"),
    I("V", "paste all clipboard items into current directory sequentially"),
    I("clipboard indicator", "bottom bar shows item count when multiple items are selected"),
    I("error report", "after paste, error count is reported; successful items still land"),
    I("persistent clipboard", "clipboard stays active across folder navigation (copy → navigate → paste)"),
    I("Esc", "cancel clipboard without quitting; selection cleared separately"),
    S("Sort Options  (S)"),
    I("S  in ls / dir", "open sort picker overlay for the file grid"),
    I("Name A→Z / Z→A", "sort alphabetically ascending or descending"),
    I("Type", "dirs first then files, alphabetically within each group"),
    I("Size large / small", "sort by file or folder size descending or ascending"),
    I("Date newest / oldest", "sort by modification time newest-first or oldest-first"),
    I("Hidden last", "push dotfiles to the bottom, all others sorted alphabetically"),
    I("S  in trash", "sort trash entries by date, name, size, or type"),
    I("S  in file ops log", "sort log entries by date, kind, or status"),
    S("Inline File & Folder Creation"),
    I("N  in ls / dir", "create new folder — type name and press Enter to confirm"),
    I("T  in ls", "create new file — type name and press Enter to confirm"),
    I("Esc  (in input)", "cancel creation without creating anything"),
    I("auto-jump", "cursor automatically moves to the newly created item"),
    I("duplicate check", "creation is blocked if a file or folder with that name exists"),
    S("Git Status in Browser"),
    I("bottom bar indicator", "shows git repo name and branch for the folder under the cursor"),
    I("git: repo (branch)", "green — folder is inside a git repository"),
    I("no git", "red — folder has no git history"),
    I("main / master branch", "branch shown in gold color for main/master"),
    I("dev / develop branch", "branch shown in cyan color for dev/develop"),
    I("~  yellow", "modified file — has unstaged changes"),
    I("+  green", "staged or added — ready to commit"),
    I("?  orange", "untracked — not yet added to git"),
    I("-  red", "deleted — removed from working tree"),
    I("→  blue", "renamed — file was moved or renamed"),
    I("!  bright red", "merge conflict — requires manual resolution"),
    S("Bookmarks  (bookmarks / Ctrl+B)"),
    I("B  in ls / dir", "toggle bookmark on directory at cursor"),
    I("gold color", "bookmarked directory shown in gold in the grid"),
    I("Ctrl+B", "open bookmark picker from the prompt or inside ls/dir"),
    I("bookmarks command", "same as Ctrl+B — open picker from the shell prompt"),
    I("Enter  in picker", "cd to the bookmarked folder"),
    I("X  in picker", "remove bookmark from the list"),
    I("Esc", "cancel picker without navigating"),
    I("~/.fsh_bookmarks.json", "bookmarks persist here across sessions"),
    S("File Operations Log  (H inside ls/dir)"),
    I("H  in ls / dir", "open the file operations log panel"),
    I("Ctrl+H", "open general activity log from the shell prompt"),
    I("↑ ↓", "navigate log entries"),
    I("Space", "select / deselect entry"),
    I("A", "select all / deselect all entries"),
    I("Enter", "view full detail of the selected operation"),
    I("U", "undo — reverse the operation (move back / rename back / remove copy)"),
    I("X", "delete selected log entries (files are not affected)"),
    I("S", "change sort order of log entries"),
    I("undo indicator ↩", "shown next to entries that can still be undone"),
    I("Esc", "go back to the file browser"),
    S("Undo File Operations  (U in log)"),
    I("copy → undo", "permanently delete the copy at the destination path"),
    I("move → undo", "move the item back to its original location"),
    I("cut → undo", "move the item back to its original location"),
    I("rename → undo", "rename the item back to its original name"),
    I("↩ indicator", "visible only when undo is still possible"),
    I("undo not available", "shown if files were moved or deleted since the operation"),
    S("Trash Manager  (trash)"),
    I("↑ ↓", "navigate trash entries"),
    I("Space", "select / deselect item"),
    I("A", "select all / deselect all for bulk operations"),
    I("Enter", "preview file or directory contents"),
    I("O  (in preview)", "browse directory listing of a trashed folder"),
    I("R", "restore item to its original location"),
    I("X", "delete item forever with confirmation dialog"),
    I("D", "empty entire trash with confirmation dialog"),
    I("S", "change sort order (date / name / size / type)"),
    I("Esc", "deselect all / quit trash manager"),
    I("restore conflict", "if original path is taken, restores as filename(restored)"),
    S("Activity Log  (history / Ctrl+H)"),
    I("history command", "open the general activity log from the prompt"),
    I("Ctrl+H", "same as history command — open from the prompt"),
    I("↑ ↓", "navigate category headers and entries"),
    I("Enter  on category", "open category editor (Commands / File Mutations / Trash Ops)"),
    I("Enter  on entry", "view full detail of the selected event"),
    I("Enter  (show more)", "expand category to show all entries beyond preview"),
    I("Esc", "go back to the main shell prompt"),
    S("Activity Log — Category Editor"),
    I("Enter on category", "open the dedicated editor for that category"),
    I("↑ ↓", "navigate entries within the category"),
    I("Space", "select / deselect entry"),
    I("A", "select all / deselect all"),
    I("Enter  (Commands)", "put the command on the prompt, ready to run or edit"),
    I("Enter  (other)", "open detail view for the selected entry"),
    I("X", "delete selected entries (with confirmation)"),
    I("D", "delete all entries in the category at once"),
    I("Esc", "return to main activity log without losing scroll position"),
    S("Your Prompt"),
    I("FSH_PROMPT", "shape of the prompt: export FSH_PROMPT='{user}@{host} {path}{git}{arrow}'"),
    I("pieces", "{folder} {path} {user} {host} {clock} {git} {time} {status} {arrow}, \\n for a new line"),
    I("FSH_COLORS", "colours: export FSH_COLORS='folder=cyan branch=#FF8800'"),
    I("parts / colours", "text folder user host clock branch time arrow = a colour name or #RRGGBB"),
    I("where", "in ~/.fshrc to keep it, or typed at the prompt to try it; unset brings the usual one back"),
    S("Updates"),
    I("notice", "a new terminal says when a newer fsh is out, with what it changes"),
    I("fsh update", "show everything the new version changes, then install it after you say yes"),
    I("fsh update --check", "only show what changed; --yes installs without asking"),
    I("FSH_UPDATE=off", "in ~/.fshrc: no daily check and no notice (fsh update still works)"),
    S("Fuzzy Search  (search / Ctrl+R)"),
    I("Ctrl+R / search", "open full-screen fuzzy search from the prompt"),
    I("type to filter", "searches all sources simultaneously in real time"),
    I("↑ ↓", "navigate results (skips category headers automatically)"),
    I("Enter  (command)", "paste command / builtin / alias / executable to the prompt"),
    I("Enter  (directory)", "open directory action panel — cd into or delete"),
    I("Enter  (file)", "open file preview with scrollable content"),
    I("↑ ↓ / PgUp/PgDn", "scroll file content in the file preview panel"),
    I("Enter  (file preview)", "open editor picker to open the file in an editor"),
    I("← →  (editor)", "navigate editor choices in the picker row"),
    I("D  (in detail view)", "move file or directory to trash with confirmation"),
    I("Esc  (detail view)", "return to search results from detail or preview"),
    I("Esc  (search)", "cancel search and return to the shell prompt"),
    I("sources searched", "history · files · directories · builtins · aliases · executables"),
    S("Command History Picker  (Tab on empty line)"),
    I("Tab  (empty prompt)", "open visual history picker grouped by time"),
    I("Last hour / Today etc", "groups: Last hour, Today, Yesterday, This week, Older"),
    I("↑ ↓", "navigate entries and group headers"),
    I("Space", "select / deselect entry for bulk delete"),
    I("A", "select all / deselect all entries"),
    I("Enter", "use command — put it on the prompt, ready to run or edit"),
    I("X / Delete", "delete selected entries or entire group at cursor"),
    I("D", "delete all history with confirmation"),
    I("Esc", "deselect all / close history picker"),
    S("Tab Completion"),
    I("Tab  (single match)", "auto-complete inline — no picker shown"),
    I("Tab  (common prefix)", "extend input to the longest shared prefix"),
    I("Tab  (multi-match)", "open interactive picker with all candidates"),
    I("completion sources", "commands, file paths, aliases, fshrc subcommands"),
    I("git", "its commands, then branches, tags and remotes where they fit"),
    I("cd / z", "folders only; z offers the known folders the letters stand for"),
    I("fg / bg / wait / kill", "the jobs of the shell, as %1"),
    I("$NAME", "variable names after $, and for export and unset"),
    I("sudo / aliases", "the command behind sudo or an alias is completed the same way"),
    I("source ~/.fshrc", "Tab after 'source' suggests ~/.fshrc specifically"),
    I("fshrc / neofetch", "Tab after these shows their valid subcommands"),
    I("Tab  (in picker)", "switch from completion picker to history picker"),
    S("Git Prompt Indicators"),
    I("●  green", "staged changes — added with git add"),
    I("✚  yellow", "modified files — changes not yet staged"),
    I("…  red", "untracked files — not in the index"),
    I("↑N  cyan", "N commits ahead of the remote branch"),
    I("↓N  red", "N commits behind the remote branch"),
    I("prompt format", "fsh/foldername (branch ●↑2) >"),
    S("Syntax Highlight Colors"),
    I("bright green", "valid builtin command (ls, cd, clear, history…)"),
    I("light green", "defined alias"),
    I("red", "invalid or unknown command — not found in PATH"),
    I("purple", "editor commands (vim, nvim, nano, code, hx…)"),
    I("orange", "git tools (git, gh, hub)"),
    I("teal", "node/npm tools (node, npm, npx, yarn, bun…)"),
    I("gold", "python tools (python, pip, poetry…)"),
    I("red-pink", "system/sudo commands (sudo, kill, apt, systemctl…)"),
    I("light blue", "network tools (curl, wget, ssh, ping…)"),
    I("light green", "file ops (cp, mv, rm, grep, find, tar…)"),
    I("sky blue", "docker/k8s (docker, kubectl, helm…)"),
    I("yellow", "build tools (make, tsc, cargo, gcc…)"),
    I("blue-grey", "shell utils (bash, env, which, man…)"),
    I("semantic subcommands", "git add → green · git reset → red · npm run → green"),
    I("flags  (-v --help)", "yellow / light blue depending on flag name"),
    I("destructive flags", "--force --delete --purge → red"),
    I("cyan", "pipe and logical operators  (|  &&  ||)"),
    I("orange", "redirects  (>  >>  <)"),
    I("orange-gold", "double-quoted strings  (\"hello\")"),
    I("light green", "single-quoted strings  ('hello')"),
    I("amber", "incomplete / unterminated strings"),
    I("magenta", "environment variables  ($HOME  $USER  $PATH)"),
    I("orange", "numeric arguments  (5, 1234, 3.14)"),
    I("blue / white / dim-red", "path arguments — colored by whether path exists and type"),
    S("Image Preview  (feh)"),
    I("supported formats", "png · jpg · jpeg · gif · bmp · webp · ico · tiff · tif"),
    I("Enter  on image", "open image in auto-sized feh window"),
    I("O  on image", "same as Enter — open in feh"),
    I("auto-sizing", "fsh reads raw dimensions from binary headers to size the window"),
    I("auto-centering", "feh window is centered on screen automatically"),
    I("auto-close", "feh window closes when you navigate away or exit the browser"),
    I("Esc  with feh open", "close feh preview without leaving the browser"),
    I("shell exit cleanup", "feh is killed on shell exit or Ctrl+C to avoid orphan processes"),
    S("Startup Behavior"),
    I("fresh terminal", "fsh shows neofetch with custom ASCII logo (if enabled)"),
    I("launched from shell", "fsh shows a clean professional banner instead of neofetch"),
    I("neofetch on / off", "toggle neofetch at startup with: neofetch on / neofetch off"),
    I("neofetch preview", "preview without changing startup setting"),
    I("neofetch content", "user and host, OS, kernel, shell version"),
    S("Config File  (~/.fshrc)"),
    I("alias ll='ls -la'", "define a shell alias"),
    I("export EDITOR=nano", "set an environment variable for the session"),
    I("# comment", "lines starting with # are ignored"),
    I("fshrc reload", "hot-reload config without restarting — all modules refresh"),
    I("fshrc init", "generate a default config with common aliases and exports"),
    I("source ~/.fshrc", "alternative way to reload — Tab completion suggests it"),
    S("Data Files"),
    I("~/.fsh_history", "command history — max 500 unique commands"),
    I("~/.fsh_general_history.json", "all activity log — commands, file ops, trash — max 500 events"),
    I("~/.fsh_fileops.json", "file operations log — copy, move, rename — max 200 entries"),
    I("~/.fsh_trash/", "trashed files storage directory"),
    I("~/.fsh_trash/.meta.json", "trash metadata — original paths and timestamps"),
    I("~/.fsh_bookmarks.json", "saved bookmark directories"),
    I("~/.fshrc", "shell config — aliases and environment variables"),
    I("~/.fsh_neofetch", "neofetch on/off startup state"),
    S("TUI Layout"),
    I("navbar  (row 1-2)", "adaptive keyboard shortcut bar — collapses on narrow terminals"),
    I("separator", "dim horizontal line below the navbar"),
    I("content area", "main file grid or list — occupies all available rows"),
    I("minibar  (row R-1)", "quick-access hints: N New · T File · S Sort · B Bookmark · / Search"),
    I("bottom bar  (row R)", "path · counts · git status · clipboard state · scroll indicator"),
    I("1-row navbar", "used when 7 or fewer shortcuts fit on one line"),
    I("2-row navbar", "used when shortcuts overflow a single row"),
    I("responsive layout", "all screens recalculate on terminal resize — even while active"),
];

/// Rows taken by the key bar and its rule.
const NR: usize = 2;

fn vis() -> usize {
    tui::rows().saturating_sub(NR + 2).max(1)
}

fn draw(sel: usize, scroll: usize) {
    let cols = tui::cols();
    let key_w = (cols * 36 / 100).min(34).max(8);
    let v = vis();
    let mut out = String::new();

    for i in 0..v {
        out.push_str(&format!("{}\x1b[2K\x1b[0m", at(NR + 2 + i, 1)));
        let Some(entry) = HELP_DATA.get(scroll + i) else {
            continue;
        };
        let active = scroll + i == sel;
        match entry {
            Help::Section(title) => {
                let title = format!("  {}", title.to_uppercase());
                if active {
                    out.push_str(&sty(ACTIVE, &tui::pad_or_trim(&title, cols)));
                } else {
                    let rule = "─".repeat(cols.saturating_sub(tui::text_width(&title) + 2));
                    out.push_str(&format!("{} {}", sty("36;1", &title), dim(&rule)));
                }
            }
            Help::Item(key, desc) => {
                let key = tui::pad_end(&tui::truncate(key, key_w.saturating_sub(2)), key_w);
                let desc = tui::truncate(desc, cols.saturating_sub(key_w + 5));
                if active {
                    out.push_str(&sty(ACTIVE, &tui::pad_or_trim(&format!("  {}  {}", key, desc), cols)));
                } else {
                    out.push_str(&format!("  {}  {}", hex("#FFD580", &key), sty("37", &desc)));
                }
            }
        }
    }

    tui::draw_navbar(&[vec![
        nav("↑↓ / jk", "Scroll"),
        nav("PgUp/PgDn", "Fast scroll"),
        nav("g / G", "Top / Bottom"),
        nav("Esc", "Close"),
    ]]);
    tui::w(&out);
    let items = HELP_DATA.iter().filter(|e| matches!(e, Help::Item(..))).count();
    tui::draw_bottom_bar(
        &format!("FSH Help  {} shortcuts", items),
        &tui::scroll_hint(HELP_DATA.len(), scroll, v),
    );
}

/// Shows the help screen until the user closes it.
pub fn show() {
    let _screen = Screen::enter();
    let last = HELP_DATA.len() - 1;
    let mut sel = 0usize;
    let mut scroll = 0usize;
    tui::clear_screen();

    loop {
        tui::adjust_scroll(sel, &mut scroll, vis());
        draw(sel, scroll);
        match read_key() {
            Key::Esc | Key::Ctrl('c') | Key::Char('q') | Key::Eof => return,
            Key::Up | Key::Char('k') => sel = sel.saturating_sub(1),
            Key::Down | Key::Char('j') => sel = (sel + 1).min(last),
            Key::PageUp => sel = sel.saturating_sub(vis()),
            Key::PageDown => sel = (sel + vis()).min(last),
            Key::Home | Key::Char('g') => sel = 0,
            Key::End | Key::Char('G') => sel = last,
            Key::Resize => tui::clear_screen(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_has_entries() {
        assert!(matches!(HELP_DATA[0], Help::Section(_)));
        for pair in HELP_DATA.windows(2) {
            assert!(
                !matches!(pair, [Help::Section(_), Help::Section(_)]),
                "a section without entries"
            );
        }
        assert!(matches!(HELP_DATA[HELP_DATA.len() - 1], Help::Item(..)));
    }
}
