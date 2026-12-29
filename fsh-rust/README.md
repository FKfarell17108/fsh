# FSH: Rust Edition v3.11.0

> The FSH shell as a single native binary. A complete port of the TypeScript edition, with its bugs fixed.

---

## What is this?

This is **FSH** (FK Shell) rewritten in Rust. It is a port of [`fsh-typescript`](../fsh-typescript/) v2.2.1, the original edition, and it is the edition in daily use today.

The goal of the port was simple: every screen, every key and every data file of the TypeScript edition, in a program that needs nothing but itself to run. Where the original was wrong, this edition does the right thing instead of copying the mistake.

---

## Why it was ported

- **No Node.js at run time.** The TypeScript edition is a login shell that depends on Node.js, nvm and a `node_modules/` folder. A shell is the first program a terminal starts, so every one of those is a part that can break the terminal, and each npm package is code from someone else running with full access to the machine. The Rust edition is one file.
- **Speed.** Nothing has to be loaded and compiled when a terminal opens, and slow work (scanning `PATH`, reading the login environment) is cached or moved off the typing path.
- **Correctness.** The port was a chance to go through every feature and fix what was wrong, with tests to keep it fixed.

---

## Advantages over the other editions

| | TypeScript | C | Rust |
|---|---|---|---|
| Feature set | Complete | Partial | Complete, plus the shell basics the original lacks |
| Run-time dependencies | Node.js, nvm, npm packages | None | None |
| Installed as | `dist/` + `node_modules/` | One binary | One binary, about 1.4 MB |
| Third-party code | npm dependency tree | None | 3 small crates (`libc`, `unicode-width`, `serde_json`) |
| Memory safety | Managed by Node | Manual (out-of-bounds reads were found) | Checked by the compiler |
| Terminal for `vim`, `ssh`, ... | Emulated through a PTY layer | PTY layer | The child uses the real terminal |
| Automated tests | None | None | 120 unit tests + 5 terminal-driven suites |

**Compared to TypeScript:** same features and same data files, without Node, and without the bugs listed below.

**Compared to C:** the C port stopped part-way (no trash viewer, file history screen, `helps` or image preview), differed from the original in many small ways, and had bugs that could lose data, such as a rename that silently replaced an existing file. Rust gives the same single-binary result while the compiler rules out the memory errors that C leaves to the programmer.

---

## What was ported

Everything. Each TypeScript module has a Rust counterpart.

| Area | TypeScript | Rust | Status |
|---|---|---|---|
| Lexer and parser | `parser.ts` | `parser.rs` | Done |
| Running commands | `executor.ts` | `executor.rs` | Done |
| Builtins | `builtins.ts` | `builtins.rs` | Done |
| Aliases, `~/.fshrc` | `aliases.ts`, `fshrc.ts` | `aliases.rs`, `fshrc.rs` | Done |
| Prompt with git info | `main.ts`, `git.ts` | `prompt.rs` | Done |
| Line editing | Node `readline` | `line_editor.rs`, `keys.rs` | Done (written from scratch) |
| Syntax colouring | `highlight.ts` | `highlight.rs` | Done |
| Tab completion + picker | `completion.ts` | `completion.rs`, `picker.rs` | Done |
| Command history + manager | `historyManager.ts` | `history.rs`, `history_manager.rs` | Done |
| Activity log (`history`, Ctrl+H) | `generalHistory.ts` | `activity.rs`, `activity_view.rs` | Done |
| Bookmarks (Ctrl+B) | `bookmarks.ts`, `bookmarkPicker.ts` | `bookmarks.rs` | Done |
| File browser `ls` / `dir` | `interactiveLs.ts`, `interactiveDir.ts` | `browser.rs` | Done (one browser, two modes) |
| Preview panel | `preview.ts` | `preview.rs` | Done |
| Sort picker | `sort.ts` | `sort.rs` | Done |
| Git status in the browser | `git.ts` | `git_status.rs` | Done |
| Copy / move / rename + undo | `fileOps.ts`, `fileOpsLog.ts` | `file_ops.rs`, `file_ops_log.rs` | Done |
| Trash store + manager | `trash.ts`, `trashLs.ts` | `trash.rs`, `trash_view.rs` | Done |
| Fuzzy search (Ctrl+R) | `search.ts` | `search.rs` | Done |
| `helps` screen | `helps.ts` | `helps.rs` | Done |
| `neofetch` banner | `neofetch.ts` | `neofetch.rs` | Done |
| Screen drawing helpers | `tui.ts` | `tui.rs`, `term.rs` | Done |
| Login environment sync | `main.ts` | `env_sync.rs`, `exec_cache.rs` | Done (cached) |

All data files keep the TypeScript format, so both editions can be used on the same home directory.

---

## What was fixed compared to the TypeScript edition

These are deliberate differences. Everything not listed here behaves like the original.

### Shell language

- `$?` is correct between commands: `false; echo $?` prints `1`. The original expanded the whole line before running any of it.
- Single quotes are literal, and `\$` escapes a dollar sign.
- Inside double quotes a backslash only escapes `$`, `` ` ``, `"` and `\`, so `printf "a\nb"` keeps its `\n`.
- `cmd1 & cmd2` runs both commands. The original silently dropped `cmd2`.
- A leading `~` or `~/` in an unquoted word expands to the home directory.
- Redirects also work on builtins (`alias > aliases.txt`).
- A redirect that cannot be opened cancels the command instead of running it anyway.
- Errors go to stderr, and exit codes follow POSIX: 127 not found, 126 not executable, 128+N when killed by signal N.
- A line that cannot be parsed (an unclosed quote, `cmd |`, `echo >`) gives a syntax error and nothing runs. The original ran whatever part of the line it understood.
- An alias works wherever a command starts, so also after `|`, `&&`, `||`, `;` and `&` (`cd x && ll`). The original only looked at the first word of the line.
- `exit` without a number keeps the status of the last command, and `cd` reports the real reason it failed (not a directory, permission denied).
- `ls` and `dir` open the browser only when typed bare at a terminal. With arguments, a pipe or a redirect they are the system programs, so `ls -la`, `ls | wc -l` and scripts keep working.

### Prompt and typing

- Subcommands (`git status`, `npm run`, `sudo ls`) are coloured after every `|`, `&&`, `||` and `;`, not only for the first command on the line.
- Scanning `PATH` never blocks typing. On WSL the `PATH` includes slow Windows folders; the scan runs in the background.
- The login environment is cached in `~/.cache/fsh/login-env` and only read again when a shell startup file changes. The original ran a login shell on every start, about 300 ms each time.
- In the activity log, Enter on a command puts it on the prompt. In the original it only closed the list.
- Pasted text is put on the prompt and runs only when Enter is pressed. In the original every pasted line ran as soon as it arrived.
- Tab completion escapes spaces and other special characters in file names, understands a word typed with quotes or backslashes, and completes a command name after `|`, `&&`, `||` and `;`.
- Two shells open at once keep each other's command history: a command is added to the end of `~/.fsh_history` instead of the file being written again.

### File browser (`ls` / `dir`)

- `ls` and `dir` are one browser with two modes. In the original they were two near copies that had drifted apart.
- `dir` shows the "Move here" bar, and moving into a folder without subfolders no longer closes the browser and drops the move.
- Pasting a cut item, or confirming a move, in the folder the item is already in does nothing instead of renaming it to "name (1)".
- Rename in search results edits the file name, not the relative path.
- The cursor stays where it was after delete and paste.
- PgUp/PgDn scroll the preview straight away.
- Search reads the tree once per search, not once per keystroke.
- Long names are cut to their cell, so columns stay aligned.
- The label next to `[S] Sort:` matches the order in use. Several were backwards in the original ("Date newest" for oldest-first).
- The editor is started directly with the file as an argument, so file names with spaces or quotes open correctly.

### Preview

- Only the visible lines are drawn, not the whole file on every key.
- Tabs are expanded and control characters dropped, so a file cannot break the layout. Wide characters are measured properly.
- Linked folders can be browsed.
- Folder size stops counting after a fixed number of entries or 60 ms (shown with a leading `>`), and does not enter other filesystems, so a huge tree or a slow Windows drive under `/mnt` cannot stall the cursor. The listing of a previewed folder is limited to 120 ms in the same way; when it is cut short the counts are shown with a leading `>`.
- Pipes and devices are never opened.

### File operations and trash

- A folder cannot be copied or moved into itself.
- Rename refuses a name that is already taken instead of replacing the other file.
- Symlinks are copied as links, not followed.
- Move only falls back to copy-and-delete when the target is on another filesystem.
- Trash works across filesystems.
- Restore never replaces an existing file; the restored item is named "name (restored)".
- A restore or delete that fails is reported instead of ignored.
- Binary files in the trash are shown as "(binary file)", not as raw bytes.

### Search (Ctrl+R)

- The file tree is read once per search session and every match is scored. The original walked the disk again on each keystroke and kept whichever 80 matches came first.
- Heavy tool folders (`.cargo`, `.rustup`, `.nvm`, `target`, ...) are skipped.
- A file that vanished, a binary file, or a machine without an editor gives a message instead of a crash.
- The command put on the prompt for opening a file is quoted, so any file name survives.
- Cancelling a delete returns to the file or folder panel, not to the result list.

### Other

- No PTY layer. Node needed one to hand the terminal to `vim`, `ssh` and similar programs; a native process lets the child use the terminal directly.
- `neofetch` prints what the original actually printed (user, host, OS, kernel, shell). The original's README also mentions CPU, RAM, disk, uptime and IP, but its code never printed them.
- Two shells open at once do not overwrite each other's activity log.
- `helps` entries are reworded where this edition behaves differently.

### Shell basics the original does not have

Added in v3.1.0. In the TypeScript edition each of these either failed with "command not found" or was passed to the program as typed.

- Wildcards. `rm *.log` used to hand the program a literal `*.log`.
- Redirecting error messages. `cmd 2>/dev/null` used to treat `2` as a file name.
- `export`, `unset`, `NAME=value` and `NAME=value command`.
- `$(command)`, backticks, `${NAME}` and `${NAME:-default}`.
- `cd -`.
- `#` comments on the command line.
- Job control: Ctrl+Z, `jobs`, `fg`, `bg`, `kill %N`. A background job reports when it is done.
- Builtins that print text (`alias`, `export`, `jobs`, `type`, `pwd`) can be piped: `alias | grep git`.

---

## Features

The Rust edition has every feature of the original. This is the summary; the per-key description of each screen is in the [TypeScript README](../fsh-typescript/README.md#features), and inside the shell under `helps`.

### Core shell

- Run any program, with pipes (`|`), `&&`, `||`, `;` and background jobs (`&`)
- Redirection: `>`, `>>`, `<`, and for error messages `2>`, `2>>`, `2>&1`, `>&2`, `&>`
- Wildcards: `*.txt`, `file?.md`, `[abc]*`, across folders (`src/*.rs`)
- Variables: `$HOME`, `${HOME}`, `${NAME:-default}`, `$?`, `$$`, `$!`
- Setting variables: `NAME=value`, `export NAME=value`, `unset NAME`, and `NAME=value command` for one command only
- Command substitution: `$(command)` and backticks
- Job control: Ctrl+Z stops the running command; `jobs`, `fg`, `bg` and `kill %N` manage it
- Quoting, `~` expansion, `#` comments
- Aliases and environment variables from `~/.fshrc`
- Interactive programs (`vim`, `nano`, `htop`, `ssh`, `sudo`) work as in any shell
- `fsh -c "command"` runs one command line and exits
- `fsh update` shows what a newer release changes and installs it; a new terminal says when one is out

### Builtin commands

| Command | What it does |
|---|---|
| `ls` | File browser: grid, preview, git status, search |
| `dir` | The same browser, folders only |
| `cd`, `pwd`, `echo`, `type`, `exit` | The usual; `cd -` returns to the previous folder, `echo` knows `-n` and `-e` |
| `command name` | Run the program itself, past an alias or the file browser; `command -v name` says what a name would run |
| `exec program` | Replace the shell with another program |
| `wait` | Wait for background jobs (all, `%N` or a process id); Ctrl+C stops waiting |
| `umask` | Show or set the permission mask for new files |
| `open` | Open a folder, file or web address with its desktop application (Explorer and Windows applications under WSL); without arguments, the current folder |
| `copy` | Put what is piped in, or the files named, on the clipboard (`pwd \| copy`, `copy notes.txt`) |
| `clipboard` | Print the text on the clipboard (`clipboard > notes.txt`) |
| `extract` | Unpack archives into the current folder, each under a new name (`extract photos.zip src.tar.gz`) |
| `archive` | Pack files and folders into a new archive; the ending of the name decides the format (`archive site.zip index.html img`) |
| `z` | Jump to a folder visited before by a few letters of its name (`z fsh`, `z proj rust`); alone it shows the likely folders to pick from, `z -l` lists them |
| `export` / `unset` | Set, list or remove environment variables |
| `jobs`, `fg`, `bg` | List jobs; continue one in the foreground or background |
| `kill %N` | End a job by its number |
| `clear` / `cls` | Clear the screen and scrollback |
| `alias` / `unalias` | Manage aliases |
| `history` | Activity log (also Ctrl+H); in a pipe or with a redirect, the command history as text (`history \| grep git`) |
| `search` | Fuzzy search (also Ctrl+R) |
| `bookmarks` | Bookmark picker (also Ctrl+B) |
| `trash` | Trash manager |
| `helps` | Key reference for every screen |
| `fshrc` | Config manager (`init`, `reload`, `path`, `version`) |
| `source ~/.fshrc` | Reload the config |
| `neofetch` | Startup banner (`preview`, `on`, `off`) |
| `fsh` | Version banner and tips |

### Screens

- **File browser** (`ls`, `dir`): grid with colours, split or overlay preview, preview mode with a cursor, image preview with `feh`, per-file git status, sort picker, hidden files toggle, recursive search (`/`), multi-select, copy / cut / paste, rename, move mode, new file and folder, delete to trash, bookmarks, editor picker.
- **File history** (`H` in the browser): every copy, move and rename with details and undo.
- **Trash manager** (`trash`): list, sort, preview, browse a trashed folder, restore, delete forever, empty trash.
- **Fuzzy search** (Ctrl+R): history, folders, files, builtins, aliases and programs in one list; `cd` into a folder, preview a file and open it in an editor, or send either to the trash.
- **Activity log** (Ctrl+H): commands, file operations and trash actions, grouped, with detail view and delete.
- **History manager** (Tab on an empty line): command history grouped by time.
- **Bookmarks** (Ctrl+B): saved folders.
- **Completion picker** (Tab): commands, subcommands, paths, git branches, known folders, jobs and variable names.
- **Help** (`helps`): 300 entries in 28 sections.

### Prompt

- Current folder, git branch and status (staged, modified, untracked, ahead/behind)
- Syntax colouring while typing
- Editing keys: arrows, Home/End, Delete, Ctrl+A/E/F, Ctrl+U/K/W, Ctrl+L, Ctrl+P/N, Alt+B/F/D, Ctrl+Left/Right, history with Up/Down
- Up and Down only walk through the commands that start with what is already typed
- Suggestion from history in grey after the cursor: Right or End takes all of it, Ctrl+Right or Alt+F one word; a command that cannot run is never suggested
- A command typed with a space in front is run but not saved to the history or the activity log
- Ctrl+Y puts back the text last removed with Ctrl+U, Ctrl+K, Ctrl+W or Alt+D
- Alt+. inserts the last word of the previous command; pressed again, of the one before
- UTF-8 input and wrapping of long lines
- Alt+Left and Alt+Right on an empty line go back and forward through the folders visited, like a browser; with text on the line they move by a word
- The prompt can be given another shape with `FSH_PROMPT` and other colours with `FSH_COLORS`, in `~/.fshrc` or with `export` (see v3.9.0 in the changelog)
- The terminal is told which folder the shell is in (a duplicated tab or pane in Windows Terminal starts there) and where each prompt and command starts and ends; `FSH_NO_MARKS=1` turns this off

---

## Changelog

### v3.11.0 - Updates

- When a newer fsh is released, the next terminal that opens says so: the new version, its title and the first lines of what it changes. Nothing is installed until you ask for it.
- `fsh update` shows everything the new version changes and asks before installing it. It downloads the binary for your machine (x86_64 or aarch64), checks it against the checksums published with the release, makes sure it starts, and only then replaces the old one. A download that does not match is thrown away and the old binary stays.
- `fsh update --check` only shows what changed. `fsh update --yes` installs without asking, for scripts.
- When fsh is installed in a folder you cannot write to (such as `/usr/local/bin`), `fsh update` says which `sudo` command to run instead.
- The check runs at most once a day, in the background, so a terminal never waits for the network. It asks GitHub for the latest release and sends nothing else. `export FSH_UPDATE=off` in `~/.fshrc` turns the check and the notice off; `fsh update` still works when you type it.
- `helps` has a new **Updates** section, and `fshrc init` writes the setting into a new file as a comment.
- Releases are now published on GitHub for every version, as static binaries that run on any Linux distribution and on WSL.
- 5 new unit tests, 12 new smoke checks and 13 new terminal-driven checks. They use a release made of local files, so no network is needed.

---

### v3.10.1 - Installed Tools

- A tool whose installer writes its PATH line at the end of `~/.bashrc` (the `curl ... | bash` kind) now works in fsh without copying that line to `~/.fshrc`. The environment is taken from bash or zsh started as an interactive shell: the `.bashrc` most systems ship stops at its top for any other shell, so a plain login shell never reached those lines.
- When `$SHELL` is fsh itself, bash is asked. Other shells, and an interactive one that fails or takes more than 6 s, are asked the plain way as before.
- What the startup files print (a banner, a greeting) no longer mixes with the environment that is read.
- The shell that is asked runs in a session of its own and cannot touch the terminal. The result is cached as before: here the first start after `~/.bashrc` changes takes about 0.4 s, every other start about 5 ms.
- No new terminal is needed after such an install: before each prompt and each command fsh looks whether a startup file of the login shell (`~/.bashrc`, `~/.profile`, `~/.zshrc`, ...) has changed, and takes the environment again when one has. A change in a file those files load is not noticed; `fshrc reload` takes it.
- 1 new unit test, 2 new smoke checks and 4 new terminal-driven checks.

---

### v3.10.0 - Open With

- File browser: Enter on a file now asks **Open with**, on two rows: the editors that run in the terminal (`nvim`, `vim`, `vi`, `nano`, ...) and the desktop applications that are installed. Left and Right move along a row, Up and Down change rows, Enter opens, Esc leaves.
- `W` opens the same popup for whatever the cursor is on. For a folder it lists what can open a folder: VS Code, Cursor, Zed, Sublime Text and the file manager.
- Under WSL the desktop applications are those of Windows: VS Code, Cursor, Zed, Sublime Text, Notepad++ and Notepad, each looked for where it installs itself. VS Code, Cursor and Zed are started through their own WSL launchers, so they open the file inside WSL; the others are given the path as Windows writes it. On a Linux desktop the same names are looked for on PATH.
- **Default app** opens the file with whatever the desktop uses for its kind, like a double click; for a folder under WSL it is File Explorer.
- A desktop application opens in its own window and the browser stays where it was. The application chosen last is the one highlighted next time, separately for files and for folders.
- `FSH_OPEN_WITH` adds applications of your own, as `Name=/path/to/program` pairs split by commas (`export FSH_OPEN_WITH='Typora=/mnt/c/Program Files/Typora/Typora.exe'`). A program that ends in `.exe` is given a Windows path.
- `[W] Open with` is in the key hints at the bottom of the browser.
- Images, documents (`pdf`, `docx`, `xlsx`, `pptx`, `odt`, `epub`, ...) and videos open straight away with the application the desktop uses for them, since no editor can show them. Where there is no such application, a popup says that the kind of file is not supported yet.
- feh is now used for images only where the desktop has no application to ask. It was started with two options it does not have (`--name`, `--no-embed`, taken over from the TypeScript edition); they are gone, a session that was never told where the display is still finds it, and the message no longer says "feh is not installed" when the reason is another one.
- 2 new unit tests and 34 new terminal-driven checks. The checks use stand-ins, so no real application is started.

---

### v3.9.0 - Your Prompt

- `FSH_PROMPT` sets the shape of the prompt. It is text with pieces in braces: `{folder}` (name of the current folder), `{path}` (the whole path, `~` for home), `{user}`, `{host}`, `{clock}` (`14:05`), `{git}`, `{time}` (how long the last command took, when that was 2 s or more), `{status}` (`✗ 1` after a failed command) and `{arrow}` (` > `, red after a failed command). `{git}`, `{time}` and `{status}` bring their own space in front and are left out when they have nothing to say. `\n` starts a new line. The prompt as it always was is `fsh/{folder}{git}{time}{status}{arrow}`.
- `FSH_COLORS` sets colours, as `part=colour` pairs split by spaces or commas. Parts: `text` (what is written outside the braces), `folder`, `user`, `host`, `clock`, `branch`, `time`, `arrow`. Colours: `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, `gray`, the `bright-` kinds, `none`, or `#RRGGBB`. A pair that is not understood is skipped.
- Both are ordinary variables: put them in `~/.fshrc` (`export FSH_PROMPT='{user}@{host} {path}{git}{arrow}'`), or type the `export` at the prompt to try one; the next prompt already uses it. `unset` brings the usual prompt back. The other editions ignore them.
- A prompt of several lines is written once per command; only its last line is drawn again while typing.
- Search (Ctrl+R): a new group, **Folders you visit**, holds the folders `z` knows. The most likely ones are listed before anything is typed, and a folder found there is not repeated under Directories.
- `fshrc init` writes the two settings into the new file as comments.
- 2 new unit tests and 13 new terminal-driven checks.

---

### v3.8.0 - Completion

- Tab knows what a command takes, instead of offering file names everywhere.
- `git`: its commands (and the names you gave them with `git config alias.*`), then branches and tags for `checkout`, `switch`, `merge`, `rebase`, `branch`, `diff`, `log`, `show`, `reset`, `cherry-pick` and `tag`, remotes and branches for `push`, `pull` and `fetch`, and the actions of `stash` and `remote`. `main..fea` completes the name after the dots. When no branch is called what was typed, file names are offered as before. Git gets 1.5 s to answer.
- `cd` and `rmdir` offer folders only.
- `z`: the known folders that the letters stand for, most likely first (`z sh` + Tab gives `~/projects/shell`). With several matches the picker opens.
- `fg`, `bg`, `wait` and `kill` offer the jobs of the shell (`%1`).
- `$` + Tab completes a variable name anywhere on the line; `export` and `unset` do the same without the `$`.
- `unalias` offers the aliases, `which` and `type` offer commands, `extract` offers archives and folders.
- All of this also works behind `sudo`, `command`, `exec`, `nohup` and `time`, and through an alias (`gco` for `git checkout` completes branches).
- 4 new unit tests and 18 new terminal-driven checks.

---

### v3.7.0 - Archives

- File browser: `Z` packs the selection, or the item under the cursor, into an archive. A name is asked for, with `<name>.zip` filled in; the ending decides the format (`.zip`, `.tar`, `.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`, `.7z`).
- File browser: `E` on an archive unpacks it next to itself. An archive that holds one file or folder gives that file or folder; anything else goes into a new folder named after the archive. Nothing that is already there is written over: a taken name gets ` (1)` added.
- Both are in the key hints at the bottom of the browser, next to New Folder and New File (`E` only while the cursor is on an archive). They show their progress in the status line, and stop when Esc is pressed, leaving nothing half-made behind.
- Preview: an archive shows the list of what is in it (`.zip` and the `.tar` kinds), within a time limit of 150 ms.
- `extract` and `archive` do the same from the prompt.
- The work is done by `zip`, `unzip` and `tar`, and by `7z` or `unrar` for `.7z` and `.rar` when one of them is installed; when it is not, the message names the package to install. A `.rar` can be unpacked but not made.
- Both actions are recorded in the activity log.
- 4 new unit tests, 12 new smoke checks and 21 new terminal-driven checks.

---

### v3.6.0 - Folders

- `z` jumps to a folder the shell has been in before: `z fsh` goes to the visited folder whose name holds `fsh`, choosing the one visited most and most lately. Several words must be found in the path in that order, the last one in the folder's own name (`z proj rust`). A word with a capital letter is matched exactly, otherwise case does not matter. Bookmarked folders are found too.
- `z` alone opens a picker with the likely folders, `z -l words` lists the matches, and a real path (`z ..`, `z ~/x`) works as with `cd`.
- Folders are learned from every change of folder at the prompt (`cd`, `z`, bookmarks, the file browser, search) and kept in `~/.fsh_dirs`. Scripts and `fsh -c` do not add to it; the home folder is left out.
- Alt+Left and Alt+Right on an empty line go one folder back and forward again, for this session. Going somewhere new ends the forward list, as in a browser.
- 4 new unit tests, 4 new smoke checks and 19 new terminal-driven checks.

---

### v3.5.0 - Desktop

- Folder reporting: before every prompt the terminal is told the current folder. Under WSL it is given the way Windows names it (`C:\Users\me`, `\\wsl.localhost\Ubuntu\home\me`), which is what lets Windows Terminal start a duplicated tab or pane in the same folder. Other terminals get a `file://` address.
- Prompt marks: the start and end of the prompt, the start of a command's output and its exit status are marked for the terminal (OSC 133). A terminal that knows them can jump from command to command and show failed ones. Terminals that do not know the codes ignore them; `FSH_NO_MARKS=1` turns all of it off.
- `open` opens a folder, a file or a web address with its application: `open .`, `open report.pdf`, `open https://example.com`. Under WSL this goes through `explorer.exe`, elsewhere through `xdg-open`.
- `copy` puts text on the clipboard, from a pipe (`git log -5 | copy`) or from files (`copy notes.txt`). One newline at the end is left off. Under WSL the text is given to `clip.exe` as UTF-16, so letters outside English arrive intact.
- `clipboard` prints the clipboard as text with Linux line ends (`clipboard > notes.txt`, `clipboard | wc -l`).
- The Windows programs are found even when WSL is set up to leave the Windows folders out of PATH.
- 3 new unit tests, 16 new smoke checks and 9 new terminal-driven checks. The checks use stand-ins for the Windows programs.

---

### v3.4.0 - Builtins and Keys

- `command name ...` runs the program itself: an alias is not applied, and `command ls` is the system `ls`, not the file browser. `command -v name` prints what a name would run (the alias, the builtin, or the path) and fails when there is nothing.
- `exec program ...` replaces the shell with the program, with redirects applied. A program that does not exist is reported and the shell stays.
- `wait` waits for every running background job, `wait %1` or `wait 1234` for one of them, and returns its exit status. Ctrl+C ends the wait and leaves the jobs running.
- `umask` shows the permission mask for new files, `umask 027` sets it.
- `echo -n` leaves out the newline and `echo -e` reads backslash escapes (`\n`, `\t`, `\e`, `\0NNN`, `\xHH`, `\c`).
- `history` prints the command history as numbered text when its output is piped or redirected (`history | grep git`, `history 20 > last.txt`). Typed by itself it still opens the activity log.
- Ctrl+Y puts back the text last removed with Ctrl+U, Ctrl+K, Ctrl+W or Alt+D, also on a later line.
- Alt+. inserts the last word of the previous command; pressed again it is replaced by the last word of the command before that.
- 2 new unit tests, 25 new smoke checks and 20 new terminal-driven checks.

---

### v3.3.1 - Suggestions

- A command that cannot run (a mistyped name, a program that was removed) is never suggested. It stays in the history, so Up still brings it back to be corrected.
- 1 new unit test and 3 new terminal-driven checks.

---

### v3.3.0 - Prompt

- The prompt no longer waits for git. `git status` runs in the background and the prompt gives it 80 ms; a repository that answers later (a big one, or one on a Windows drive under `/mnt`) is shown with what was last known about it, or as `(branch ?)` when nothing is known yet, and the answer is used by the next prompt. Before, every prompt could wait up to 2 seconds.
- Time of a slow command: after a program that ran for 2 seconds or more, the next prompt shows how long it took (`12s`, `1m 4s`, `2h 3m`). Screens of fsh itself, such as the file browser, are not timed.
- Status of a failed command: the next prompt shows it, for example `✗ 127`, next to the red arrow. A program ended with Ctrl+C or stopped with Ctrl+Z is not reported as a failure.
- 1 new unit test and 8 new terminal-driven checks.

---

### v3.2.0 - Typing

- Up and Down search by what is typed: with `git` on the line, Up only shows commands that start with `git`, and Down comes back to the typed text. On an empty line they walk the whole history as before. Editing a recalled line starts a new search from what it says now.
- Suggestions: while typing, the rest of the newest command in the history that starts the same way is shown in grey after the cursor. Right, End, Ctrl+F or Ctrl+E takes all of it; Ctrl+Right or Alt+F takes one word. Enter runs only what was typed.
- A command typed with a space in front is run but not written to `~/.fsh_history` or the activity log, so a line holding a password can be kept out of both.
- 2 new unit tests and 10 new terminal-driven checks.

---

### v3.1.1 - Fixes

**Aliases after operators, syntax errors, safe paste, history shared between shells**

- Aliases are expanded wherever a command starts: `cd x && ll`, `gs | ll`, `FOO=1 ll`. Quoted text, `$(...)` and comments are left alone.
- Syntax errors are reported and nothing runs: an unclosed `"`, `'`, `` ` `` or `$(`, a `|`, `&&` or `||` with nothing after it, a redirect without a file. The exit status is 2.
- Bracketed paste: pasted text is put on the prompt, never run by itself. Several lines become one line joined with `;`, lines ending in `\`, `|`, `&&` or `||` are continued, and comments and control characters are dropped.
- Tab completion: file names with spaces or special characters are escaped (`My\ File\ \(1\).txt`), words typed with quotes or backslashes are completed, the first word after an operator completes as a command, and a first word with a `/` completes as a path.
- Command history is appended to `~/.fsh_history`, so two open shells no longer overwrite each other. The file is trimmed back to 500 entries when a shell starts, and is rewritten through a temporary file.
- `exit` without a number uses the status of the last command; `exit abc` reports the bad argument.
- `cd` reports why it failed: "Not a directory", "Permission denied".
- A bare `> file` creates the file.
- File browser: the cursor no longer freezes on `/mnt`, `/lib` or any folder that holds a slow or mounted filesystem. Adding up a folder's size is limited to 60 ms and stays on one filesystem; before, moving onto `/mnt` in `/` could block for 20 seconds.
- File browser and Tab completion: listing a folder no longer asks the disk about every entry (only about links), so a folder with thousands of entries on a Windows drive, such as `/mnt/c/Windows/System32`, opens without a pause. The listing shown in the preview panel is limited to 120 ms.
- 11 new unit tests, 18 new smoke checks and 9 new terminal-driven checks.

---

### v3.1.0 - Shell Basics

**Wildcards, stderr redirects, variables, command substitution, job control**

- Wildcards `*`, `?` and `[...]`, in any part of a path. A pattern that matches nothing is passed on as typed, as in bash.
- Redirects for error messages: `2>`, `2>>`, `2>&1`, `>&2`, `&>`, `&>>`. They also apply to builtins.
- `export`, `unset`, `NAME=value`, and `NAME=value command` for a single command.
- `$(command)` and backticks, also nested and inside double quotes.
- `${NAME}`, `${NAME:-default}`, `$$` and `$!`.
- `cd -` returns to the previous folder.
- `#` starts a comment.
- Job control: every command runs in its own process group. Ctrl+Z stops it, `jobs` lists, `fg` and `bg` continue, `kill %N` ends a job. Finished background jobs are reported at the next prompt.
- Text builtins work inside pipelines (`alias | grep x`, `export | sort`).
- 15 new entries in `helps`; new terminal-driven test suite for job control.

Not included yet: `if` / `for` / `while`, functions, here-documents (`<<`), brace expansion (`{a,b}`) and arithmetic (`$((1+2))`). Scripts that need them still run through their own interpreter (`#!/bin/bash`).

Every variable is an environment variable in FSH: `NAME=value` on its own does the same as `export NAME=value`.

---

### v3.0.0 - Rust Edition

**Complete rewrite in Rust**

- Every feature of the TypeScript edition v2.2.1, in one native binary with no run-time dependencies.
- Same screens, keys and data files; the two editions can share a home directory.
- Line editor written from scratch (the original relied on Node's `readline`).
- `ls` and `dir` merged into one browser with two modes.
- Login environment and `PATH` scan cached, so opening a terminal does not wait for them.
- More than 40 bugs and rough edges of the original fixed; see [What was fixed](#what-was-fixed-compared-to-the-typescript-edition).
- Safer file operations: no silent overwrite on rename or restore, no copy of a folder into itself, trash across filesystems.
- First edition with automated tests: unit tests, and suites that drive the shell through a real terminal.

The version continues from the TypeScript edition (2.2.1), since this is the same shell and a full rewrite. Earlier history is in the [TypeScript changelog](../fsh-typescript/README.md#changelog).

---

## Setup

### Install a release

```bash
curl -fsSL https://raw.githubusercontent.com/FKfarell17108/fsh/main/install.sh | sh
```

This installs the latest release as `~/.local/bin/fsh`, after checking its checksum, and offers to make it the login shell. `fsh update` keeps it up to date. The installer's options (`--login-shell`, `--version`, `--uninstall`) are described in the [main README](../README.md#install). The rest of this section is for building fsh yourself.

### Prerequisites

- Linux or WSL
- A recent Rust toolchain from [rustup](https://rustup.rs) (built and tested with 1.95); only needed to build
- Optional: `git` (prompt and browser status), `feh` (image preview), an editor (`nvim`, `vim`, `nano`, ...)

### Build and try

```bash
cd fsh-rust
cargo build --release
./target/release/fsh
```

Leave with `exit` or Ctrl+D. Nothing is installed by this.

### Install your build

```bash
./install.sh
```

This builds the release binary and copies it to `/usr/local/bin/fsh-rust` (asks for `sudo`). Run it again after every code change.

### Set as the login shell

Create the launcher `/usr/local/bin/fsh`:

```bash
#!/bin/bash

# Fall back to bash when there is no terminal (VSCode server runs scripts
# this way), inside VSCode, or when the fsh binary is missing.
if [[ ! -t 0 ]] || \
   [[ -n "$VSCODE_AGENT_FOLDER" ]] || \
   [[ -n "$VSCODE_IPC_HOOK_CLI" ]] || \
   [[ -n "$VSCODE_HANDLES_SIGPIPE" ]] || \
   [[ ! -x /usr/local/bin/fsh-rust ]]; then
  exec /bin/bash "$@"
fi

exec /usr/local/bin/fsh-rust "$@"
```

Then make it executable, register it and select it:

```bash
sudo chmod +x /usr/local/bin/fsh
echo "/usr/local/bin/fsh" | sudo tee -a /etc/shells
chsh -s /usr/local/bin/fsh
```

Open a new terminal. If you use nvm, load it in the launcher before the last line, as the [TypeScript launcher](../fsh-typescript/README.md#set-as-default-shell) does, so `node` is on the `PATH`.

---

## Tests

```bash
cargo test                    # unit tests
bash tests/smoke.sh           # shell language, builtins, exit codes, fsh update
bash tests/installer.sh       # the one-line installer (../install.sh)
python3 tests/interactive.py  # prompt, line editor, completion
python3 tests/screens.py      # history manager, bookmarks, activity log
python3 tests/browser.py      # ls / dir browser, file operations, undo
python3 tests/extras.py       # search, trash, helps, neofetch
python3 tests/jobs.py         # Ctrl+C, Ctrl+Z, jobs, fg, bg, kill %N
```

The Python suites start the shell in a pseudo-terminal, press keys and read the screen. All of them run in a throwaway home directory, so your own history, bookmarks and trash are never touched. Build with `cargo build --release` first.

---

## Data files

Same files and formats as the TypeScript edition.

| File | Contents | Max entries |
|---|---|---|
| `~/.fsh_history` | Command history | 500 |
| `~/.fsh_general_history.json` | Activity log: commands, file operations, trash | 500 |
| `~/.fsh_fileops.json` | File operation log: copy, move, rename | 200 |
| `~/.fsh_trash/` | Trashed items | - |
| `~/.fsh_trash/.meta.json` | Trash metadata: original paths, timestamps | - |
| `~/.fsh_bookmarks.json` | Bookmarked folders | - |
| `~/.fshrc` | Config: aliases, environment variables | - |
| `~/.fsh_neofetch` | Startup banner on/off | - |
| `~/.fsh_dirs` | Folders visited, for `z` (Rust edition only) | 300 |
| `~/.fsh_open_with` | The application chosen last in "Open with", for files and for folders (Rust edition only) | 2 |
| `~/.cache/fsh/login-env` | Cached login environment (Rust edition only) | - |
| `~/.cache/fsh/update.json` | The latest release found by the daily update check, and when it was checked (Rust edition only) | 1 |

---

## Source layout

```
fsh-rust/
├── Cargo.toml
├── install.sh           build and install the binary
├── src/
│   ├── main.rs          startup and the prompt loop
│   ├── parser.rs        lexer and parser
│   ├── executor.rs      pipelines, redirects, running programs
│   ├── builtins.rs      builtin commands
│   ├── line_editor.rs   the prompt's editor
│   ├── keys.rs          keyboard decoding for every screen
│   ├── tui.rs, term.rs  drawing helpers, raw mode, colours
│   ├── browser.rs       ls / dir file browser
│   ├── preview.rs       preview panel
│   ├── file_ops.rs      copy / move / rename and their log
│   ├── trash.rs         trash store
│   ├── search.rs        fuzzy search
│   └── ...              one file per screen or store
└── tests/               smoke test and terminal-driven suites
```

Each source file starts with a comment that names the TypeScript file it ports and lists every deliberate difference.

---

## License

Apache License, Version 2.0. See [LICENSE](../LICENSE) and [NOTICE](../NOTICE). The license covers the code; the names "FSH" and "FK Shell" and the FSH logo are not licensed with it.
