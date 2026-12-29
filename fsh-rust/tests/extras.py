#!/usr/bin/env python3
"""Drives `helps`, `neofetch`, `search` (and Ctrl+R) and `trash` of fsh-rust
through a pseudo-terminal.

Runs in a throwaway HOME, so real data is untouched.

    cargo build --release && python3 tests/extras.py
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
DOWN = b"\x1b[B"


def read_available(fd, wait=0.5):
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


def spawn(work, env):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(BIN, [BIN], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 35, 120, 0, 0))
    return fd


def main():
    home = tempfile.mkdtemp()
    work = os.path.join(home, "work")
    os.makedirs(os.path.join(work, "alphadir"))
    files = {
        ("alphadir", "inner.txt"): "inside\n",
        ("notes.txt",): "line one\nline two\n",
        ("oldfile.txt",): "old contents\n",
        ("junkfile.txt",): "junk\n",
        ("it's odd.txt",): "odd\n",
    }
    for parts, text in files.items():
        with open(os.path.join(work, *parts), "w") as f:
            f.write(text)

    fake_bin = os.path.join(home, "bin")
    os.mkdir(fake_bin)
    editor = os.path.join(fake_bin, "nvim")
    with open(editor, "w") as f:
        f.write("#!/bin/sh\nexit 0\n")
    os.chmod(editor, os.stat(editor).st_mode | stat.S_IXUSR)

    env = dict(os.environ, HOME=home, SHELL="/bin/sh", TERM="xterm-256color")
    env["PATH"] = fake_bin + ":" + env.get("PATH", "/usr/bin:/bin")
    env["FSH_ENV_SYNC"] = "1"
    env.pop("NO_COLOR", None)
    # The daily update check reads a file here instead of asking GitHub.
    release_file = os.path.join(home, "latest.json")
    env["FSH_UPDATE_API"] = "file://" + release_file
    env.pop("FSH_UPDATE", None)

    fd = spawn(work, env)
    failures = []

    def step(name, keys, expect=(), absent=(), wait=0.5):
        os.write(fd, keys)
        out = read_available(fd, wait)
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

    def trash_meta():
        try:
            with open(os.path.join(home, ".fsh_trash", ".meta.json")) as f:
                return json.load(f)
        except (OSError, ValueError):
            return []

    first = read_available(fd, 1.0)
    check("neofetch shown at startup while off", "Kernel" not in first)
    step("plain command", b"echo marker-one\r", "marker-one")

    # --- neofetch ---------------------------------------------------------
    step("neofetch usage", b"neofetch\r", ["Neofetch Manager", "usage: neofetch <command>", "preview"])
    step("neofetch preview", b"neofetch preview\r", ["OS", "Kernel", "Shell", "fsh v", "@"])
    step("neofetch on", b"neofetch on\r", "status: neofetch on")
    try:
        with open(os.path.join(home, ".fsh_neofetch")) as f:
            state = f.read().strip()
    except OSError:
        state = None
    check(f"neofetch state file is {state!r}", state == "on")

    # --- helps ------------------------------------------------------------
    step("helps opens", b"helps\r", ["FSH Help", "shortcuts"])
    step("helps scrolls", DOWN * 40, "FSH Help")
    step("helps closes", b"q", "work > ")

    # --- trash, empty -----------------------------------------------------
    step("empty trash", b"trash\r", "(trash is empty)")

    # --- search -----------------------------------------------------------
    step("ctrl+r opens search", b"\x12", ["search", "Command history", "echo marker-one", "Navigate"])
    step("search history", b"marker", ["Command history", "echo marker-one"], absent="neofetch preview")
    step("history result goes to the prompt", b"\r", "echo marker-one")
    step("and runs", b"\r", "marker-one")

    step("search builtin opens", b"search\r", "search")
    step("search file", b"oldfile", ["Files", "oldfile.txt"], wait=1.0)
    step("file panel", b"\r", ["Open Editor", "old contents", "size", "modified", "txt"])
    step("file delete asks", b"d", ["Move to Trash?", "oldfile.txt"])
    step("file delete refused", b"n", "Open Editor")
    step("file delete asks again", b"d", "Move to Trash?")
    step("file delete confirmed", b"y", "search", absent="Error")
    check("oldfile still there after trashing", not exists("oldfile.txt"))
    check("oldfile not in trash meta", [e["name"] for e in trash_meta()] == ["oldfile.txt"])
    step("search closes", ESC, "work > ")

    step("search again", b"\x12", "search")
    step("search dir", b"alphadir", ["Directories", "alphadir/"], wait=1.0)
    step("dir panel", b"\r", ["cd into", "inner.txt"])
    step("dir back", ESC, "Directories")
    step("dir panel again", b"\r", "cd into")
    step("cd into", b"\r", "alphadir")
    step("cwd followed", b"pwd\r", os.path.join("work", "alphadir"))

    step("search for editor", b"\x12", "search")
    step("find odd file", b"odd", ["Files", "it's odd.txt"], wait=1.0)
    out = step("odd file panel", b"\r", ["Open Editor", "odd"])
    out = step("open editor", b"\r")
    if "Choose an editor" in out:
        out = step("pick editor", b"\r")
    check(f"quoted editor command not on prompt: {out[-300:]!r}", "/work/it's odd.txt\"" in out)
    step("editor command runs", b"\r", absent=["not found", "No such file"])
    step("cwd is the file's directory", b"pwd\r", "/work\r")

    # A folder that was visited is offered before anything is typed, and is
    # listed once when it is searched for.
    step("visited folders are offered", b"\x12", ["Folders you visit", "alphadir/"])
    step("visited folder found", b"alphad", ["Folders you visit", "alphadir/"], absent="Directories", wait=1.0)
    step("visited folder panel", b"\r", ["cd into", "inner.txt"])
    step("visited folder panel closed", ESC, "Folders you visit")
    step("search left", ESC, "work > ")

    step("search no results", b"\x12zzqqxxyy", "(no results)", wait=1.0)
    step("search cancel", ESC, "work > ")

    # --- trash ------------------------------------------------------------
    step("trash lists", b"trash\r", ["oldfile.txt", "Restore", "Delete Forever", "Empty Trash"])
    step("trash preview", b"\r", ["old contents", "Back"])
    step("trash preview back", ESC, "Empty Trash")
    step("trash restore", b"r")
    check("oldfile not restored", exists("oldfile.txt"))
    check("trash meta not empty after restore", trash_meta() == [])
    read_available(fd, 0.5)

    step("search junk", b"\x12junkfile", "junkfile.txt", wait=1.0)
    step("junk panel", b"\r", "Open Editor")
    step("junk delete", b"d", "Move to Trash?")
    step("junk confirmed", b"y", "search")
    step("leave search", ESC)
    check("junkfile not trashed", not exists("junkfile.txt"))
    step("trash lists junk", b"trash\r", "junkfile.txt")
    step("delete forever asks", b"x", "DELETE FOREVER?")
    step("delete forever confirmed", b"\r")
    check("trash meta not empty after delete", trash_meta() == [])
    left = [n for n in os.listdir(os.path.join(home, ".fsh_trash")) if n != ".meta.json"]
    check(f"trash dir still holds {left}", left == [])
    check("junkfile came back", not exists("junkfile.txt"))
    read_available(fd, 0.5)
    step("shell still alive", b"echo still-here\r", "still-here")

    os.write(fd, b"\x04")
    time.sleep(0.3)
    os.close(fd)

    # --- neofetch at startup ----------------------------------------------
    fd = spawn(work, env)
    first = read_available(fd, 1.0)
    check(f"neofetch missing at startup: {first[-300:]!r}", "Kernel" in first and "fsh v" in first)
    os.write(fd, b"\x04")
    time.sleep(0.3)
    os.close(fd)

    # --- update notice ----------------------------------------------------
    cache = os.path.join(home, ".cache", "fsh", "update.json")

    def start(extra=None):
        e = dict(env, **(extra or {}))
        fd = spawn(work, e)
        text = read_available(fd, 1.0)
        os.write(fd, b"\x04")
        time.sleep(0.3)
        os.close(fd)
        return text

    def cached():
        try:
            with open(cache) as f:
                return json.load(f)
        except (OSError, ValueError):
            return {}

    # The terminals above already checked (and found no release file), which
    # holds for a day. Without that answer the next terminal asks again.
    check("earlier terminals checked once", os.path.exists(cache) and not cached().get("version"))
    os.remove(cache)
    with open(release_file, "w") as f:
        json.dump({"tag_name": "v99.0.0", "name": "fsh v99.0.0 - Big One",
                   "body": "- first thing\n- second thing\n- third\n- fourth\n\n---\n\ninstall line"}, f)
    first = start()
    check(f"update notice before any check: {first[-300:]!r}", "is available" not in first)
    for _ in range(20):
        if cached().get("version"):
            break
        time.sleep(0.2)
    check(f"background check wrote {cached()!r}", cached().get("version") == "99.0.0")

    # The next terminal tells about it, with the first lines of the changes.
    first = start()
    for text in ["fsh v99.0.0 is available", "Big One", "- first thing", "- third", "and 1 more", "fsh update"]:
        check(f"update notice missing {text!r}: {first[-500:]!r}", text in first)
    check("update notice shows the install lines", "install line" not in first)

    first = start({"FSH_UPDATE": "off"})
    check(f"update notice while FSH_UPDATE=off: {first[-300:]!r}", "is available" not in first)

    # A checked release that is not newer says nothing; a fresh cache is not
    # checked again.
    with open(cache, "w") as f:
        json.dump({"checked": int(time.time() * 1000), "version": "0.0.1", "title": "Old", "notes": "- x"}, f)
    first = start()
    check(f"update notice for an older release: {first[-300:]!r}", "is available" not in first)
    time.sleep(0.5)
    check("fresh cache was checked again", cached().get("version") == "0.0.1")

    if failures:
        print(f"extras: {len(failures)} FAILED")
        for failure in failures:
            print("  -", failure)
        sys.exit(1)
    print("extras: all passed")


if __name__ == "__main__":
    main()
