#!/usr/bin/env bash
# Build the release binary and helper dylib, then package them as an ad-hoc
# signed Lyricelle.app. The Touch Bar service only accepts registrations from a
# real app bundle.
#
# Usage: scripts/build-app.sh [TARGET]
# TARGET is an optional Rust target triple, for example aarch64-apple-darwin or
# x86_64-apple-darwin to cross-build for the other architecture.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP="$ROOT/build/Lyricelle.app"
EXECUTABLE="Lyricelle"
ADAPTER="liblyricelle_adapter.dylib"
TARGET="${1:-${CARGO_BUILD_TARGET:-}}"

# Apple Silicon requires macOS 11; build both architectures against the same
# minimum so LSMinimumSystemVersion in Info.plist stays honest.
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"

if [ -n "$TARGET" ]; then
  cargo build --manifest-path "$ROOT/Cargo.toml" --workspace --release --target "$TARGET"
  BUILD_DIR="$ROOT/target/$TARGET/release"
else
  cargo build --manifest-path "$ROOT/Cargo.toml" --workspace --release
  BUILD_DIR="$ROOT/target/release"
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BUILD_DIR/lyricelle" "$APP/Contents/MacOS/$EXECUTABLE"
cp "$BUILD_DIR/$ADAPTER" "$APP/Contents/Resources/$ADAPTER"
cp "$ROOT/packaging/Info.plist" "$APP/Contents/Info.plist"
cp "$ROOT/LICENSE" "$APP/Contents/Resources/LICENSE"

plutil -lint "$APP/Contents/Info.plist" >/dev/null

# Ad-hoc signing is sufficient for the Touch Bar APIs; no developer account needed.
# The now-playing adapter is a nested executable, so sign it before the bundle.
codesign --force --sign - --timestamp=none "$APP/Contents/Resources/$ADAPTER" >/dev/null
codesign --force --sign - --timestamp=none "$APP" >/dev/null
codesign --verify --deep --strict "$APP"

echo "Built $APP"
