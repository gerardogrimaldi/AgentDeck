#!/usr/bin/env bash
# Install AgentDeck for this user (no sudo): the programs in ~/.local/bin, and an entry in the
# applications menu. Run it again from a newer download to update; --uninstall removes it
# (your spaces and settings stay).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
icon="$data/icons/hicolor/256x256/apps/agentdeck.png"
entry="$data/applications/agentdeck.desktop"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin/agentdeck" "$bin/agentdeck-app" "$icon" "$entry"
    echo "AgentDeck removed. Your spaces and settings were not touched."
    exit 0
fi

mkdir -p "$bin" "$(dirname "$icon")" "$(dirname "$entry")"
# (removed first: a running program can't be written over, but can be replaced)
rm -f "$bin/agentdeck" "$bin/agentdeck-app"
install -m 755 "$here/agentdeck" "$here/agentdeck-app" "$bin/"
install -m 644 "$here/agentdeck.png" "$icon"
cat > "$entry" <<ENTRY
[Desktop Entry]
Type=Application
Name=AgentDeck
Comment=Spaces for terminals, coding agents and dev servers
Exec="$bin/agentdeck-app"
Icon=agentdeck
Categories=Development;
Terminal=false
StartupWMClass=AgentDeck
ENTRY

echo "Installed in $bin. Start AgentDeck from the applications menu, or run: $bin/agentdeck-app"
missing=$(ldd "$bin/agentdeck-app" | awk '/not found/ {print $1}')
if [ -n "$missing" ]; then
    echo
    echo "These libraries are missing (see INSTALL.md):"
    echo "$missing"
fi
