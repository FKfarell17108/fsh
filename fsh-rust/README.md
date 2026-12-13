# FSH: Rust Edition v3.0.0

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
| Feature set | Complete | Partial | Complete |
| Run-time dependencies | Node.js, nvm, npm packages | None | None |
| Installed as | `dist/` + `node_modules/` | One binary | One binary, about 1.4 MB |
| Third-party code | npm dependency tree | None | 3 small crates (`libc`, `unicode-width`, `serde_json`) |
| Memory safety | Managed by Node | Manual (out-of-bounds reads were found) | Checked by the compiler |
| Terminal for `vim`, `ssh`, ... | Emulated through a PTY layer | PTY layer | The child uses the real terminal |
| Automated tests | None | None | 75 unit tests + 4 terminal-driven suites |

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
- `ls` and `dir` open the browser only when typed bare at a terminal. With arguments, a pipe or a redirect they are the system programs, so `ls -la`, `ls | wc -l` and scripts keep working.

### Prompt and typing

- Subcommands (`git status`, `npm run`, `sudo ls`) are coloured after every `|`, `&&`, `||` and `;`, not only for the first command on the line.
- Scanning `PATH` never blocks typing. On WSL the `PATH` includes slow Windows folders; the scan runs in the background.
- The login environment is cached in `~/.cache/fsh/login-env` and only read again when a shell startup file changes. The original ran a login shell on every start, about 300 ms each time.
- In the activity log, Enter on a command puts it on the prompt. In the original it only closed the list.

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
- Folder size stops counting after a fixed number of entries (shown with a leading `>`), so a huge tree cannot stall the cursor.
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

---

## Features

The Rust edition has every feature of the original. This is the summary; the per-key description of each screen is in the [TypeScript README](../fsh-typescript/README.md#features), and inside the shell under `helps`.

### Core shell

- Run any program, with pipes (`|`), redirection (`>`, `>>`, `<`), `&&`, `||`, `;` and background jobs (`&`)
- Variables (`$HOME`, `$?`), quoting, `~` expansion
- Aliases and environment variables from `~/.fshrc`
- Interactive programs (`vim`, `nano`, `htop`, `ssh`, `sudo`) work as in any shell
- `fsh -c "command"` runs one command line and exits

### Builtin commands

| Command | What it does |
|---|---|
| `ls` | File browser: grid, preview, git status, search |
| `dir` | The same browser, folders only |
| `cd`, `pwd`, `echo`, `type`, `exit` | The usual |
| `clear` / `cls` | Clear the screen and scrollback |
| `alias` / `unalias` | Manage aliases |
| `history` | Activity log (also Ctrl+H) |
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
- **Completion picker** (Tab): commands, subcommands and paths.
- **Help** (`helps`): 285 entries in 28 sections.

### Prompt

- Current folder, git branch and status (staged, modified, untracked, ahead/behind)
- Syntax colouring while typing
- Editing keys: arrows, Home/End, Delete, Ctrl+A/E/F, Ctrl+U/K/W, Ctrl+L, Ctrl+P/N, Alt+B/F/D, Ctrl+Left/Right, history with Up/Down
- UTF-8 input and wrapping of long lines

---

## Changelog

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

### Install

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
bash tests/smoke.sh           # shell language, builtins, exit codes
python3 tests/interactive.py  # prompt, line editor, completion
python3 tests/screens.py      # history manager, bookmarks, activity log
python3 tests/browser.py      # ls / dir browser, file operations, undo
python3 tests/extras.py       # search, trash, helps, neofetch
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
| `~/.cache/fsh/login-env` | Cached login environment (Rust edition only) | - |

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

## Trademark Notice

"FSH", "FK Shell", and related branding elements may be trademarks of Farell Kurniawan / FK Universe.
Unauthorized use of the project identity, branding, or misleading forks may be restricted.
