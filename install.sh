#!/usr/bin/env bash
# Installs Walkabout on a Mac with Apple silicon. After that it updates itself.
#   curl -fsSL https://raw.githubusercontent.com/pedrossdemelo/walkabout/main/install.sh | bash
set -euo pipefail
[ "$(uname -s)-$(uname -m)" = Darwin-arm64 ] || { echo "Walkabout needs a Mac with Apple silicon." >&2; exit 1; }
feed=https://github.com/pedrossdemelo/walkabout/releases/latest/download/macos-aarch64.json
folder=/Applications
[ -w "$folder" ] || { folder="$HOME/Applications"; mkdir -p "$folder"; }
work=$(mktemp -d)
trap 'hdiutil detach -quiet "$work/volume" 2> /dev/null || true; rm -rf "$work"' EXIT

release=$(curl -fsSL "$feed")
field() { printf '%s' "$release" | plutil -extract "$1" raw -; }
echo "Downloading Walkabout $(field version | sed 's/+.*//')…"
curl -fL --progress-bar -o "$work/app.dmg" "$(field url)"
[ "$(shasum -a 256 "$work/app.dmg" | cut -d ' ' -f 1)" = "$(field sha256)" ] || { echo "The download is damaged. Try again." >&2; exit 1; }
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$work/volume" "$work/app.dmg"
codesign --verify --deep --strict "$work/volume/Walkabout.app"
if pgrep -qf "$folder/Walkabout.app/Contents/MacOS/zed"; then
    echo "Walkabout is open. Quit it and run this again." >&2
    exit 1
fi
rsync -a --delete "$work/volume/Walkabout.app/" "$folder/Walkabout.app/"
echo "Installed $folder/Walkabout.app. It updates itself from now on."
