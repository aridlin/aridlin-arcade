#!/bin/sh
set -eu
cd "$(dirname "$0")"
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
install -Dm755 aridlin-arcade "$bin/aridlin-arcade"
install -Dm644 aridlin-arcade.svg "$data/icons/hicolor/scalable/apps/aridlin-arcade.svg"
mkdir -p "$data/applications"
awk -v exe="$bin/aridlin-arcade" '/^Exec=/{print "Exec=\"" exe "\"";next}1' aridlin-arcade.desktop > "$data/applications/aridlin-arcade.desktop"
if command -v update-desktop-database >/dev/null 2>&1; then update-desktop-database "$data/applications"; fi
printf 'Installed %s\n' "$bin/aridlin-arcade"
