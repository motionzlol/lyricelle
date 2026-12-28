#!/usr/bin/env bash
# Build Lyricelle.app and run it in the foreground. Press Ctrl-C to quit.
# Usage: scripts/run.sh [TEXT]
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/build/Lyricelle.app"
BIN="$APP/Contents/MacOS/Lyricelle"

bash "$ROOT/scripts/build-app.sh"

# Replace an earlier copy instead of stacking two owners of the same Touch Bar.
OLD_PIDS="$(pgrep -f "$BIN" || true)"
if [ -n "$OLD_PIDS" ]; then
  kill -TERM $OLD_PIDS 2>/dev/null || true
  for _ in {1..30}; do
    pgrep -f "$BIN" >/dev/null || break
    sleep 0.1
  done
fi

exec "$BIN" "$@"
