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
if command -v node >/dev/null 2>&1 && command -v npm >/dev/null 2>&1; then
    chat="$data/aridlin-arcade/chat"
    mkdir -p "$chat"
    install -m644 chat/bridge.js chat/package.json chat/package-lock.json "$chat/"
    (cd "$chat" && npm ci --prefer-offline --ignore-scripts --no-audit --no-fund)
    printf 'Installed Steam chat support.\n'
else
    printf 'To enable chat, install Node.js 22+ and npm, then run this installer again.\n'
fi
