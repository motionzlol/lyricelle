#!/usr/bin/env bash
# Build the release binary and helper dylib, then package them as an ad-hoc
# signed Lyricelle.app. The Touch Bar service only accepts registrations from a
# real app bundle.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/build/Lyricelle.app"
EXECUTABLE="Lyricelle"
ADAPTER="liblyricelle_adapter.dylib"

cargo build --manifest-path "$ROOT/Cargo.toml" --workspace --release

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$ROOT/target/release/lyricelle" "$APP/Contents/MacOS/$EXECUTABLE"
cp "$ROOT/target/release/$ADAPTER" "$APP/Contents/Resources/$ADAPTER"
cp "$ROOT/packaging/Info.plist" "$APP/Contents/Info.plist"

plutil -lint "$APP/Contents/Info.plist" >/dev/null

# Ad-hoc signing is sufficient for the Touch Bar APIs; no developer account needed.
# The now-playing adapter is a nested executable, so sign it before the bundle.
codesign --force --sign - --timestamp=none "$APP/Contents/Resources/$ADAPTER" >/dev/null
codesign --force --sign - --timestamp=none "$APP" >/dev/null
codesign --verify --deep --strict "$APP"

echo "Built $APP"
