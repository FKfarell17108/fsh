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

bg_out="$(printf 'true & echo after\n' | timeout 10 "$BIN" 2>&1 | sed 's/^\[[0-9]*\]$/[PID]/')"
if [ "$bg_out" == $'[PID]\nafter' ]; then
    pass=$((pass + 1))
else
    fail=$((fail + 1))
    printf 'FAIL background then\n  actual: %q\n' "$bg_out"
fi

check "source other"      'source two.txt'                         'fsh: source: currently only sourcing ~/.fshrc is supported'
check "fshrc path"        'fshrc path'                             "$HOME/.fshrc"
check "fshrc init"        'fshrc init'                             '✓ Created ~/.fshrc successfully.'
check "fshrc alias load"  'll -d sub'                              "$(ls -la -d sub)"
check "source fshrc"      $'alias tmp=x\nsource ~/.fshrc\nalias tmp' $'status: fsh reloaded\nfsh: alias: tmp: not found'
check "screen needs tty"  'helps'                                  'fsh: helps: needs an interactive terminal'
check "neofetch on"       'neofetch on'                            'status: neofetch on'

check_code "exit code"    'exit 3'    3
check_code "last status"  'false'     1
check_code "success"      'true'      0
check_code "signal"       'sh -c "kill -TERM \$\$"' 143

echo "passed: $pass, failed: $fail"
[ "$fail" -eq 0 ]
