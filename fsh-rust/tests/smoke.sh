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

echo "passed: $pass, failed: $fail"
[ "$fail" -eq 0 ]
