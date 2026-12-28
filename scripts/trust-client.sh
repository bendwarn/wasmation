#!/bin/sh
# Register a specific client executable, never an interpreter or a directory.
set -eu
umask 077
dir="$HOME/.rustomation"
if [ "$#" -ne 1 ] || [ ! -f "$1" ] || [ ! -x "$1" ]; then
    echo "usage: $0 /absolute/path/to/client-binary" >&2
    exit 2
fi
if [ -L "$dir" ] || [ -L "$dir/clients" ] || [ "$(stat -f '%u:%Lp' "$dir")" != "$(id -u):700" ]; then
    echo '請先檢查 ~/.rustomation 或安裝服務。' >&2
    exit 1
fi
client=$(realpath "$1")
case "$client" in *'
'*) exit 1 ;; esac
if ! grep -Fxq "$client" "$dir/clients" 2>/dev/null; then
    printf '%s\n' "$client" >> "$dir/clients"
fi
printf '已允許 %s\n' "$client"
