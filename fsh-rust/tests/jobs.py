#!/usr/bin/env python3
"""Drives job control of fsh-rust through a pseudo-terminal: Ctrl+C, Ctrl+Z,
`jobs`, `fg`, `bg`, `kill %N`, background jobs, and a program that reads the
terminal.

Runs in a throwaway HOME, so real data is untouched.

    cargo build --release && python3 tests/jobs.py
"""

import fcntl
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
CTRL_C, CTRL_D, CTRL_Z = b"\x03", b"\x04", b"\x1a"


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


def main():
    home = tempfile.mkdtemp()
    work = os.path.join(home, "work")
    os.makedirs(work)
    for name in ("a.md", "b.md", "c.txt"):
        open(os.path.join(work, name), "w").close()

    env = dict(os.environ, HOME=home, SHELL="/bin/sh", TERM="xterm-256color")
    env["FSH_ENV_SYNC"] = "1"
    env.pop("NO_COLOR", None)
    env["FSH_UPDATE"] = "off"  # no update check over the network

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(BIN, [BIN], env)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 35, 120, 0, 0))

    failures = []

    def step(name, keys, expect=(), absent=(), wait=0.5):
        os.write(fd, keys)
        out = read_available(fd, wait)
        for text in ([expect] if isinstance(expect, str) else expect):
            if text not in out:
                failures.append(f"{name}: expected {text!r} in {out[-500:]!r}")
        for text in ([absent] if isinstance(absent, str) else absent):
            if text in out:
                failures.append(f"{name}: did not expect {text!r} in {out[-500:]!r}")
        return out

    def running(pattern):
        """Number of processes whose command line matches, in this test's HOME."""
        count = 0
        for entry in os.listdir("/proc"):
            if not entry.isdigit():
                continue
            try:
                with open(f"/proc/{entry}/cmdline", "rb") as f:
                    cmd = f.read().replace(b"\0", b" ").decode("utf-8", "replace").strip()
                with open(f"/proc/{entry}/environ", "rb") as f:
                    mine = f"HOME={home}".encode() in f.read()
            except OSError:
                continue
            if mine and cmd == pattern:
                count += 1
        return count

    read_available(fd, 1.0)
    step("wildcard at the prompt", b"echo *.md\r", "a.md b.md")

    # --- Ctrl+C ---------------------------------------------------------
    step("start sleep", b"sleep 31\r")
    step("ctrl+c ends it", CTRL_C, "work > ")
    step("status after ctrl+c", b"echo rc=$?\r", "rc=130")
    if running("sleep 31"):
        failures.append("sleep 31 survived Ctrl+C")

    # --- Ctrl+Z, jobs, bg, fg --------------------------------------------
    step("start sleep 32", b"sleep 32\r")
    step("ctrl+z stops it", CTRL_Z, ["[1]+  Stopped", "sleep 32", "work > "])
    step("status after ctrl+z", b"echo rc=$?\r", "rc=148")
    step("jobs lists it", b"jobs\r", ["[1]+  Stopped", "sleep 32"])
    step("bg continues it", b"bg\r", "[1]+ sleep 32 &")
    step("jobs shows running", b"jobs\r", ["[1]+  Running", "sleep 32 &"])
    step("fg brings it back", b"fg\r", "sleep 32", absent="Stopped")
    step("ctrl+z again", CTRL_Z, ["[1]+  Stopped", "work > "])
    step("fg by number", b"fg %1\r", "sleep 32", absent="Stopped")
    step("ctrl+c ends the resumed job", CTRL_C, "work > ")
    step("no jobs left", b"jobs\r", absent=["Stopped", "Running"])
    if running("sleep 32"):
        failures.append("sleep 32 survived")

    # --- a pipeline as one job ---------------------------------------------
    step("start pipeline", b"sleep 33 | sleep 34\r")
    step("ctrl+z stops both", CTRL_Z, ["Stopped", "sleep 33 | sleep 34"])
    step("fg the pipeline", b"fg\r", "sleep 33 | sleep 34", absent="Stopped")
    step("ctrl+c ends both", CTRL_C, "work > ")
    if running("sleep 33") or running("sleep 34"):
        failures.append("the pipeline survived Ctrl+C")

    # --- background jobs ----------------------------------------------------
    step("background job", b"sleep 35 &\r", "[1] ")
    step("second background job", b"sleep 36 &\r", "[2] ")
    step("both listed", b"jobs\r", ["[1]-  Running", "[2]+  Running"])
    step("kill by job number", b"kill %1\r")
    step("reported at the next prompt", b"\r", ["[1]+  Terminated", "sleep 35"], wait=0.8)
    step("kill -9 the other", b"kill -9 %2\r")
    step("reported as killed", b"\r", ["[2]+  Killed", "sleep 36"], wait=0.8)
    step("missing job", b"fg %7\r", "no such job")
    step("quick background job", b"true &\r", "[1] ")
    step("done is reported", b"\r", ["[1]+  Done", "true"], wait=0.8)
    step("no current job", b"fg\r", "no current job")

    # --- wait ---------------------------------------------------------------
    step("job to wait for", b"sleep 1.2 &\r", "[1] ")
    out = step("wait returns when it ends", b"wait; echo waited=$?\r", "waited=0", wait=2.5)
    step("nothing left after wait", b"jobs\r", absent=["Running", "Done"])
    step("status of the waited job", b"sh -c 'sleep 1.5; exit 4' &\r", "[1] ")
    step("wait gives its status", b"wait %1; echo waited=$?\r", "waited=4", wait=2.5)
    step("long job to wait for", b"sleep 37 &\r", "[1] ")
    step("wait blocks", b"wait; echo wait-over\r", absent="\nwait-over", wait=0.8)
    step("ctrl+c ends the wait only", CTRL_C, ["\nwait-over", "work > "])
    step("the job is still running", b"jobs\r", ["[1]+  Running", "sleep 37"])
    step("kill it", b"kill %1\r")
    step("it is reported", b"\r", ["[1]+  Terminated", "sleep 37"], wait=0.8)
    # `command ls` is the system program, not the file browser.
    step("command ls", b"command ls\r", ["a.md", "c.txt", "work > "])

    # --- a program that reads the terminal ----------------------------------
    step("cat owns the terminal", b"cat\r")
    out = step("cat echoes a line", b"hello-cat\r", "hello-cat")
    if out.count("hello-cat") < 2 or "Stopped" in out:
        failures.append(f"cat did not read the terminal: {out[-300:]!r}")
    step("ctrl+d ends cat", CTRL_D, "work > ")

    # --- stderr and substitution at the prompt -------------------------------
    step("stderr redirect", b"ls /nonexistent-zz 2>/dev/null; echo rc=$?\r", "rc=2", absent="No such file")
    step("substitution", b"echo here=$(pwd)\r", "here=" + work)
    step("export", b"export ZED=9; echo z=$ZED\r", "z=9")
    step("builtin in a pipeline", b"export | grep ^export.ZED\r", 'export ZED="9"')
    step("cd dash", b"cd /tmp; cd -\r", work)
    step("still alive", b"echo still-here\r", "still-here")

    os.write(fd, CTRL_D)
    time.sleep(0.3)

    if failures:
        print(f"jobs: {len(failures)} FAILED")
        for failure in failures:
            print("  -", failure)
        sys.exit(1)
    print("jobs: all passed")


if __name__ == "__main__":
    main()
