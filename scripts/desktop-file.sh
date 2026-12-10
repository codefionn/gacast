#!/usr/bin/env bash
# Install or remove gacast's .desktop file for the current user.
#
#   scripts/desktop-file.sh install [binary]   default binary: target/debug/gacast
#   scripts/desktop-file.sh remove
#   scripts/desktop-file.sh check              exit 0 if it is installed
#
# The desktop portal accepts gacast's app id (eu.codefionn.gacast) only when a .desktop
# file of that name exists. Without it gacast shares the empty app id with every
# unsandboxed program, and a camera "no" stored for any of them refuses gacast too.
# The installed copy runs the given binary and is hidden from app menus.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
id=eu.codefionn.gacast
dir=${XDG_DATA_HOME:-$HOME/.local/share}/applications
file=$dir/$id.desktop

case "${1:-}" in
  install)
    bin=$(realpath -m "${2:-$root/target/debug/gacast}")
    mkdir -p "$dir"
    # Every Exec line, the actions' too, runs the given binary.
    sed -e "s|^Exec=gacast |Exec=\"$bin\" |" "$root/packaging/$id.desktop" >"$file.tmp"
    echo "NoDisplay=true" >>"$file.tmp"
    mv "$file.tmp" "$file"
    echo "Installed $file"
    ;;
  remove)
    rm -f "$file"
    echo "Removed $file"
    ;;
  check)
    [ -f "$file" ]
    ;;
  *)
    sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
