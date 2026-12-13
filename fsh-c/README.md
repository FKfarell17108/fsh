# FSH: C Edition v0.1.0

> A partial port of the FSH shell to C. **Discontinued**: the port moved to Rust before this edition was finished.

---

## Status

**This edition is not complete and is no longer developed.** It is kept as a record and as a second reference for how the screens can be built without a runtime.

Do not use it as a daily shell or on files you care about: it has known bugs that can lose data (see [Known problems](#known-problems)). Use the [Rust edition](../fsh-rust/) instead.

---

## What is this?

This is **FSH** (FK Shell) ported from the original [TypeScript edition](../fsh-typescript/) to plain C: about 16,300 lines, no libraries beyond libc and libutil, built with CMake and Ninja.

## Why it was ported

The TypeScript edition is a login shell that needs Node.js, nvm and a `node_modules/` folder to start. The aim was a shell that is one native binary: faster to start, and with no third-party packages between the terminal and the system.

## Why it was discontinued

An audit of the port against the TypeScript edition found three things:

- **It was not 1:1.** Many screens behaved differently from the original (grid navigation, Esc handling, move mode, colours, status bar), and several features were still missing.
- **It had bugs the original does not have**, some of them able to lose data.
- **The remaining work was the risky kind.** A shell written in C needs every buffer, string and file descriptor handled by hand, and the audit had already found reads outside a buffer. Rust gives the same single-binary result with those errors ruled out by the compiler.

So the port was restarted in Rust, which is now complete: see [`fsh-rust`](../fsh-rust/).

---

## What was ported

| Area | Status |
|---|---|
| Lexer, parser, pipelines, redirects, job control | Done |
| PTY passthrough for interactive programs | Done |
| Builtins, `~/.fshrc`, command history | Done |
| Raw-mode line editor | Basic: arrows, Home/End, Delete, Backspace only |
| Syntax highlighting, git-aware prompt | Done, with colour differences |
| `ls` / `dir` file browser | Mostly: grid, search, sort, bookmarks, clipboard, create, rename, delete to trash, preview, git badges |
| Tab completion and picker | Done |
| History manager (Tab on an empty line) | Done |
| Bookmark picker (Ctrl+B) | Done |
| Fuzzy search (Ctrl+R) | Done |
| Activity log (Ctrl+H) | Done |
| File history screen with undo | **Not ported** (the log is written, there is no screen) |
| Trash manager (`trash`) | **Not ported** (items are trashed, there is no screen) |
| `helps` screen | **Not ported** |
| Full `neofetch` | **Not ported** |
| Image and video preview | **Not ported** (dimensions are shown, the image is not opened) |
| Move mode with a folder picker | **Not ported** (cut and paste instead) |
| Editor picker | **Not ported** (always `$EDITOR`, or the first of `nano` / `vim` / `vi`) |

---

## What it does better than the TypeScript edition

- One native binary, no Node.js and no npm packages.
- Single quotes are fully literal.
- `$?` is correct between commands.
- Redirects also work on builtins.
- Exit codes follow POSIX.
- `vim x && echo y` continues to `echo`; the original dropped the rest of the chain.

All of these are also in the Rust edition.

---

## Known problems

Found by the audit and not fixed.

**Can lose data**

- Rename replaces an existing file without asking: renaming `a.txt` to `b.txt` when `b.txt` exists destroys `b.txt`.

**Bugs**

- Reading PNG and BMP dimensions can read outside the buffer.
- Unknown keys leave text on the line (Ctrl+Right inserts `;5C`, PgUp/PgDn insert `~`).
- An undefined variable becomes an empty argument: `ls $UNSET` runs `ls ''`.
- History lines longer than 4096 bytes are read as two entries.
- `fshrc init` reports success even when the file could not be written.
- Paths at the filesystem root become `//name`, so bookmarks there do not match.
- Going more than 32 folders deep makes Tab return to the wrong folder.
- The startup banner logic is reversed: the banner shows in a fresh terminal instead of when started from another shell.

**Different from the original**

- Line editor: no Ctrl+A/E/U/K/W/L, no Alt+B/F, no UTF-8 input, no wrapping of long lines.
- Browser: items run down the columns instead of across the rows, the cursor wraps at the edges, Space also moves down, Esc closes at once instead of step by step, no Home/End.
- Browser: plainer colours and status bar, no mini bar, folder size in the preview only counts the top level.
- `dir`: linked folders are missing, and there is no git repository or branch in the status bar.
- Syntax highlighting colours ordinary arguments as missing paths.

---

## Changelog

### v0.1.0 - Discontinued

- **Phase 1, core shell:** lexer and parser, pipelines, redirects, job control, PTY passthrough, builtins, `.fshrc`, raw-mode line editor, history.
- **Phase 2, prompt:** syntax highlighting while typing, git-aware prompt.
- **Phase 3a, file browser:** grid navigation, fuzzy search, sort picker, bookmarks, clipboard, create / rename dialogs, delete to trash, split and overlay preview, git status badges, open in `$EDITOR`.
- **Phase 3b, completion:** command, subcommand and file candidates, completion picker, history manager, bookmark picker from the prompt.
- **Phase 3c, search and activity log:** fuzzy search over history, files, folders, programs, builtins and aliases; activity log viewer.
- Fixed during phase 3c: raw mode was switched off globally when a nested picker closed; a bare Escape waited for a second key.
- Development stopped here. The port continued in Rust as v3.0.0.

---

## Build

```bash
cmake -G Ninja -S . -B build    # once
ninja -C build                  # after every source change
./build/src/fsh
```

Leave with `exit`.

History and config are shared with the other editions through the same home directory. To try it without touching your own files, give it a throwaway home:

```bash
HOME=/tmp/fsh-test ./build/src/fsh
```
