#!/usr/bin/env bash
# Installs an older release, leaves it running, and waits until it has replaced itself with the newest.
# usage: update-test.sh OLDER_TAG NEWEST_TAG   (replaces /Applications/Walkabout.app)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
older=$1 newest=$2
app=/Applications/Walkabout.app
dir=$(mktemp -d)
trap 'kill "$pid" 2> /dev/null || true; hdiutil detach -quiet "$dir/volume" 2> /dev/null || true' EXIT
version() { /usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$app/Contents/Info.plist" 2> /dev/null || true; }

curl -fsSL -o "$dir/app.dmg" "https://github.com/pedrossdemelo/walkabout/releases/download/$older/Walkabout-aarch64.dmg"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$dir/volume" "$dir/app.dmg"
rsync -a --delete "$dir/volume/Walkabout.app/" "$app/"
hdiutil detach -quiet "$dir/volume"
echo "installed $(version)"

mkdir -p "$dir/data/config" "$dir/project"
echo '{ "session": { "trust_all_worktrees": true } }' > "$dir/data/config/settings.json"
"$app/Contents/MacOS/zed" --user-data-dir "$dir/data" "$dir/project" > "$dir/log" 2>&1 &
pid=$!
start=$SECONDS
until [ "$(version)" = "$newest" ] && codesign --verify --deep --strict "$app" 2> /dev/null; do
    kill -0 "$pid" 2> /dev/null || { echo "the app stopped:"; tail -40 "$dir/log"; exit 1; }
    if [ $((SECONDS - start)) -gt 900 ]; then
        echo "still $(version) after 15 minutes"
        grep -i update ~/Library/Logs/Zed/Zed.log "$dir/log" | tail -20
        exit 1
    fi
    sleep 3
done
echo "updated itself to $(version) in $((SECONDS - start)) seconds"
kill "$pid"
"$here/smoke-test.sh" "$app"
