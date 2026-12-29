#!/bin/bash
# Prints the changelog entry of one version from fsh-rust/README.md.
#   release-notes.sh 3.11.0 title   -> "Updates"   (the words after the dash)
#   release-notes.sh 3.11.0 body    -> the bullet list of that version
# Exits non-zero when the version has no entry, so a release cannot go out
# without its changelog.
set -euo pipefail

version="$1"
part="$2"
readme="$(dirname "$0")/../../fsh-rust/README.md"

heading="$(grep -m1 -E "^### v${version//./\\.} - " "$readme" || true)"
if [ -z "$heading" ]; then
    echo "no changelog entry for v$version in fsh-rust/README.md" >&2
    exit 1
fi

case "$part" in
    title)
        printf '%s\n' "${heading#*- }"
        ;;
    body)
        # From the line after the heading up to the next "---" or heading.
        awk -v h="$heading" '
            $0 == h { on = 1; next }
            on && (/^---$/ || /^### v/ || /^## /) { exit }
            on { print }
        ' "$readme" | sed -e '/./,$!d' | sed -e ':a' -e '/^\n*$/{$d;N;ba' -e '}'
        ;;
    *)
        echo "usage: release-notes.sh <version> title|body" >&2
        exit 2
        ;;
esac
