#!/usr/bin/env bash
# Starts the app with an empty profile, opens a piece of the example, and checks what is on screen.
# usage: smoke-test.sh PATH_TO_APP
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
app=$1
dir=$(mktemp -d)
trap 'kill "$pid" 2> /dev/null || true; rm -rf "$dir"' EXIT
cp -R "$here/crates/pr_walkthrough/example" "$dir/example"
mkdir -p "$dir/data/config"
echo '{ "session": { "trust_all_worktrees": true }, "auto_update": false }' > "$dir/data/config/settings.json"
"$app/Contents/MacOS/zed" --user-data-dir "$dir/data" "$dir/example" "$dir/example/01-discount-rule.pwpy" > "$dir/log" 2>&1 &
pid=$!
for _ in $(seq 1 120); do
    [ -s "$dir/example/.state.json" ] && break
    kill -0 "$pid" 2> /dev/null || { echo "the app stopped:"; tail -40 "$dir/log"; exit 1; }
    sleep 1
done
python3 - "$dir/example/.state.json" <<'P' || { tail -40 "$dir/log"; exit 1; }
import json, sys
try:
    state = json.load(open(sys.argv[1]))
except OSError:
    sys.exit("the piece did not open")
tabs = [tab for pane in state["tabs"] for tab in pane["tabs"]]
assert state["current"] == 1, state
assert state["lastHit"]["lines"] == [[4, 7]], state
assert tabs == ["* price.pwpy ↔ price.py", "* 01-discount-rule.pwpy"], tabs
print("works: the diff is on the left, piece 1 on the right, and lines 4 to 7 are lit")
P
