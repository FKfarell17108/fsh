# Security

FSH is a shell: it runs every command you type, with your permissions. A bug in it can matter more than a bug in an ordinary program, so security reports are welcome and taken seriously.

## Supported versions

Only the latest release of the Rust edition (`fsh-rust/`) receives fixes. The TypeScript and C editions are kept for reference and are not maintained.

## Reporting a vulnerability

Please do **not** open a public issue for a security problem.

Report it privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Include:

- the FSH version (`fsh --version`) and the system (distribution, WSL or not)
- what an attacker can do, and what they need first (a crafted file name, a file in a folder you open, a line you paste, ...)
- the steps to reproduce it

You will get an answer within a week. Once a fix is released, the report can be made public, with credit if you want it.

## What counts

Examples of what is in scope:

- a file name, file content, archive or git repository that makes FSH run a command or write a file the user did not ask for
- the file browser, trash, undo or restore deleting or replacing a file it should not touch
- `fsh update` or the installer accepting a binary that does not match the published checksum
- history, the activity log or the clipboard keeping a line that was typed with a leading space

Out of scope: what a command you typed yourself does, and problems in programs FSH starts (`git`, editors, `curl`).
