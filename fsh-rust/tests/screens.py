#!/usr/bin/env python3
"""Drives the full-screen views of fsh-rust through a pseudo-terminal:
history manager, bookmark picker, activity (general history) viewer.

Runs in a throwaway HOME, so real data is untouched.

    cargo build --release && python3 tests/screens.py
"""

import fcntl
import json
import os
import pty
import re
import select
import struct
import sys
import tempfile
import termios
import time

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "target", "release", "fsh")
CSI = re.compile(r"\x1b\[[0-9;?]*[\x40-\x7e]")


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
    target_dir = os.path.join(home, "bookmarked_place")
    os.mkdir(target_dir)
    now_ms = int(time.time() * 1000)

    with open(os.path.join(home, ".fsh_history"), "w") as f:
        f.write(f"1|echo ancient\n{now_ms - 5000}|echo fresh-one\n{now_ms - 4000}|echo fresh-two\n")
    with open(os.path.join(home, ".fsh_bookmarks.json"), "w") as f:
        json.dump(
            [{"id": "abc1234", "name": "bookmarked_place", "fullPath": target_dir, "addedAt": now_ms}],
            f,
            indent=2,
        )
    with open(os.path.join(home, ".fsh_general_history.json"), "w") as f:
        json.dump(
            [
                {"id": "e1", "kind": "rename", "label": "old.txt", "detail": "old.txt  →  new.txt", "ts": now_ms},
                {"id": "e2", "kind": "command", "label": "echo fresh-one", "detail": "", "ts": now_ms},
                {"id": "e3", "kind": "command", "label": "echo gone-from-history", "detail": "", "ts": now_ms},
            ],
            f,
            indent=2,
        )

    env = dict(os.environ, HOME=home, SHELL="/bin/sh", TERM="xterm-256color")
    env.pop("NO_COLOR", None)
    env["FSH_UPDATE"] = "off"  # no update check over the network

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(home)
        os.execve(BIN, [BIN], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))

    failures = []

    def step(name, keys, expect=(), absent=()):
        os.write(fd, keys)
        out = read_available(fd)
        for text in ([expect] if isinstance(expect, str) else expect):
            if text not in out:
                failures.append(f"{name}: expected {text!r} in {out[-600:]!r}")
        for text in ([absent] if isinstance(absent, str) else absent):
            if text in out:
                failures.append(f"{name}: did not expect {text!r} in {out[-600:]!r}")

    read_available(fd, 1.0)

    # --- History manager: Tab on an empty prompt -------------------------
    step("history opens", b"\t", ["Navigate", "Last hour", "Older", "echo fresh-two", "History  3 commands"])
    # Down to the first entry (row 0 is the bucket header), Enter uses it.
    step("history pick", b"\x1b[B\r", "echo fresh-two")
    step("history picked runs", b"\r", "\r\nfresh-two\r\n")

    # Delete one command: cursor on first entry, x, confirm with y.
    step("history reopen", b"\t", "Last hour")
    step("history delete popup", b"\x1b[Bx", "DELETE COMMAND?")
    step("history delete confirm", b"y", "History  2 commands")
    step("history close", b"\x1b")
    with open(os.path.join(home, ".fsh_history")) as f:
        saved = f.read()
    if "echo fresh-two" in saved:
        failures.append("deleted command is still in the history file")
    if "echo fresh-one" not in saved or "echo ancient" not in saved:
        failures.append(f"history file lost other commands: {saved!r}")

    # Selection: Space selects, Esc deselects first and closes on the second press.
    step("history select", b"\t\x1b[B ", "1 sel")
    step("history deselect", b"\x1b", "Close", absent="1 sel")
    step("history close again", b"\x1b")

    # --- Bookmark picker: Ctrl+B -----------------------------------------
    step("bookmarks open", b"\x02", ["Go to folder", "bookmarked_place/", "Bookmarks  1 folder"])
    step("bookmarks go", b"\r", "fsh/bookmarked_place")
    step("bookmarks cwd", b"pwd\r", target_dir)

    # The line being typed survives opening and cancelling the picker.
    step("bookmarks keeps line", b"echo kept\x02\x1b", "echo kept")
    step("bookmarks kept line runs", b"\r", "\r\nkept\r\n")

    # Remove the bookmark with x.
    step("bookmarks remove", b"\x02x", "Bookmarks  (empty)")
    step("bookmarks close", b"\x1b")
    with open(os.path.join(home, ".fsh_bookmarks.json")) as f:
        if json.load(f) != []:
            failures.append("bookmark was not removed from the file")

    # --- Activity viewer: Ctrl+H -----------------------------------------
    step(
        "activity opens",
        b"\x08",
        ["Commands", "File & Folder Mutations", "Trash Operations", "no trash activity yet", "rename old.txt"],
        absent="gone-from-history",
    )
    # The last two rows are the Trash header and its "empty" line; the rename
    # entry sits just above them.
    step("activity detail", b"\x1b[B" * 20 + b"\x1b[A\x1b[A\r", ["what", "old.txt  →  new.txt", "id: e1"])
    step("activity detail back", b"\x1b", "Activity")
    # Enter on the Commands header opens the editor; Enter there puts the
    # newest command on the prompt.
    step("activity category", b"\x1b[A" * 30 + b"\r", ["Use", "Commands  3"])
    step("activity use", b"\r", "echo kept")
    step("activity use runs", b"\r", "\r\nkept\r\n")

    # `history` builtin opens the same viewer.
    step("history builtin", b"history\r", "File & Folder Mutations")
    # Delete the rename event through the category editor.
    step("activity to mutations", b"\x1b[A" * 30 + b"\x1b[B" * 8, "Activity")
    with open(os.path.join(home, ".fsh_general_history.json")) as f:
        before = json.load(f)
    step("activity close", b"\x1b")

    os.write(fd, b"\x04")
    time.sleep(0.3)

    kinds = [e["kind"] for e in before]
    if "rename" not in kinds:
        failures.append("rename event disappeared from the activity log")
    labels = [e["label"] for e in before if e["kind"] == "command"]
    if "echo gone-from-history" in labels:
        failures.append("stale command event was not pruned")
    if "pwd" not in labels:
        failures.append(f"commands run at the prompt were not logged: {labels!r}")

    for f in failures:
        print("FAIL", f)
    print(f"screen checks: {'all passed' if not failures else str(len(failures)) + ' failed'}")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
