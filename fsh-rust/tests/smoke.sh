#!/bin/bash
# Behaviour checks for the non-interactive side of fsh-rust.
# Runs in a throwaway HOME, so the real ~/.fshrc and ~/.fsh_history are untouched.
#
#   cargo build --release && tests/smoke.sh

BIN="$(cd "$(dirname "$0")/.." && pwd)/target/release/fsh"
export HOME="$(mktemp -d)"
export SHELL=/bin/sh
cd "$HOME" || exit 1

pass=0
fail=0

# check <name> <command line> <expected stdout+stderr>
check() {
    local name="$1" input="$2" expected="$3" actual
    actual="$(printf '%s\n' "$input" | timeout 10 "$BIN" 2>&1)"
    if [ "$actual" == "$expected" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        printf 'FAIL %s\n  input:    %s\n  expected: %q\n  actual:   %q\n' "$name" "$input" "$expected" "$actual"
    fi
}

# check_code <name> <command line> <expected exit status>
check_code() {
    local name="$1" input="$2" expected="$3" actual
    "$BIN" -c "$input" >/dev/null 2>&1
    actual=$?
    if [ "$actual" == "$expected" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        printf 'FAIL %s\n  input: %s\n  expected exit %s, got %s\n' "$name" "$input" "$expected" "$actual"
    fi
}

mkdir -p sub
printf 'b\na\n' > two.txt

check "echo"              'echo hi  there'                         'hi there'
check "double quotes"     'echo "a  b"'                            'a  b'
check "single literal"    "echo '\$HOME'"                          '$HOME'
check "var expand"        'echo $HOME'                             "$HOME"
check "var in dquotes"    'echo "x $HOME y"'                       "x $HOME y"
check "escaped dollar"    'echo \$HOME'                            '$HOME'
check "unset var dropped" 'echo a $FSH_NOPE b'                     'a b'
check "tilde"             'echo ~ ~/x a~'                          "$HOME $HOME/x a~"
check "quoted tilde"      'echo "~"'                               '~'
check "exit status var"   'false; echo $?'                         '1'
check "and or"            'true && echo yes || echo no'            'yes'
check "or branch"         'false && echo yes || echo no'           'no'
check "seq"               'echo a; echo b'                         $'a\nb'
check "pipe"              'printf "b\na\n" | sort | head -1'       'a'
check "redirect out"      'echo hello > o.txt; cat o.txt'          'hello'
check "redirect append"   'echo more >> o.txt; cat o.txt'          $'hello\nmore'
check "redirect in"       'sort < two.txt'                         $'a\nb'
check "redirect builtin"  'pwd > p.txt; cat p.txt'                 "$HOME"
check "bad redirect"      'echo x > /nonexistent/f; echo $?'       $'fsh: /nonexistent/f: No such file or directory\n1'
check "not found"         'nosuchcmd_zz; echo $?'                  $'fsh: nosuchcmd_zz: command not found\n127'
check "not executable"    './two.txt; echo $?'                     $'fsh: ./two.txt: Permission denied\n126'
check "cd and pwd"        'cd sub; pwd'                            "$HOME/sub"
check "cd home"           'cd sub; cd; pwd'                        "$HOME"
check "cd missing"        'cd /nonexistent; echo $?'               $'cd: /nonexistent: No such file or directory\n1'
check "alias across lines" $'alias hi="echo HELLO"\nhi there'      'HELLO there'
check "alias list"        $'alias a=b\nalias'                      "alias a='b'"
check "unalias"           $'alias a=b\nunalias a\nalias'           '(no aliases defined)'
check "type builtin"      'type cd'                                'cd is a shell builtin'
check "type missing"      'type nosuchcmd_zz'                      'nosuchcmd_zz: not found'


# --- wildcards, variables, substitution, stderr ---------------------------
mkdir -p g/inner
touch g/a.md g/b.md g/c.txt g/.hid.md g/inner/x.md "g/sp ace.md"
check "wildcard"          'cd g; echo *.md'                        'a.md b.md sp ace.md'
check "wildcard quoted"   'cd g; echo "*.md" \*.md'                '*.md *.md'
check "wildcard no match" 'cd g; echo *.zip'                       '*.zip'
check "wildcard dirs"     'cd g; echo */*.md .*.md ?.txt [ab].md'  'inner/x.md .hid.md c.txt a.md b.md'
check "wildcard one arg"  'cd g; ls sp*.md | wc -l'                '1'
check "comment"           'echo a # b'                             'a'
check "hash in word"      'echo a#b "# c"'                         'a#b # c'
check "export"            'export FOO=1; echo $FOO; unset FOO; echo [$FOO]' $'1\n[]'
check "export bad name"   'export 1x=2; echo $?'                   $'fsh: export: `1x=2\': not a valid identifier\n1'
check "export in a pipe"  'export ZED=9; export | grep ^export.ZED' 'export ZED="9"'
check "assign"            'FOO=3; echo $FOO ${FOO}x ${NOPE:-dflt}' '3 3x dflt'
check "assign for one"    'A=1 B=2 sh -c "echo \$A\$B"; echo [$A]' $'12\n[]'
check "assign tilde"      'x=~/q; echo $x'                         "$HOME/q"
check "substitution"      'echo $(pwd) `echo tick`'                "$HOME tick"
check "substitution split" 'printf "%s," $(echo a b c)'            'a,b,c,'
check "substitution quoted" 'printf "%s," "$(echo a b c)"'         'a b c,'
check "substitution nested" 'echo n=$(echo $(echo deep))'          'n=deep'
check "stderr to null"    'ls /nonexistent 2>/dev/null; echo $?'   '2'
check "stderr to pipe"    'ls /nonexistent 2>&1 | wc -l'           '1'
check "both to file"      'ls /nonexistent > o.txt 2>&1; wc -l < o.txt' '1'
check "both short form"   'ls /nonexistent &> o2.txt; wc -l < o2.txt'   '1'
check "stderr order"      'sh -c "echo out; echo err >&2" 2>&1 >/dev/null' 'err'
check "builtin stderr"    'cd /nonexistent 2>/dev/null; echo $?'   '1'
check "cd dash"           'cd sub; cd -; pwd'                      "$HOME"$'\n'"$HOME"
check "alias in a pipe"   $'alias zz=echo\nalias | grep -c zz'     '1'

bg_out="$(printf 'true & echo after\n' | timeout 10 "$BIN" 2>&1 | sed 's/^\[[0-9]*\]$/[PID]/')"
if [ "$bg_out" == $'[PID]\nafter' ]; then
    pass=$((pass + 1))
else
    fail=$((fail + 1))
    printf 'FAIL background then\n  actual: %q\n' "$bg_out"
fi

# --- aliases after operators, syntax errors, exit and cd ---------------------
check "alias after &&"    $'alias hi="echo HELLO"\ntrue && hi; echo x | hi' $'HELLO\nHELLO'
check "alias after assign" $'alias pv="sh -c"\nV=7 pv "echo \$V"'  '7'
check "alias not in quotes" $'alias hi="echo HELLO"\necho "a; hi" \; hi' 'a; hi ; hi'
check "syntax open quote" $'echo "open\necho $?'                    $'fsh: syntax error: missing closing "\n2'
check "syntax apostrophe" "echo it's"                               "fsh: syntax error: missing closing '"
check "syntax open paren" 'echo $(pwd'                              'fsh: syntax error: missing closing )'
check "syntax end pipe"   $'echo a |\necho $?'                      $'fsh: syntax error: unexpected end of line\n2'
check "syntax lone pipe"  '| wc'                                    "fsh: syntax error near unexpected token \`|'"
check "syntax no target"  'echo a >'                                'fsh: syntax error: unexpected end of line'
check "syntax runs nothing" 'echo first; echo "open'                'fsh: syntax error: missing closing "'
check "trailing semicolon" 'echo a;'                                'a'
check "bare redirect"     '> made.txt; ls made.txt'                 'made.txt'
check "cd not a dir"      'cd two.txt; echo $?'                     $'cd: two.txt: Not a directory\n1'

check "source other"      'source two.txt'                         'fsh: source: currently only sourcing ~/.fshrc is supported'
check "fshrc path"        'fshrc path'                             "$HOME/.fshrc"
check "fshrc init"        'fshrc init'                             '✓ Created ~/.fshrc successfully.'
check "fshrc alias load"  'll -d sub'                              "$(ls -la -d sub)"
check "source fshrc"      $'alias tmp=x\nsource ~/.fshrc\nalias tmp' $'status: fsh reloaded\nfsh: alias: tmp: not found'
check "screen needs tty"  'helps'                                  'fsh: helps: needs an interactive terminal'
check "neofetch on"       'neofetch on'                            'status: neofetch on'

check "echo -n"           'echo -n a; echo b'                       'ab'
check "echo -e"           'echo -e "a\tb\\nc"'                       $'a\tb\nc'
check "echo -ne"          'echo -ne "x\\n"; echo y'                  $'x\ny'
check "echo plain slash"  'echo "a\\nb"'                            'a\nb'
check "echo not a flag"   'echo -x a'                               '-x a'
check "umask set"         'umask 027; umask'                        '0027'
check "umask bad"         'umask 999; echo $?'                      $'fsh: umask: 999: octal number out of range\n1'
check "umask applies"     'umask 077; > um.txt; stat -c %a um.txt'  '600'
check "command -v builtin" 'command -v cd'                          'cd'
check "command -v program" 'command -v sh | grep -c /sh'            '1'
check "command -v alias"  $'alias gg=\'echo hi\'\ncommand -v gg'      "alias gg='echo hi'"
check "command -v missing" 'command -v nosuch_zz; echo $?'          '1'
check "command skips alias" $'echo own > cm.txt\nalias cat=\'echo ALIASED\'\ncat cm.txt\ncommand cat cm.txt' $'ALIASED cm.txt\nown'
check "command in a pipe" 'command echo piped | cat'               'piped'
check "exec replaces"     'exec echo replaced; echo not-reached'    'replaced'
check "exec redirect"     'exec echo to-file > ex.txt'              ''
check "exec redirect file" 'cat ex.txt'                             'to-file'
check "exec missing"      'exec nosuch_zz; echo $?'                 $'fsh: exec: nosuch_zz: not found\n127'
check "exec not executable" 'exec ./two.txt; echo $?'               $'fsh: exec: ./two.txt: Permission denied\n126'
check "exec bare"         'exec; echo still'                        'still'
check "history piped"     'history | wc -l'                         '0'

# --- open, copy, clipboard ---------------------------------------------------
# Stand-ins take the place of the Windows programs, so nothing is opened on
# the desktop and the real clipboard is left alone.
expect() {
    local name="$1" actual="$2" expected="$3"
    if [ "$actual" == "$expected" ]; then
        pass=$((pass + 1))
    else
        fail=$((fail + 1))
        printf 'FAIL %s\n  expected: %q\n  actual:   %q\n' "$name" "$expected" "$actual"
    fi
}
stub="$HOME/stub"
mkdir -p "$stub"
printf '#!/bin/sh\nprintf "%%s\\n" "$@" >> "$HOME/opened.txt"\nexit 1\n' > "$stub/explorer.exe"
printf '#!/bin/sh\ncat > "$HOME/clip.bin"\n' > "$stub/clip.exe"
printf '#!/bin/sh\nprintf "\\357\\273\\277satu\\r\\ndua\\r\\n\\r\\n"\n' > "$stub/powershell.exe"
chmod +x "$stub"/*.exe
real_path="$PATH"
export PATH="$stub:$PATH" WSL_DISTRO_NAME=TestDistro
win_home="\\\\wsl.localhost\\TestDistro$(printf '%s' "$HOME" | tr / '\\')"

if [ "$("$BIN" -c 'command -v explorer.exe')" != "$stub/explorer.exe" ]; then
    fail=$((fail + 1))
    echo "FAIL the stand-in programs are not the ones found; open/copy checks skipped"
else
    check "open folder"       'open sub; cat opened.txt'                "$win_home\\sub"
    check "open here"         '> opened.txt; open; cat opened.txt'      "$win_home"
    check "open address"      '> opened.txt; open "https://example.com/a?b=1&c=2"; cat opened.txt' 'https://example.com/a?b=1&c=2'
    check "open drive path"   '> opened.txt; open /mnt; cat opened.txt' '\\wsl.localhost\TestDistro\mnt'
    check "open missing"      'open nosuch_zz; echo $?'                 $'fsh: open: nosuch_zz: No such file or directory\n1'
    check "open is builtin"   'type open'                               'open is a shell builtin'

    check "copy from a pipe"  'printf "h\303\251llo\nx\n" | copy; echo $?' '0'
    expect "copy is utf-16 with crlf" "$(iconv -f UTF-16 -t UTF-8 "$HOME/clip.bin" | od -An -tx1 | tr -d ' \n')" '68c3a96c6c6f0d0a78'
    expect "copy starts with a byte order mark" "$(head -c 2 "$HOME/clip.bin" | od -An -tx1 | tr -d ' \n')" 'fffe'
    check "copy a file"       'copy two.txt; echo $?'                   '0'
    expect "copy file content" "$(iconv -f UTF-16 -t UTF-8 "$HOME/clip.bin" | od -An -c | tr -s ' ')" ' b \r \n a'
    check "copy missing file" 'copy nosuch_zz; echo $?'                 $'fsh: copy: nosuch_zz: No such file or directory\n1'
    check "copy mid pipeline" 'echo done | copy | wc -c'                '0'
    check "clipboard"         'clipboard'                               $'satu\ndua'
    check "clipboard piped"   'clipboard | wc -l'                       '2'
    check "clipboard to file" 'clipboard > cb.txt; cat cb.txt'          $'satu\ndua'
fi
export PATH="$real_path"
unset WSL_DISTRO_NAME

check "archive zip"       'mkdir -p ar/d; echo x > ar/d/f.txt; cd ar; archive d.zip d; ls' $'Archived: 1 item  \u2192  d.zip\nd\nd.zip'
check "extract zip"       'cd ar; extract d.zip; cat "d (1)/f.txt"'  $'Extracted: d.zip  \u2192  d (1)/\nx'
check "archive tar.gz"    'cd ar; archive t.tar.gz d d.zip; tar -tzf t.tar.gz | wc -l' $'Archived: 2 items  \u2192  t.tar.gz\n3'
check "extract tar.gz"    'cd ar; extract t.tar.gz; ls t'            $'Extracted: t.tar.gz  \u2192  t/\nd\nd.zip'
check "extract elsewhere" 'mkdir -p ar2; cd ar2; extract ../ar/d.zip; ls' $'Extracted: ../ar/d.zip  \u2192  d/\nd'
check "archive exists"    'cd ar; archive d.zip d; echo $?'          $'fsh: archive: \'d.zip\' already exists\n1'
check "archive missing"   'archive q.zip nosuch_zz; echo $?'         $'fsh: archive: nosuch_zz: No such file or directory\n1'
check "archive bad name"  'cd ar; archive q.txt d; echo $?'          $'fsh: archive: q.txt: not an archive name (try .zip or .tar.gz)\n1'
check "archive usage"     'archive only.zip; echo $?'                $'fsh: archive: usage: archive NAME.zip FILE...  (also .tar.gz, .tar.xz, .7z)\n2'
check "extract not one"   'extract two.txt; echo $?'                 $'fsh: extract: two.txt: not an archive\n1'
check "extract missing"   'extract nosuch_zz.zip; echo $?'           $'fsh: extract: nosuch_zz.zip: No such file\n1'
check "extract broken"    'echo junk > ar/bad.zip; cd ar; extract bad.zip >/dev/null 2>&1; echo $?; ls -a | grep -c fsh-extract' $'1\n0'
check "z real path"       'z sub; pwd'                              "$HOME/sub"
check "z no match"        'z nosuch_zz; echo $?'                    $'fsh: z: no match for: nosuch_zz\n1'
check "z list empty"      'z -l; echo $?'                           '0'
check "no tracking in a script" 'cd sub; cd ..; ls -a | grep -c fsh_dirs' '0'

check_code "wait status"  'sh -c "sleep 0.2; exit 3" & wait' 3
check_code "wait nothing" 'wait' 0
check_code "wait unknown" 'wait %9' 127
check_code "exec status"  'exec sh -c "exit 7"' 7
check_code "exit code"    'exit 3'    3
check_code "last status"  'false'     1
check_code "exit keeps status" 'false; exit' 1
check_code "exit after ok" 'true; exit' 0
check_code "exit wraps"   'exit 256'  0
check_code "exit bad arg" 'exit abc'  2
check_code "syntax error" 'echo "x'   2
check_code "success"      'true'      0
check_code "signal"       'sh -c "kill -TERM \$\$"' 143

# `fsh -c 'command' name args...`: name is $0, the rest are $1...
expect "-c \$0 default" "$("$BIN" -c 'echo $0')" 'fsh'
expect "-c parameters" "$("$BIN" -c 'echo $0 $1 $2 $# [$*]' me x y)" 'me x y 2 [x y]'
expect "-c \"\$@\" keeps words" "$("$BIN" -c 'printf "<%s>" "$@"' me 'a b' c)" '<a b><c>'
expect "-c \${10}" "$("$BIN" -c 'echo ${10} $10' me 1 2 3 4 5 6 7 8 9 ten)" 'ten 10'

# A PATH line an installer wrote at the end of ~/.bashrc is seen, although
# that file stops at its top for a shell that is not interactive, and what
# it prints does not get in the way.
if [ -x /bin/bash ]; then
    rchome="$(mktemp -d)"
    mkdir "$rchome/frombashrc"
    printf '#!/bin/sh\necho installed-tool-ran\n' > "$rchome/frombashrc/installedtool"
    chmod +x "$rchome/frombashrc/installedtool"
    printf '%s\n' 'case $- in *i*) ;; *) return;; esac' 'echo "a banner"' 'export PATH="$HOME/frombashrc:$PATH"' 'export FROM_BASHRC=yes' > "$rchome/.bashrc"
    printf '%s\n' '. "$HOME/.bashrc"' > "$rchome/.profile"
    actual="$(HOME="$rchome" SHELL=/bin/bash "$BIN" -c 'installedtool; echo $FROM_BASHRC' 2>&1)"
    expect "tool from the end of .bashrc" "$actual" $'installed-tool-ran\nyes'
    actual="$(HOME="$rchome" SHELL=/bin/bash "$BIN" -c 'installedtool' 2>&1)"
    expect "and again from the cache" "$actual" 'installed-tool-ran'
    rm -rf "$rchome"
fi

# fsh update, against a release made of files: the check and the downloads
# go to file:// URLs, so no network is used. A copy of the binary is updated,
# never the one under test.
case "$(uname -m)" in
    x86_64|aarch64) arch="$(uname -m)" ;;
    *) arch="" ;;
esac
if [ -n "$arch" ] && command -v curl >/dev/null && command -v sha256sum >/dev/null; then
    rel="$(mktemp -d)"
    mkdir -p "$rel/v99.0.0"
    printf '#!/bin/sh\necho "fsh v99.0.0 (rust)"\n' > "$rel/v99.0.0/fsh-$arch-linux"
    (cd "$rel/v99.0.0" && sha256sum "fsh-$arch-linux" > SHA256SUMS)
    printf '%s' '{"tag_name":"v99.0.0","name":"fsh v99.0.0 - Test","body":"- One change\n- Two change\n\n---\n\nInstall line"}' > "$rel/latest.json"
    upd() { FSH_UPDATE_API="file://$rel/latest.json" FSH_UPDATE_BASE="file://$rel" "$@"; }

    cp "$BIN" "$rel/fsh-copy"
    actual="$(upd "$rel/fsh-copy" update --check 2>&1 | sed 's/\x1b\[[0-9;]*m//g')"
    case "$actual" in *"fsh v99.0.0 - Test"*"- One change"*"- Two change"*) r=ok ;; *) r="$actual" ;; esac
    expect "update --check lists the changes" "$r" ok
    case "$actual" in *"Install line"*) r=shown ;; *) r=hidden ;; esac
    expect "update --check leaves out the install lines" "$r" hidden
    expect "update --check installs nothing" "$("$rel/fsh-copy" --version)" "$("$BIN" --version)"

    expect "update without a terminal asks for --yes" "$(upd "$rel/fsh-copy" update </dev/null >/dev/null 2>&1; echo $?)" 1

    upd "$rel/fsh-copy" update --yes >/dev/null 2>&1
    expect "update --yes installs the release" "$("$rel/fsh-copy" --version)" "fsh v99.0.0 (rust)"
    expect "update leaves no temporary files" "$(ls -A "$rel" | grep -c '^\.fsh-update')" 0
    expect "update writes the cache" "$(grep -o '"version":"99.0.0"' "$HOME/.cache/fsh/update.json")" '"version":"99.0.0"'

    cp "$BIN" "$rel/fsh-copy"
    echo "0000000000000000000000000000000000000000000000000000000000000000  fsh-$arch-linux" > "$rel/v99.0.0/SHA256SUMS"
    expect "update refuses a wrong checksum" "$(upd "$rel/fsh-copy" update --yes >/dev/null 2>&1; echo $?)" 1
    expect "and keeps the old binary" "$("$rel/fsh-copy" --version)" "$("$BIN" --version)"

    current="$("$BIN" --version | sed 's/^fsh v\([^ ]*\).*/\1/')"
    printf '{"tag_name":"v%s","name":"fsh v%s - Same","body":"- x"}' "$current" "$current" > "$rel/latest.json"
    actual="$(upd "$rel/fsh-copy" update --yes 2>&1 | sed 's/\x1b\[[0-9;]*m//g' | tail -1)"
    expect "update when already the latest" "$actual" "  fsh v$current is the latest version."

    expect "update when the release cannot be read" "$(FSH_UPDATE_API="file://$rel/missing.json" "$rel/fsh-copy" update --yes >/dev/null 2>&1; echo $?)" 1
    expect "update with an unknown option" "$("$rel/fsh-copy" update --nope >/dev/null 2>&1; echo $?)" 2
    rm -rf "$rel"
fi

echo "passed: $pass, failed: $fail"
[ "$fail" -eq 0 ]
