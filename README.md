# FSH (FK Shell)

> A custom Unix shell with a built-in TUI: file browser, fuzzy search, trash, history manager, bookmarks and more. Built for FK Universe.

FSH replaces bash/zsh as the everyday shell. On top of the usual shell features (pipes, redirection, `&&` / `||` / `;`, background jobs, variables, aliases) it ships a set of full-screen tools that open straight from the prompt, so common file work does not need a separate file manager.

This repository holds every implementation of FSH. They are the same shell, with the same screens, keys and data files, written in different languages.

---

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
| What gets installed | `dist/` + `node_modules/` | One binary | One binary (about 1.4 MB) |
| Source size | about 8,800 lines | about 16,300 lines | about 12,200 lines |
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
| Prompt | Git branch and status, syntax colouring while typing, Tab completion with a picker |
| `helps` | Every key of every screen on one page |
| `neofetch` | Startup banner with the FSH logo |

The full description of each feature, with every key, is in the [TypeScript README](fsh-typescript/README.md#features). It applies to the Rust edition as well, except for the differences the Rust README lists.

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

## Quick start (Rust edition)

```bash
git clone git@github.com:FKfarell17108/fsh.git
cd fsh/fsh-rust
cargo build --release
./target/release/fsh
```

Making it the login shell is described in the [Rust README](fsh-rust/README.md#setup).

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
├── fsh-rust/          Rust edition (active)
├── fsh-typescript/    TypeScript edition (original)
└── fsh-c/             C edition (discontinued)
```

---

## License

FSH is licensed under the [Apache License, Version 2.0](LICENSE): you may use, change and share the code, including in your own projects, as long as you keep the license and the [NOTICE](NOTICE) file with it.

The license covers the code, not the name. "FSH", "FK Shell" and the FSH logo belong to Farell Kurniawan / FK Universe. A fork or a modified version must not present itself as FSH or as an official edition of it.
