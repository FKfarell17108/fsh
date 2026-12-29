# Contributing to FSH

Thanks for wanting to help. Bug reports, ideas and pull requests are all welcome. Work happens in the Rust edition, `fsh-rust/`; the TypeScript and C editions are kept for reference only.

## Reporting a bug

Open an issue with:

- `fsh --version` and your system (distribution, WSL or not, terminal)
- what you did, what you expected, and what happened instead
- for a screen that draws wrongly, the terminal size and a screenshot if you can

A security problem goes through a private report instead; see [SECURITY.md](SECURITY.md).

## Building and testing

You need a recent Rust toolchain from [rustup](https://rustup.rs), `git` and Python 3 (for the terminal-driven tests).

```bash
cd fsh-rust
cargo build --release
./target/release/fsh          # try it; nothing is installed

cargo test                    # unit tests
bash tests/smoke.sh           # shell language, builtins, exit codes, fsh update
bash tests/installer.sh       # the one-line installer (../install.sh)
python3 tests/interactive.py  # prompt, line editor, completion
python3 tests/screens.py      # history manager, bookmarks, activity log
python3 tests/browser.py      # file browser, file operations, undo
python3 tests/extras.py       # search, trash, helps, neofetch, update
python3 tests/jobs.py         # Ctrl+C, Ctrl+Z, jobs, fg, bg, kill %N
```

Every suite runs in a throwaway home directory, so your own history, bookmarks and trash are never touched. All of them run on every push and pull request.

## Rules the code follows

- **Few dependencies.** The binary depends on `libc`, `unicode-width` and `serde_json` only. A new crate needs a strong reason; a shell runs with full access to the machine, and every dependency is code that runs with it.
- **Data files keep their format.** `~/.fsh_history`, `~/.fshrc` and the other files listed in the README are shared with the other editions and with older versions. Do not change a format without discussing it first.
- **Nothing slow on the typing path.** Work that can take time (git, scanning `PATH`, the network) runs in the background or is cached.
- **Each behaviour change comes with a test**: a unit test, a smoke check, or a check in one of the terminal-driven suites.
- **Each change is written down** in the changelog of `fsh-rust/README.md`, in plain words a user understands.

## Commits and pull requests

- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org): `feat(browser): bulk rename`, `fix: keep the cursor after paste`, `docs: ...`.
- One change per pull request. Say what it changes for the user and how you tested it.
- By sending a pull request you agree that your contribution is licensed under the [Apache License 2.0](LICENSE), like the rest of the project.
