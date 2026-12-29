#!/bin/sh
# FSH installer.
#
#   curl -fsSL https://raw.githubusercontent.com/FKfarell17108/fsh/main/install.sh | sh
#
# Downloads the latest release for this machine, checks it against the
# release's SHA256SUMS and installs it as ~/.local/bin/fsh. Nothing needs
# root, except making fsh your login shell, which is offered and never done
# without a yes.
#
# Options (after `sh -s --` when piped):
#   --login-shell     also make fsh the login shell, without asking
#   --no-login-shell  do not offer it
#   --version X.Y.Z   install that version instead of the latest
#   --uninstall       remove fsh and give the login shell back
#
# Environment:
#   FSH_INSTALL_DIR   where to put fsh (default ~/.local/bin)
#   FSH_INSTALL_BASE  where releases are (default the GitHub releases page)
set -eu

REPO="FKfarell17108/fsh"
BASE="${FSH_INSTALL_BASE:-https://github.com/$REPO/releases}"
DIR="${FSH_INSTALL_DIR:-$HOME/.local/bin}"
BIN="$DIR/fsh"
LAUNCHER="$DIR/fsh-login"

login=ask
version=""
action=install

say() { printf '%s\n' "$*"; }
step() { printf '  \033[36m>\033[0m %s\n' "$*"; }
warn() { printf '  \033[33m!\033[0m %s\n' "$*" >&2; }
die() { printf '  \033[31mx\033[0m %s\n' "$*" >&2; exit 1; }

while [ $# -gt 0 ]; do
    case "$1" in
        --login-shell) login=yes ;;
        --no-login-shell) login=no ;;
        --version) shift; version="${1:-}"; version="${version#v}"; [ -n "$version" ] || die "--version needs a version" ;;
        --version=*) version="${1#--version=}"; version="${version#v}" ;;
        --uninstall) action=uninstall ;;
        -h|--help)
            cat <<'EOF'
FSH installer: installs the latest release as ~/.local/bin/fsh.

  --login-shell     also make fsh the login shell, without asking
  --no-login-shell  do not offer it
  --version X.Y.Z   install that version instead of the latest
  --uninstall       remove fsh and give the login shell back

FSH_INSTALL_DIR sets another folder than ~/.local/bin.
EOF
            exit 0 ;;
        *) die "unknown option: $1" ;;
    esac
    shift
done

# A yes/no question read from the terminal, which works under `curl | sh`
# where standard input is the script. Without a terminal the answer is no.
ask() {
    [ -r /dev/tty ] && [ -w /dev/tty ] || return 1
    printf '  %s [y/N] ' "$1" > /dev/tty
    read -r answer < /dev/tty || return 1
    case "$answer" in y|Y|yes|YES|Yes) return 0 ;; *) return 1 ;; esac
}

current_login_shell() {
    if command -v getent >/dev/null 2>&1; then
        getent passwd "$(id -un)" | cut -d: -f7
    else
        printf '%s\n' "${SHELL:-/bin/sh}"
    fi
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d' ' -f1
    else
        die "sha256sum or shasum is needed to check the download"
    fi
}

uninstall() {
    shell_now="$(current_login_shell)"
    if [ "$shell_now" = "$LAUNCHER" ]; then
        back="$(sed -n 's/^FALLBACK="\(.*\)"$/\1/p' "$LAUNCHER" 2>/dev/null)"
        [ -x "${back:-}" ] || back=/bin/bash
        step "giving the login shell back to $back"
        chsh -s "$back" || warn "chsh failed; run: chsh -s $back"
    fi
    if [ -f /etc/shells ] && grep -qxF "$LAUNCHER" /etc/shells; then
        step "removing $LAUNCHER from /etc/shells (asks for your password)"
        sudo sed -i "\\#^$LAUNCHER\$#d" /etc/shells || warn "could not edit /etc/shells"
    fi
    removed=no
    for f in "$BIN" "$LAUNCHER"; do
        if [ -e "$f" ]; then rm -f "$f"; step "removed $f"; removed=yes; fi
    done
    [ "$removed" = yes ] || say "  fsh is not installed in $DIR"
    say ""
    say "  Your history, bookmarks, trash and ~/.fshrc are kept. To remove them too:"
    say "    rm -rf ~/.fshrc ~/.fsh_* ~/.cache/fsh"
}

setup_login_shell() {
    shell_now="$(current_login_shell)"
    if [ "$shell_now" = "$LAUNCHER" ]; then
        say "  fsh is already your login shell."
        return 0
    fi
    fallback="$shell_now"
    case "$fallback" in ""|*fsh*) fallback=/bin/bash ;; esac
    [ -x "$fallback" ] || fallback=/bin/sh

    # The launcher is what the system starts. It hands over to fsh in a
    # terminal and to the previous shell everywhere else (scripts, editors'
    # remote servers, a missing or broken binary), so the account always
    # has a working shell.
    cat > "$LAUNCHER.tmp" <<EOF
#!/bin/sh
# Login shell launcher written by the fsh installer.
FALLBACK="$fallback"
if [ ! -t 0 ] || [ -n "\${VSCODE_AGENT_FOLDER:-}" ] || [ -n "\${VSCODE_IPC_HOOK_CLI:-}" ] || [ ! -x "$BIN" ]; then
    exec "\$FALLBACK" "\$@"
fi
exec "$BIN" "\$@"
EOF
    chmod 755 "$LAUNCHER.tmp"
    mv -f "$LAUNCHER.tmp" "$LAUNCHER"

    if ! grep -qxF "$LAUNCHER" /etc/shells 2>/dev/null; then
        step "adding $LAUNCHER to /etc/shells (asks for your password)"
        printf '%s\n' "$LAUNCHER" | sudo tee -a /etc/shells >/dev/null || {
            warn "could not edit /etc/shells; fsh is installed but not the login shell"
            return 0
        }
    fi
    step "making fsh the login shell"
    if chsh -s "$LAUNCHER"; then
        say "  Done. Open a new terminal to start in fsh."
        say "  Anywhere fsh cannot run, $fallback starts instead."
    else
        warn "chsh failed; run: chsh -s $LAUNCHER"
    fi
}

install() {
    [ "$(uname -s)" = Linux ] || die "fsh runs on Linux and WSL only (this is $(uname -s))"
    case "$(uname -m)" in
        x86_64|amd64) arch=x86_64 ;;
        aarch64|arm64) arch=aarch64 ;;
        *) die "there is no fsh release for $(uname -m) yet" ;;
    esac
    command -v curl >/dev/null 2>&1 || die "curl is needed (it is also what fsh update uses)"

    asset="fsh-$arch-linux"
    if [ -n "$version" ]; then
        url="$BASE/download/v$version"
    else
        url="$BASE/latest/download"
    fi

    mkdir -p "$DIR"
    tmp="$(mktemp "$DIR/.fsh-install.XXXXXX")"
    sums="$(mktemp)"
    trap 'rm -f "$tmp" "$sums"' EXIT INT TERM

    step "downloading $asset${version:+ v$version}"
    curl -fsSL "$url/$asset" -o "$tmp" || die "download failed: $url/$asset"
    curl -fsSL "$url/SHA256SUMS" -o "$sums" || die "download failed: $url/SHA256SUMS"

    expected="$(awk -v f="$asset" '{ sub(/^\*/, "", $2) } $2 == f { print tolower($1) }' "$sums")"
    [ -n "$expected" ] || die "SHA256SUMS has no line for $asset"
    actual="$(sha256 "$tmp")"
    [ "$actual" = "$expected" ] || die "checksum mismatch: the download is not the published file"
    step "checksum matches"

    chmod 755 "$tmp"
    installed="$("$tmp" --version 2>/dev/null)" || die "the downloaded binary does not start on this machine"
    mv -f "$tmp" "$BIN"
    step "installed $installed as $BIN"

    case ":$PATH:" in
        *":$DIR:"*) ;;
        *)
            warn "$DIR is not on your PATH. Add this line to ~/.profile or ~/.bashrc:"
            say "      export PATH=\"$DIR:\$PATH\""
            ;;
    esac
    found="$(command -v fsh 2>/dev/null || true)"
    if [ -n "$found" ] && [ "$found" != "$BIN" ]; then
        warn "another fsh comes first on your PATH: $found"
    fi

    say ""
    say "  Try it now:  $BIN"
    say "  Keys and commands:  helps    Updates:  fsh update"
    say ""

    case "$login" in
        yes) setup_login_shell ;;
        ask)
            if ask "Make fsh your login shell? (you can undo it with --uninstall)"; then
                setup_login_shell
            else
                say "  To make it your login shell later, run this installer again with --login-shell."
            fi
            ;;
    esac
}

case "$action" in
    install) install ;;
    uninstall) uninstall ;;
esac
