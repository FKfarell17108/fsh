# FSH (FK Shell)

> An interactive Unix shell with a file browser, fuzzy search, trash and history built in. One static binary, no runtime, for Linux and WSL.

FSH is a shell for everyday use in the terminal. On top of the usual shell features (pipes, redirection, `&&` / `||` / `;`, background jobs, variables, aliases) it ships a set of full-screen tools that open straight from the prompt: type `ls` and you get a file browser with a preview, git status, copy and paste, undo and a trash you can restore from.

---

## Install

```bash
curl -fsSL https://raw.githubusercontent.com/FKfarell17108/fsh/main/install.sh | sh
```

The installer downloads the latest release for your machine, checks it against the published checksums and puts it in `~/.local/bin/fsh`. It needs no root. At the end it asks whether to make fsh your login shell; say no to just try it first by typing `fsh`.

- **Runs on:** Linux on x86_64 or aarch64 (any distribution; the binary is static) and WSL on Windows. Not macOS.
- **Needs:** `curl` to install and update. `git` for the git status in the prompt and the browser.
- **Login shell later:** run the installer again with `--login-shell`. The launcher it sets up falls back to your previous shell anywhere fsh cannot run, so the account always has a working shell.
- **Updates:** when a new version is out, the next terminal says so and lists what changed. `fsh update` shows everything and installs it after you say yes. `export FSH_UPDATE=off` in `~/.fshrc` turns the notice off.
- **Uninstall:** `curl -fsSL https://raw.githubusercontent.com/FKfarell17108/fsh/main/install.sh | sh -s -- --uninstall` removes fsh and gives the login shell back. Your history and settings are kept unless you delete `~/.fshrc`, `~/.fsh_*` and `~/.cache/fsh`.

To build from source instead, see [Build from source](#build-from-source).

### Is it a replacement for bash scripts?

No. FSH is made for typing at the prompt. It does not have `if`, `for`, `while` or functions, and `~/.fshrc` holds aliases and environment variables only. Scripts keep working as they always did: a script with `#!/bin/bash` (or `#!/bin/sh`) at the top is run by that shell, whatever your login shell is. Tools that add a line to `~/.bashrc` when you install them (nvm, cargo, ...) are picked up by fsh too.

---

## Editions

This repository holds every implementation of FSH. They are the same shell, with the same screens, keys and data files, written in different languages.

## Editions

| Edition | Folder | Version | Status |
|---|---|---|---|
| **Rust** | [`fsh-rust/`](fsh-rust/) | 3.11.0 | **Active.** The one to install and use. All features of the TypeScript edition, native binary. |
| **TypeScript** | [`fsh-typescript/`](fsh-typescript/) | 2.2.1 | **Original (master).** Where every feature was first designed. Kept as the reference; no longer the daily shell. |
| **C** | [`fsh-c/`](fsh-c/) | 0.1.0 | **Discontinued.** A partial port that was dropped in favour of Rust. Not complete; do not use it on files you care about. |

The TypeScript edition is the master: it defines what FSH is. A port is finished when it has every feature of the master, and it is allowed to differ only where the master is wrong.

### Which one should I use?

Use the **Rust edition**. It does everything the TypeScript edition does, starts without Node.js, and fixes the bugs listed in [its README](fsh-rust/README.md#what-was-fixed-compared-to-the-typescript-edition).

### How they compare

| | TypeScript | C | Rust |
|---|---|---|---|
| Feature set | Complete (the reference) | Partial | Complete |
| Needs at run time | Node.js + npm packages | Nothing | Nothing |
| What gets installed | `dist/` + `node_modules/` | One binary | One static binary (about 2 MB) |
| Source size | about 8,800 lines | about 16,300 lines | about 18,000 lines |
| Memory safety | Managed by Node | Manual | Checked by the compiler |
| Automated tests | None | None | Unit tests + terminal-driven tests |
| Known data-loss bugs | Some (fixed in Rust) | Yes | None known |

---

## What FSH does

| Area | What you get |
|---|---|
| Shell | Pipes, redirection, `&&` `||` `;`, background jobs, variables, aliases, `~/.fshrc` |
| `ls` / `dir` | Full-screen file browser: grid, preview panel, git status, sort, search, multi-select |
| File work | Copy, cut, paste, rename, move, create, delete to trash, with a log and undo |
| `trash` | Browse, preview, restore or permanently delete trashed items |
| `search` / `Ctrl+R` | Fuzzy search over history, files, folders, builtins, aliases and programs |
| `history` / `Ctrl+H` | Activity log of commands, file operations and trash actions |
| `bookmarks` / `Ctrl+B` | Saved folders, one key away |
| Prompt | Git branch and status, syntax colouring while typing, suggestions from history, Tab completion that knows what a command takes; shape and colours set with `FSH_PROMPT` and `FSH_COLORS` |
| `z` | Jump to a folder you visit often by a few of its letters; Alt+Left / Alt+Right go back and forward |
| Desktop | `open`, `copy`, `clipboard`, and "Open with" in the browser; under WSL these use Windows and its applications |
| `fsh update` | Shows what a new version changes and installs it; a new terminal says when one is out |
| `helps` | Every key of every screen on one page |
| `neofetch` | Startup banner with the FSH logo |

The full description of each feature, with every key, is in the [Rust README](fsh-rust/README.md#features) and its changelog, and inside the shell under `helps`.

---

## Shared data files

Every edition reads and writes the same files, in the same format, so you can switch between editions without losing anything.

| File | Contents |
|---|---|
| `~/.fshrc` | Config: aliases and environment variables |
| `~/.fsh_history` | Command history (500 entries) |
| `~/.fsh_general_history.json` | Activity log (500 events) |
| `~/.fsh_fileops.json` | File operation log, used for undo (200 entries) |
| `~/.fsh_bookmarks.json` | Bookmarked folders |
| `~/.fsh_trash/` | Trashed items and their metadata |
| `~/.fsh_neofetch` | Whether the startup banner is on |

---

## Build from source

You need a Rust toolchain from [rustup](https://rustup.rs).

```bash
git clone https://github.com/FKfarell17108/fsh.git
cd fsh/fsh-rust
cargo build --release
./target/release/fsh
```

Installing a build of your own and making it the login shell is described in the [Rust README](fsh-rust/README.md#setup). Contributions are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md), and report security problems privately as [SECURITY.md](SECURITY.md) explains.

---

## Adding a new port

1. Create a folder named `fsh-<language>/` next to the others.
2. Port against the TypeScript edition: same screens, same keys, same data-file formats.
3. Do not copy the master's bugs. Where the port behaves differently on purpose, write it down.
4. Give the folder a README with the same sections as the Rust one: why the port exists, what is ported, what it does better, what was fixed, changelog, setup.
5. Add the edition to the tables above.

The terminal-driven tests in [`fsh-rust/tests/`](fsh-rust/tests/) only press keys and read the screen, so they are a good starting point for checking a new port against the same behaviour.

---

## Repository layout

```
fsh/
├── README.md          this file
├── install.sh         the one-line installer
├── fsh-rust/          Rust edition (active)
├── fsh-typescript/    TypeScript edition (original)
├── fsh-c/             C edition (discontinued)
└── .github/           tests on every push, releases for every v* tag
```

A release is made by raising the version in `fsh-rust/Cargo.toml`, adding its entry to the changelog in `fsh-rust/README.md`, and pushing a tag of the same version (`v3.11.0`). The release workflow runs every test, builds static binaries for x86_64 and aarch64, and publishes them with their checksums and the changelog entry as the release text. Installed copies see it on their next daily check.

---

## License

FSH is licensed under the [Apache License, Version 2.0](LICENSE): you may use, change and share the code, including in your own projects, as long as you keep the license and the [NOTICE](NOTICE) file with it.

The license covers the code, not the name. "FSH", "FK Shell" and the FSH logo belong to Farell Kurniawan / FK Universe. A fork or a modified version must not present itself as FSH or as an official edition of it.
