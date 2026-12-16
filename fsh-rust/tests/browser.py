#!/usr/bin/env python3
"""Drives the file browser (`ls` and `dir`) of fsh-rust through a
pseudo-terminal: listing, hidden files, create, rename, copy/paste, trash,
move, file history with undo, search, browse, preview, sort, bookmarks.

Runs in a throwaway HOME, so real data is untouched.

    cargo build --release && python3 tests/browser.py
"""

import fcntl
import json
import os
import pty
import re
import select
import stat
import struct
import sys
import tempfile
import termios
import time

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "target", "release", "fsh")
CSI = re.compile(r"\x1b\[[0-9;?]*[\x40-\x7e]")
ESC = b"\x1b"
UP, DOWN, RIGHT, LEFT = b"\x1b[A", b"\x1b[B", b"\x1b[C", b"\x1b[D"
HOME_KEY, END_KEY = b"\x1b[H", b"\x1b[F"


def read_available(fd, wait=0.4):
    data = b""
    while True:
        ready, _, _ = select.select([fd], [], [], wait)
        if not ready:
            break
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            break
        if not chunk:
            break
        data += chunk
    return CSI.sub("", data.decode("utf-8", "replace"))


def main():
    home = tempfile.mkdtemp()
    work = os.path.join(home, "work")
    os.makedirs(os.path.join(work, "alpha", "deep"))
    os.makedirs(os.path.join(work, "beta"))
    with open(os.path.join(work, "alpha", "inner.txt"), "w") as f:
        f.write("inside\n")
    with open(os.path.join(work, "notes.txt"), "w") as f:
        f.write("line one\nline two\n")
    with open(os.path.join(work, "zeta.md"), "w") as f:
        f.write("# zeta\n")
    with open(os.path.join(work, ".secret"), "w") as f:
        f.write("hidden\n")

    # A stand-in editor, first in PATH, that records what it was asked to open.
    fake_bin = os.path.join(home, "bin")
    os.mkdir(fake_bin)
    marker = os.path.join(home, "editor-called")
    editor = os.path.join(fake_bin, "nvim")
    with open(editor, "w") as f:
        f.write(f'#!/bin/sh\nprintf "%s\\n" "$PWD" "$@" > "{marker}"\n')
    os.chmod(editor, os.stat(editor).st_mode | stat.S_IXUSR)

    env = dict(os.environ, HOME=home, SHELL="/bin/sh", TERM="xterm-256color")
    env["PATH"] = fake_bin + ":" + env.get("PATH", "/usr/bin:/bin")
    env["FSH_ENV_SYNC"] = "1"  # keep the PATH above; skip the login-shell sync
    env.pop("NO_COLOR", None)

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(BIN, [BIN], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 35, 120, 0, 0))

    failures = []

    def step(name, keys, expect=(), absent=()):
        os.write(fd, keys)
        out = read_available(fd)
        for text in ([expect] if isinstance(expect, str) else expect):
            if text not in out:
                failures.append(f"{name}: expected {text!r} in {out[-700:]!r}")
        for text in ([absent] if isinstance(absent, str) else absent):
            if text in out:
                failures.append(f"{name}: did not expect {text!r} in {out[-700:]!r}")
        return out

    def check(name, ok):
        if not ok:
            failures.append(name)

    def exists(*parts):
        return os.path.lexists(os.path.join(work, *parts))

    read_available(fd, 1.0)

    # --- ls: listing ------------------------------------------------------
    step(
        "ls opens",
        b"ls\r",
        ["Navigate", "alpha/", "beta/", "notes.txt", "zeta.md", "2d", "2f", "1 hidden",
         "[split]", "no git", "New Folder", "New File", "Sort: ", "Type", "items"],
        absent=".secret",
    )
    step("show hidden", b".", [".secret", "Hide Hid"])
    step("hide hidden", b".", "Show Hid", absent=".secret")

    # --- create -----------------------------------------------------------
    step("new folder popup", b"n", "NEW FOLDER:")
    step("new folder", b"gamma\r", "Created folder: gamma/")
    check("gamma was not created", os.path.isdir(os.path.join(work, "gamma")))
    step("new file popup", b"t", "NEW FILE:")
    step("new file", b"new.txt\r", "Created file: new.txt")
    check("new.txt was not created", os.path.isfile(os.path.join(work, "new.txt")))

    # --- rename (cursor is on the new file) --------------------------------
    step("rename popup", b"r", ["RENAME:", "new.txt"])
    step("rename", b"\x7f" * 7 + b"renamed.txt\r", "Renamed: new.txt")
    check("rename did not happen", exists("renamed.txt") and not exists("new.txt"))
    # A name that is taken is refused and nothing is overwritten.
    step("rename clash popup", b"r", "RENAME:")
    step("rename clash", b"\x7f" * 11 + b"notes.txt\r", "'notes.txt' already exists")
    with open(os.path.join(work, "notes.txt")) as f:
        check("rename overwrote an existing file", f.read() == "line one\nline two\n")
    check("renamed.txt vanished after a refused rename", exists("renamed.txt"))

    # --- copy / paste ------------------------------------------------------
    step("copy", b"c", "Cancel C")
    step("paste", b"v", "Copied: 1 item")
    check("copy was not made", exists("renamed (1).txt"))
    step("clear clipboard", ESC, "Quit", absent="Cancel C")

    # --- trash (cursor is on the pasted copy) -------------------------------
    step("trash popup", b"d", "TRASH ITEM?")
    step("trash confirm", b"y", absent="renamed (1).txt")
    check("trashed file is still there", not exists("renamed (1).txt"))
    meta_path = os.path.join(home, ".fsh_trash", ".meta.json")
    try:
        with open(meta_path) as f:
            meta = json.load(f)
    except (OSError, ValueError):
        meta = []
    check(f"trash meta wrong: {meta!r}", len(meta) == 1 and meta[0].get("name") == "renamed (1).txt"
          and meta[0].get("originalPath") == os.path.join(work, "renamed (1).txt") and meta[0].get("isDir") is False)
    if meta:
        check("trashed file is not in the trash dir",
              os.path.exists(os.path.join(home, ".fsh_trash", meta[0]["id"])))

    # --- move --------------------------------------------------------------
    step("move start", END_KEY + b"m", ["Move Here", "zeta.md", "Enter Dir"])
    step("move into alpha", HOME_KEY + b"\r", "inner.txt")
    step("move confirm", b"y", "Moved: zeta.md")
    check("move did not happen", exists("alpha", "zeta.md") and not exists("zeta.md"))
    step("back to work", b"\t", ["beta/", "notes.txt"])

    # --- file history and undo ---------------------------------------------
    step("history opens", b"h", ["File History", "3 ops", "move", "copy", "rename", "Sort: ", "Date newest"])
    step("undo confirm screen", b"u", ["Undo: MOVE", "Move back to:", "Confirm Undo"])
    step("undo", b"y", "2 ops")
    check("undo did not move the file back", exists("zeta.md") and not exists("alpha", "zeta.md"))
    step("history detail", DOWN + b"\r", ["RENAME", "renamed to", "renamed.txt", "Delete Entry"])
    step("history detail back", ESC, "File History")
    step("history closes", ESC, ["Navigate", "zeta.md"])
    try:
        with open(os.path.join(home, ".fsh_fileops.json")) as f:
            ops = json.load(f)
    except (OSError, ValueError):
        ops = []
    check(f"file ops log wrong: {[o.get('kind') for o in ops]!r}",
          [o.get("kind") for o in ops] == ["copy", "rename"])

    # --- search ------------------------------------------------------------
    step("search popup", b"/", "SEARCH:")
    step("search typing", b"inn", "alpha/inner.txt")
    step("search submit", b"\r", ["alpha/inner.txt", "inn"])
    step("search cleared", ESC, ["beta/", "Search"])

    # --- browse and preview modes -------------------------------------------
    step("browse", HOME_KEY + b"o", ["[browse]", "Select Dir", "inner.txt"])
    step("browse into deep", b"\r", "deep/")
    step("browse back", b"\t", "inner.txt")
    step("browse exit", ESC, ["[split]", "Copy"])
    # notes.txt: third file-less entry after alpha, beta, gamma.
    step("preview mode", RIGHT * 3 + b"o", ["[preview]", "line one"])
    step("preview exit", ESC, "[split]")
    step("overlay", b"p", "[overlay]")
    step("split again", b"p", "[split]")

    # --- sort --------------------------------------------------------------
    step("sort picker", b"s", ["Sort by", "Name A>Z", "Hidden last"])
    step("sort pick", LEFT + b"\r", ["Sort: ", "Name Z>A"])

    # --- bookmark (alpha is last in Z>A order) -------------------------------
    step("bookmark file refused", HOME_KEY + b"b", "only directories can be bookmarked")
    step("bookmark", END_KEY + b"b", "Bookmarked: alpha/")
    try:
        with open(os.path.join(home, ".fsh_bookmarks.json")) as f:
            bms = json.load(f)
    except (OSError, ValueError):
        bms = []
    check(f"bookmark not saved: {bms!r}", [b.get("fullPath") for b in bms] == [os.path.join(work, "alpha")])
    step("bookmark picker from browser", b"\x02", ["Go to folder", "alpha/"])
    step("bookmark picker cancel", ESC, ["Navigate", "notes.txt"])

    # --- open a file in the editor -------------------------------------------
    out = step("open file", HOME_KEY + RIGHT * 2 + b"\r")
    if "CHOOSE EDITOR" in out:
        out = step("choose editor", b"\r")
    time.sleep(0.3)
    try:
        with open(marker) as f:
            called = f.read().split("\n")
    except OSError:
        called = []
    check(f"editor was not run on notes.txt: {called!r}",
          called[:2] == [work, os.path.join(work, "notes.txt")])

    # --- quitting leaves the shell in the directory that was open -------------
    step("ls again", b"ls\r", "Navigate")
    step("enter alpha", b"\r", "inner.txt")
    step("quit", ESC)
    step("cwd follows", b"pwd\r", os.path.join(work, "alpha") + "\r\n")

    # --- with arguments or a pipe, ls is the system program -------------------
    step("ls with args", b"ls -1\r", "inner.txt\r\n", absent="Navigate")
    step("ls in a pipe", b"ls | cat\r", "inner.txt\r\n", absent="Navigate")

    # --- dir: directories only; a leaf directory ends the browser there -------
    step("dir opens", b"dir\r", ["deep/", "1d", "New Folder"], absent=["New File", "inner.txt  "])
    step("dir enters leaf", b"\r")
    step("dir cwd", b"pwd\r", os.path.join(work, "alpha", "deep") + "\r\n")
    step("dir without subdirs", b"dir\r", "(no subdirectories)")

    # --- move in dir mode shows the confirm bar and survives a leaf dir -------
    step("dir at work", b"cd ../..\r")
    step("dir opens again", b"dir\r", ["alpha/", "beta/", "gamma/"])
    step("dir move start", END_KEY + b"m", ["Move Here", "gamma/"])
    step("dir move into beta", HOME_KEY + RIGHT + b"\r", ["(no subdirectories)", "Move Here"])
    step("dir move confirm", b"y", "Moved: gamma/")
    check("dir move did not happen", exists("beta", "gamma") and not exists("gamma"))
    step("dir quit", b"\x03")

    # --- archives: Z packs, E unpacks, the preview lists ---------------------
    step("archive folder",
         f"cd {work}; mkdir arc; cd arc; mkdir docs; echo alpha > docs/a.txt; echo beta > b.txt\r".encode())
    step("ls for archives", b"ls\r", ["docs/", "b.txt", "[Z] Zip"], absent="[E] Extract")
    step("zip asks for a name", HOME_KEY + b"z", ["ARCHIVE AS:", "docs.zip", ".tar.gz"])
    step("zip made", b"\r", ["Archived: 1 item", "docs.zip", "docs/a.txt"])
    check("docs.zip was not made", exists("arc", "docs.zip"))
    # Once the status message has gone the key hints are back, now with
    # Extract because the cursor is on an archive.
    time.sleep(2.3)
    step("extract is offered on an archive", b"", "[E] Extract")
    step("extract", b"e", ["Extracted: docs.zip", "docs (1)/"])
    check("docs.zip was not unpacked beside the folder",
          exists("arc", "docs (1)", "a.txt") and exists("arc", "docs", "a.txt"))
    step("zip cancelled", b"z" + ESC, "Navigate")
    check("a cancelled zip made a file", not exists("arc", "docs (1).zip") and not exists("arc", "docs (2).zip"))
    step("zip everything as tar.gz", b"az" + b"\x7f" * 30 + b"all.tar.gz\r", ["Archived: 4 items", "all.tar.gz"])
    check("all.tar.gz was not made", exists("arc", "all.tar.gz"))
    step("extract the tar.gz", b"e", ["Extracted: all.tar.gz", "all/"])
    check("all.tar.gz was not unpacked", exists("arc", "all", "b.txt") and exists("arc", "all", "docs", "a.txt"))
    step("extract on a folder", HOME_KEY + b"e", "not an archive")
    step("zip with a wrong ending", HOME_KEY + b"z" + b"\x7f" * 30 + b"plain.txt\r", "not an archive name")
    check("a wrong ending made a file", not exists("arc", "plain.txt"))
    step("archives quit", b"\x03")
    check("unpacking left a work folder behind",
          not any(n.startswith(".fsh-extract") for n in os.listdir(os.path.join(work, "arc"))))

    os.write(fd, b"\x04")
    time.sleep(0.3)

    try:
        with open(os.path.join(home, ".fsh_general_history.json")) as f:
            kinds = {e["kind"] for e in json.load(f)}
    except (OSError, ValueError):
        kinds = set()
    for kind in ("copy", "move", "rename", "trash", "archive", "extract"):
        check(f"no {kind!r} event in the activity log", kind in kinds)

    if failures:
        print(f"browser: {len(failures)} FAILED")
        for failure in failures:
            print("  -", failure)
        sys.exit(1)
    print("browser: all passed")


if __name__ == "__main__":
    main()
