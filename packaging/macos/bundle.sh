#!/usr/bin/env bash
# Build a macOS .app bundle and a .dmg disk image for Disk File Explorer.
# Run from the repo root: bash packaging/macos/bundle.sh <version> [binary] [outdir]
set -euo pipefail

VERSION="${1:?usage: bundle.sh <version> [binary] [outdir]}"
BIN="${2:-target/release/disk-file-explorer}"
OUT="${3:-dist}"
APP_NAME="Disk File Explorer"
APP="disk-file-explorer"
ROOT="$(pwd)"

mkdir -p "$OUT"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

BUNDLE="$WORK/dmg-root/${APP_NAME}.app"
mkdir -p "$BUNDLE/Contents/MacOS" "$BUNDLE/Contents/Resources"
install -m755 "$BIN" "$BUNDLE/Contents/MacOS/$APP"
sed "s/__VERSION__/${VERSION}/g" "$ROOT/packaging/macos/Info.plist.in" > "$BUNDLE/Contents/Info.plist"

# Ad-hoc sign so Apple silicon accepts the bundle (no Apple Developer ID).
if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$BUNDLE" >/dev/null 2>&1 || true
fi

ln -s /Applications "$WORK/dmg-root/Applications"
hdiutil create -volname "$APP_NAME" -srcfolder "$WORK/dmg-root" -ov -format UDZO \
    "$ROOT/$OUT/DiskFileExplorer-${VERSION}-macos-arm64.dmg"
ls -lh "$ROOT/$OUT/DiskFileExplorer-${VERSION}-macos-arm64.dmg"
