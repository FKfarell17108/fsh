#!/usr/bin/env python3
"""Drives fsh-rust through a pseudo-terminal to check the line editor.

Runs in a throwaway HOME, so the real history and config are untouched.

    cargo build --release && python3 tests/interactive.py
"""

import os
import pty
import select
import shutil
import subprocess
import sys
import tempfile
import time

BIN = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "target", "release", "fsh")


def read_available(fd, wait=0.4):
    """Returns everything the shell prints until it stays quiet for `wait` seconds."""
    data = b""
    while True:
        ready, _, _ = select.select([fd], [], [], wait)
        if not ready:
            return data.decode("utf-8", "replace")
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            return data.decode("utf-8", "replace")
        if not chunk:
            return data.decode("utf-8", "replace")
        data += chunk


def main():
    home = tempfile.mkdtemp()
    with open(os.path.join(home, ".fsh_history"), "w") as f:
        f.write("1|echo old-one\n2|echo old-two\n")
    os.mkdir(os.path.join(home, "alpha_dir"))
    os.makedirs(os.path.join(home, "proj", "deep-target"))
    os.makedirs(os.path.join(home, "other", "place"))
    open(os.path.join(home, "alpha_file.txt"), "w").close()
    open(os.path.join(home, "beta.txt"), "w").close()
    open(os.path.join(home, "sp ace (1).txt"), "w").close()

    env = dict(os.environ, HOME=home, SHELL="/bin/sh", TERM="xterm-256color")
    env.pop("NO_COLOR", None)
    env["FSH_UPDATE"] = "off"  # no update check over the network
    # A fixed name, so the folder reported to the terminal is known.
    env["WSL_DISTRO_NAME"] = "TestDistro"
    env.pop("FSH_NO_MARKS", None)
    env["FSHT_UNIQUE_VAR"] = "var-value"

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(home)
        os.execve(BIN, [BIN], env)

    failures = []

    def step(name, keys, expect, absent=None):
        os.write(fd, keys)
        out = read_available(fd)
        if expect not in out:
            failures.append(f"{name}: expected {expect!r} in {out!r}")
        if absent is not None and absent in out:
            failures.append(f"{name}: did not expect {absent!r} in {out!r}")

    def new_prompt(name, keys, expect, absent=None):
        """Like step, but looks only at the prompt drawn after the command."""
        os.write(fd, keys)
        out = read_available(fd).rsplit("\r\x1b[J", 1)[-1]
        if expect not in out:
            failures.append(f"{name}: expected {expect!r} in {out!r}")
        if absent is not None and absent in out:
            failures.append(f"{name}: did not expect {absent!r} in {out!r}")

    first = read_available(fd, 1.0)  # banner and first prompt
    # The prompt is marked for the terminal, and the folder is reported the
    # way Windows names it.
    win_home = "\\\\wsl.localhost\\TestDistro" + os.path.realpath(home).replace("/", "\\")
    for name, text in [
        ("prompt start mark", "\x1b]133;A\x07"),
        ("prompt end mark", "\x1b]133;B\x07"),
        ("folder reported", "\x1b]9;9;" + win_home + "\x1b\\"),
    ]:
        if text not in first:
            failures.append(f"{name}: expected {text!r} in {first!r}")
    if "\x1b]133;D" in first:
        failures.append("a command end was marked before any command ran")

    # A command is marked where its output starts and where it ended.
    step("output start mark", b"echo marked\r", "\x1b]133;C\x07\r\r\nmarked\r\n")
    step("command end status", b"false\r", "\x1b]133;D;1\x07")
    step("command end mark", b"true\r", "\x1b]133;D;0\x07")
    step("empty line is not a command", b"\r", "\x1b]133;A\x07", absent="\x1b]133;D")
    step("folder follows cd", b"cd alpha_dir\r", "\x1b]9;9;" + win_home + "\\alpha_dir\x1b\\")
    step("and back", b"cd ..\r", "\x1b]9;9;" + win_home + "\x1b\\")
    # Typing, cursor movement and insertion in the middle of the line.
    step("insert in middle", b"echo ac\x1b[Db\r", "\r\nabc\r\n")
    # Ctrl+A / Ctrl+E.
    step("home and end", b"cho hi\x01e\x05!\r", "\r\nhi!\r\n")
    # Ctrl+W deletes the previous word, Ctrl+U the whole line before the cursor.
    step("kill word", b"echo keep drop\x17\r", "\r\nkeep\r\n")
    step("kill to start", b"garbage\x15echo clean\r", "\r\nclean\r\n")
    # Ctrl+K deletes to the end of the line.
    step("kill to end", b"echo one two\x1b[D\x1b[D\x1b[D\x1b[D\x0b\r", "\r\none\r\n")
    # Unknown escape sequences must not leak into the line (Ctrl+Right, PgUp).
    step("no escape leak", b"echo x\x1b[5~\x1b[1;5C\x1b[1;5Dy\r", "\r\nyx\r\n", absent="~")
    # Alt+B moves back a word.
    step("alt-b", b"echo two\x1bbone-\r", "\r\none-two\r\n")
    # UTF-8: Backspace removes a whole character.
    step("utf8 backspace", "echo é€x\x7f\x7f!\r".encode(), "\r\né!\r\n")
    # History: Up twice from an empty line recalls older entries from the file.
    step("history file", b"\x1b[A" * 20 + b"\r", "\r\nold-one\r\n")
    # Ctrl+C abandons the line; the next command still works.
    step("ctrl-c", b"echo never\x03echo still-here\r", "\r\nstill-here\r\n", absent="\r\nnever\r\n")
    # Tab: single match completes; shared prefix is filled in.
    step("tab single", b"cat be\t\r", "beta.txt")
    step("tab prefix", b"echo al\t-\r", "\r\nalpha_-\r\n")
    # Tab with several matches opens the picker, directories first; Enter
    # takes the highlighted one back to the prompt.
    step("tab picker opens", b"echo alpha_\t", "alpha_file.txt")
    step("tab picker select", b"\r", "alpha_dir/")
    step("tab picker result", b"\r", "\r\nalpha_dir/\r\n")
    # Esc in the picker keeps the line as it was.
    step("tab picker cancel", b"echo alpha_\t\x1b", "alpha_")
    step("tab picker cancel result", b"x\r", "\r\nalpha_x\r\n")
    # Tab on the first word completes builtins.
    step("tab command", b"unal\t x\r", "fsh: unalias: x: not found")
    # Ctrl+D on a non-empty line deletes forward instead of exiting.
    step("ctrl-d delete", b"echo abX\x1b[D\x04\r", "\r\nab\r\n")
    # Tab escapes spaces and other special characters in a file name.
    step("tab escapes", b"echo sp\t\r", "\r\nsp ace (1).txt\r\n")
    # A word typed with a backslash or a quote is completed too.
    step("tab escaped word", b"echo sp\\ a\t\r", "\r\nsp ace (1).txt\r\n")
    step("tab quoted word", b'echo "sp a\t\r', "\r\nsp ace (1).txt\r\n")
    # After an operator the word is a command name again.
    step("tab after operator", b"true && unal\t zz\r", "fsh: unalias: zz: not found")
    # An alias works after an operator, not only as the first word.
    step("alias after operator", b"alias hey='echo HEY'\rtrue && hey you\r", "HEY you\r\n")
    # Pasted lines are put on the prompt and run only on Enter.
    step("paste waits", b"\x1b[200~echo p1\necho p2\n\x1b[201~", "p2", absent="\np1\r\n")
    step("paste runs on enter", b"\r", "\r\np1\r\np2\r\n")
    # A line that cannot be parsed is reported, and nothing runs.
    step("syntax error", b"echo ok; echo 'open\r", "fsh: syntax error: missing closing '", absent="\r\nok\r\n")
    # Suggestion: the rest of the newest matching command is shown in grey
    # after the cursor; Right takes all of it, Alt+F one word.
    step("suggestion setup", b"echo sugg-alpha one\recho sugg-beta two\r", "\r\nsugg-beta two\r\n")
    step("suggestion shown", b"echo sugg-a", "\x1b[90mlpha one")
    step("suggestion accepted", b"\x1b[C\r", "\r\nsugg-alpha one\r\n")
    step("suggestion one word", b"echo sugg-b\x1bf\r", "\r\nsugg-beta\r\n", absent="\r\nsugg-beta two\r\n")
    # A command that does not exist is kept in the history (Up finds it) but
    # is never suggested.
    step("mistyped command", b"zzsugg-typo one\r", "command not found")
    step("mistyped command not suggested", b"zzsugg", "zzsugg", absent="\x1b[90m-typo one")
    step("mistyped command still in history", b"\x1b[A\x15echo typo-ok\r", "zzsugg-typo\x1b")
    # Enter runs what was typed, never the grey text.
    step("suggestion not run", b"echo sugg-al\r", "\r\nsugg-al\r\n", absent="\r\nsugg-alpha one\r\n")
    # Up only walks through commands that start with what is typed.
    step("up with a start", b"echo sugg-alp\x1b[A\r", "\r\nsugg-alpha one\r\n")
    step("up twice with a start", b"echo sugg-b\x1b[A\x1b[A\r", "\r\nsugg-beta two\r\n")
    # Down walks back and ends at the text that was typed.
    step("down returns to typed", b"echo sugg-b\x1b[A\x1b[A\x1b[B\x1b[B!\r", "\r\nsugg-b!\r\n")
    # A command typed with a space in front runs but is not saved.
    step("space keeps it out of history", b" echo hidden-cmd\r", "\r\nhidden-cmd\r\n")
    # Ctrl+Y puts back what Ctrl+W, Ctrl+U or Ctrl+K removed.
    step("yank after kill word", b"echo gone\x17kept \x19\r", "\r\nkept gone\r\n")
    step("yank after kill to start", b"tail\x15echo head-\x19\r", "\r\nhead-tail\r\n")
    step("yank on a later line", b"echo again-\x19\r", "\r\nagain-tail\r\n")
    # Alt+. inserts the last word of the previous command; again, the one
    # of the command before.
    step("last argument setup", b"echo first-arg\recho second-arg\r", "\r\nsecond-arg\r\n")
    step("last argument", b"echo got \x1b.\r", "\r\ngot second-arg\r\n")
    step("last argument twice", b"echo \x1b.\x1b.\x1b.!\r", "\r\nfirst-arg!\r\n")
    # `history` in a pipe prints the commands as text.
    step("history as text", b"history | grep sugg-alpha\r", "  echo sugg-alpha one\r\n")
    step("history count", b"history 1 | cat\r", "  history 1 | cat\r\n")
    # z: folders visited before are found by a few letters of their name.
    here = os.path.basename(home)
    step("visit folders", b"cd proj/deep-target\rcd ~\rcd other/place\rcd ~\r", " > ")
    new_prompt("z jumps", b"z deep\r", "deep-target")
    new_prompt("z with two words", b"z oth pla\r", "place")
    step("z says where it went", b"z deep\r", "~/proj/deep-target\r\n")
    step("z lists matches", b"z -l pla\r", "~/other/place\r\n")
    step("z without a match", b"z nomatchzz\r", "fsh: z: no match for: nomatchzz")
    new_prompt("z takes a real path", b"z ~/alpha_dir\r", "alpha_dir")
    step("z alone opens a picker", b"z\r", "~/other/place")
    new_prompt("picker cancelled", b"\x1b", "alpha_dir")
    # Alt+Left and Alt+Right on an empty line walk the folders visited.
    new_prompt("back one folder", b"\x1b[1;3D", "deep-target")
    new_prompt("back another", b"\x1b[1;3D", "place")
    new_prompt("forward again", b"\x1b[1;3C", "deep-target")
    new_prompt("forward to the newest", b"\x1b[1;3C", "alpha_dir")
    new_prompt("nothing further forward", b"\x1b[1;3C", "alpha_dir")
    # With text on the line they move by a word, as before.
    step("alt-left moves a word", b"echo ab\x1b[1;3Dx\r", "\r\nxab\r\n")
    new_prompt("home again", b"cd ~\r", here)
    # The prompt shows the status of a failed command, and only then.
    step("status of a failed command", b"false\r", "\u2717 1")
    new_prompt("no status after success", b"true\r", " > ", absent="\u2717")
    step("status of a missing command", b"no-such-cmd-zz\r", "\u2717 127")
    # A command that took long has its time on the next prompt.
    os.write(fd, b"sleep 2.2\r")
    out = read_available(fd, 3.0)
    if "2s" not in out:
        failures.append(f"time of a slow command: expected '2s' in {out!r}")
    new_prompt("no time after a quick command", b"true\r", " > ", absent="2s")
    # Git: the branch and what changed are on the prompt.
    if shutil.which("git"):
        repo = os.path.join(home, "repo")
        subprocess.run(["git", "init", "-q", "-b", "trunk", repo], check=True)
        step("git branch on the prompt", b"cd repo\r", "trunk")
        step("git change on the prompt", b"touch new-file\r", "\u2026")
        # Tab after `git` completes its commands, then the branches.
        me = ["-c", "user.name=t", "-c", "user.email=t@t.t"]
        subprocess.run(["git", "-C", repo] + me + ["commit", "-q", "--allow-empty", "-m", "one"], check=True)
        subprocess.run(["git", "-C", repo, "branch", "feature-zed"], check=True)
        step("tab git commands in the picker", b"git che\t", "cherry-pick")
        step("picker closed", b"\x1b", "che")
        step("tab git command", b"c\t", "checkout")
        step("tab git branch", b" feat\t", "feature-zed")
        new_prompt("git ran with the branch", b"\r", "feature-zed")
        new_prompt("leaving the repository", b"cd ..\r", " > ", absent="trunk")
    # Tab knows what a command takes. `cd`: folders only, so one match here.
    new_prompt("tab cd folders only", b"cd alpha_\t../proj\r", "proj")
    step("back home", b"cd ~\r", " > ")
    # A variable name after `$`.
    step("tab variable", b"echo $FSHT_UNI\t\r", "\r\nvar-value\r\n")
    # `z`: the folder the letters stand for, also after an earlier word.
    step("tab z finds a folder", b"z dee\t", "~/proj/deep-target")
    new_prompt("tab z result", b"\r", "deep-target")
    step("tab z second word", b"z oth pla\t", "~/other/place")
    new_prompt("tab z second word result", b"\r", "place")
    step("back home again", b"cd ~\r", " > ")
    # The command after `sudo` is completed as a command.
    step("tab after sudo", b"sudo unal\t", "unalias")
    step("line dropped", b"\x03", " > ")
    # Jobs for `kill`.
    step("tab job", b"sleep 30 &\rkill %\t", "%1")
    step("job killed", b"\r", " > ")
    step("no job left", b"jobs\r", " > ", absent="Running")
    # The prompt can be given another shape and other colours.
    new_prompt("prompt format", b"export FSH_PROMPT='[{clock}] {folder} $ '\r", here + "\x1b[39m $ ", absent=" > ")
    new_prompt("prompt colour", b"export FSH_COLORS='folder=#FF8000'\r", "\x1b[38;2;255;128;0m" + here)
    step("prompt of two lines", b"export FSH_PROMPT='TOPLINE {path}\\n-> '\r", "~\x1b[39m\r\r\n")
    new_prompt("its last line is the one typed on", b"true\r", "-> ", absent="TOPLINE")
    # Coming back from the picker, the upper line is not written again.
    step("picker over a two line prompt", b"echo alpha_\t", "alpha_file.txt")
    step("upper line written once", b"\x1b", "alpha_", absent="TOPLINE")
    step("line still runs", b"x\r", "\r\nalpha_x\r\n")
    step("prompt format removed", b"unset FSH_PROMPT\r", " > ")
    new_prompt("default prompt is back", b"unset FSH_COLORS\r", "\x1b[34m" + here + "\x1b[39m > ")
    # A PATH line written to a startup file of the login shell while fsh is
    # open (an installer does that) is known at the next prompt.
    step("a tool in a folder of its own",
         b"mkdir newbin; printf '#!/bin/sh\\necho auto-found\\n' > newbin/autotool; chmod +x newbin/autotool\r", " > ")
    step("not on PATH yet", b"autotool\r", "command not found")
    step("installer writes its PATH line", b"echo 'export PATH=\"$HOME/newbin:$PATH\"' >> .profile\r", " > ")
    step("known without a new terminal", b"autotool\r", "\r\nauto-found\r\n")
    # A command another shell added to the history file must survive.
    with open(os.path.join(home, ".fsh_history"), "a") as f:
        f.write("5|echo from-another-shell\n")
    # A long line wraps and still runs as one command.
    long_arg = "w" * 300
    step("long line", f"echo {long_arg}\r".encode(), "\r\n" + long_arg + "\r\n")

    # Ctrl+D on an empty line exits.
    os.write(fd, b"\x04")
    time.sleep(0.3)
    _, status = os.waitpid(pid, os.WNOHANG)
    if not os.WIFEXITED(status):
        failures.append("ctrl-d on an empty line did not exit the shell")

    with open(os.path.join(home, ".fsh_history")) as f:
        history = f.read().splitlines()
    if not history or not history[-1].endswith("|echo " + long_arg):
        failures.append(f"history file does not end with the last command: {history[-3:]!r}")
    if not any(line.endswith("|echo from-another-shell") for line in history):
        failures.append("a command added by another shell was lost from the history file")
    with open(os.path.join(home, ".fsh_dirs")) as f:
        visits = f.read().splitlines()
    real = os.path.realpath(home)
    if not any(line.endswith("|" + real + "/proj/deep-target") and int(line.split("|")[0]) >= 2 for line in visits):
        failures.append(f"visits to a folder were not counted: {visits!r}")
    if any(line.endswith("|" + real) for line in visits):
        failures.append("the home folder was recorded as a visited folder")
    if any("hidden-cmd" in line for line in history):
        failures.append("a command typed with a leading space was saved to history")
    if any(line.endswith("|echo never") for line in history):
        failures.append("a line cancelled with Ctrl+C was saved to history")

    for f in failures:
        print("FAIL", f)
    print(f"interactive checks: {'all passed' if not failures else str(len(failures)) + ' failed'}")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
