#!/bin/bash
# Checks the one-line installer (../install.sh) against a release made of
# local files laid out like GitHub's: latest/download/<file> and
# download/v<version>/<file>. Runs in a throwaway HOME and never touches the
# login shell (there is no terminal to say yes on).
#
#   cargo build --release && bash tests/installer.sh

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="$ROOT/fsh-rust/target/release/fsh"
INSTALLER="$ROOT/install.sh"
export HOME="$(mktemp -d)"
cd "$HOME" || exit 1

pass=0
fail=0
expect() {
    if [ "$2" == "$3" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        printf 'FAIL %s\n  expected: %q\n  actual:   %q\n' "$1" "$3" "$2"
    fi
}

case "$(uname -m)" in
    x86_64) arch=x86_64 ;;
    aarch64) arch=aarch64 ;;
    *) echo "installer: skipped on $(uname -m)"; exit 0 ;;
esac
asset="fsh-$arch-linux"
version="$("$BIN" --version | sed 's/^fsh v\([^ ]*\).*/\1/')"

# A release of the real binary, and an older one that is a small script.
rel="$HOME/releases"
mkdir -p "$rel/latest/download" "$rel/download/v$version" "$rel/download/v1.0.0"
cp "$BIN" "$rel/latest/download/$asset"
cp "$BIN" "$rel/download/v$version/$asset"
printf '#!/bin/sh\necho "fsh v1.0.0 (rust)"\n' > "$rel/download/v1.0.0/$asset"
for d in "$rel/latest/download" "$rel/download/v$version" "$rel/download/v1.0.0"; do
    (cd "$d" && sha256sum "$asset" > SHA256SUMS)
done

export FSH_INSTALL_BASE="file://$rel"
dir="$HOME/.local/bin"
# setsid: no controlling terminal, so the installer cannot ask (and wait for)
# a question on /dev/tty, as with `curl | sh` in a script or in CI.
inst() { setsid -w sh "$INSTALLER" "$@" </dev/null; }
run() { inst "$@" 2>&1 | sed 's/\x1b\[[0-9;]*m//g'; }

out="$(run)"
expect "installs the latest" "$("$dir/fsh" --version 2>&1)" "fsh v$version (rust)"
case "$out" in *"checksum matches"*) r=ok ;; *) r="$out" ;; esac
expect "says the checksum matched" "$r" ok
case "$out" in *"is not on your PATH"*) r=ok ;; *) r="$out" ;; esac
expect "warns when the folder is not on PATH" "$r" ok
case "$out" in *"--login-shell"*) r=ok ;; *) r="$out" ;; esac
expect "without a terminal it only tells how to set the login shell" "$r" ok
expect "writes no launcher without a yes" "$([ -e "$dir/fsh-login" ] && echo yes || echo no)" no
expect "leaves no temporary file" "$(ls -A "$dir" | grep -c '^\.fsh-install')" 0

out="$(PATH="$dir:$PATH" run)"
case "$out" in *"is not on your PATH"*) r=warned ;; *) r=quiet ;; esac
expect "no PATH warning when it is on PATH" "$r" quiet

run --version 1.0.0 >/dev/null
expect "installs a chosen version" "$("$dir/fsh" --version)" "fsh v1.0.0 (rust)"
run --version "v$version" >/dev/null
expect "a version may start with v" "$("$dir/fsh" --version)" "fsh v$version (rust)"

echo "0000000000000000000000000000000000000000000000000000000000000000  $asset" > "$rel/download/v1.0.0/SHA256SUMS"
run --version 1.0.0 >/dev/null
expect "refuses a wrong checksum" "$("$dir/fsh" --version)" "fsh v$version (rust)"
expect "a refused download leaves no file" "$(ls -A "$dir" | grep -c '^\.fsh-install')" 0

expect "a missing version fails" "$(inst --version 9.9.9 >/dev/null 2>&1; echo $?)" 1
expect "an unknown option fails" "$(inst --nope >/dev/null 2>&1; echo $?)" 1

FSH_INSTALL_DIR="$HOME/elsewhere" run >/dev/null
expect "FSH_INSTALL_DIR picks the folder" "$("$HOME/elsewhere/fsh" --version)" "fsh v$version (rust)"

# The login shell, with stand-ins for sudo, chsh and getent that only write
# down what they were asked: the real account is never changed.
stub="$HOME/stub"
mkdir -p "$stub"
printf '#!/bin/sh\necho "sudo $*" >> "$HOME/calls"\ncat >/dev/null\n' > "$stub/sudo"
printf '#!/bin/sh\necho "chsh $*" >> "$HOME/calls"\n' > "$stub/chsh"
printf '#!/bin/sh\necho "me:x:1000:1000::/home/me:$(cat "$HOME/login")"\n' > "$stub/getent"
chmod +x "$stub"/*
echo /bin/bash > "$HOME/login"
PATH="$stub:$PATH" run --login-shell >/dev/null
expect "login shell: launcher written" "$([ -x "$dir/fsh-login" ] && echo yes || echo no)" yes
expect "login shell: previous shell kept as fallback" "$(sed -n 's/^FALLBACK="\(.*\)"$/\1/p' "$dir/fsh-login")" /bin/bash
expect "login shell: registered and selected" "$(cat "$HOME/calls")" $'sudo tee -a /etc/shells\nchsh -s '"$dir/fsh-login"
expect "launcher without a terminal runs the fallback" "$("$dir/fsh-login" -c 'echo fallback-ran' </dev/null)" fallback-ran
mv "$dir/fsh" "$dir/fsh.away"
expect "launcher with fsh missing runs the fallback" "$(script -qec "$dir/fsh-login -c 'echo still-a-shell'" /dev/null </dev/null | tr -d '\r' | head -1)" still-a-shell
mv "$dir/fsh.away" "$dir/fsh"

rm -f "$HOME/calls"
echo "$dir/fsh-login" > "$HOME/login"
PATH="$stub:$PATH" run --uninstall >/dev/null
expect "uninstall gives the login shell back" "$(grep '^chsh' "$HOME/calls")" "chsh -s /bin/bash"
expect "uninstall removes the launcher" "$([ -e "$dir/fsh-login" ] && echo yes || echo no)" no
run >/dev/null

out="$(run --uninstall)"
expect "uninstall removes fsh" "$([ -e "$dir/fsh" ] && echo yes || echo no)" no
case "$out" in *"~/.fsh_"*) r=ok ;; *) r="$out" ;; esac
expect "uninstall says the data is kept" "$r" ok
out="$(run --uninstall)"
case "$out" in *"not installed"*) r=ok ;; *) r="$out" ;; esac
expect "uninstall twice" "$r" ok

rm -rf "$HOME"
echo "installer: passed: $pass, failed: $fail"
[ "$fail" -eq 0 ]
