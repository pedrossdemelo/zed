#!/usr/bin/env bash
# Puts Zed with pull request walkthroughs in the place of Zed, on a Mac with Apple silicon.
# Settings, extensions and open projects stay. After that it updates itself.
#   curl -fsSL https://raw.githubusercontent.com/pedrossdemelo/zed/main/install.sh | bash
set -euo pipefail
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || { echo "This needs a Mac with Apple silicon." >&2; exit 1; }
feed=https://github.com/pedrossdemelo/zed/releases/latest/download/macos-aarch64.json
folder=/Applications
[ -w "$folder" ] || { folder="$HOME/Applications"; mkdir -p "$folder"; }
app="$folder/Zed.app"
work=$(mktemp -d)
trap 'hdiutil detach -quiet "$work/volume" 2> /dev/null || true; rm -rf "$work"' EXIT

release=$(curl -fsSL "$feed")
field() { printf '%s' "$release" | plutil -extract "$1" raw -; }
echo "Downloading Zed $(field version | sed 's/+.*//')…"
curl -fL --progress-bar -o "$work/app.dmg" "$(field url)"
[ "$(shasum -a 256 "$work/app.dmg" | cut -d ' ' -f 1)" = "$(field sha256)" ] || { echo "The download is damaged. Try again." >&2; exit 1; }
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/volume" "$work/app.dmg"
codesign --verify --deep --strict "$work/volume/Zed.app"
if pgrep -qf "^$app/Contents/MacOS/zed"; then
    echo "Zed is open. Quit it and run this again." >&2
    exit 1
fi
to_trash() { if [ -x /usr/bin/trash ]; then /usr/bin/trash "$1"; else mv "$1" "$HOME/.Trash/$(basename "$1" .app) $(date +%H.%M.%S).app"; fi; }
if [ -e "$app" ] && [ ! -e "$app/Contents/Resources/pr-walkthrough.txt" ]; then
    to_trash "$app"
    echo "The official Zed is in the Trash now."
fi
# What this app was called at first.
[ ! -e "$folder/Walkabout.app" ] || to_trash "$folder/Walkabout.app"
rsync -a --delete "$work/volume/Zed.app/" "$app/"
echo "Installed $app. It updates itself from now on."
