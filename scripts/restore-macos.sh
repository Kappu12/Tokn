#!/bin/sh
# Restore a pre-provisioned Mac identity. Never put a pairing secret on the command line.
set -eu
umask 077
cd "$(dirname "$0")/.."
if [ "$#" -ne 1 ]; then
    echo "Usage: sh scripts/restore-macos.sh ssh-host" >&2
    exit 2
fi
case "$1" in
    ""|-*|*[!a-zA-Z0-9._@-]*) echo "Expected an SSH host or alias" >&2; exit 2 ;;
esac
if [ "$(uname -s)" != Darwin ]; then
    echo "Run this on the Mac that owns the imported usage." >&2
    exit 1
fi
if pgrep -x Tokn >/dev/null; then
    echo "Quit Tokn before restoring its device profile." >&2
    exit 1
fi
dir="${TOKN_DATA:-$HOME/Library/Application Support/Tokn}"
mkdir -p "$dir"
staging=$(mktemp -d "$dir/.restore.XXXXXXXX")
trap 'rm -f "$staging/device.id" "$staging/history.json" "$staging/sync.json"; rmdir "$staging"' EXIT
base="$1:/srv/tokn/migration/mac"
scp -q "$base/device.id" "$base/history.json" "$base/sync.json" "$staging/"
chmod 600 "$staging"/*
grep -Eq '^[0-9a-f]{32}$' "$staging/device.id"
plutil -lint "$staging/history.json" "$staging/sync.json" >/dev/null
for name in device.id history.json sync.json; do
    if [ -e "$dir/$name" ] && ! cmp -s "$staging/$name" "$dir/$name"; then
        echo "A different $name already exists. The local profile has been left alone." >&2
        exit 1
    fi
done
# Compile with normal build permissions and install the pairing file last.
(umask 022; sh scripts/build-macos.sh)
for name in device.id history.json sync.json; do
    mv "$staging/$name" "$dir/$name"
done
dist/Tokn.app/Contents/MacOS/Tokn --enable-startup
open dist/Tokn.app
