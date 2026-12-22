#!/usr/bin/env bash
# Build a macOS .app bundle and a .dmg disk image for RustEx.
# Run from the repo root: bash packaging/macos/bundle.sh <version> [binary] [outdir]
set -euo pipefail

VERSION="${1:?usage: bundle.sh <version> [binary] [outdir]}"
BIN="${2:-target/release/rustex}"
OUT="${3:-dist}"
APP_NAME="RustEx"
APP="rustex"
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
DMG="$ROOT/$OUT/RustEx-${VERSION}-macos-arm64.dmg"
TMP_DMG="$WORK/RustEx.dmg"
# hdiutil occasionally reports "Resource busy" on CI runners while the
# previous disk-image helper is still draining; detach and retry.
hdiutil detach "/Volumes/$APP_NAME" >/dev/null 2>&1 || true
for attempt in 1 2 3; do
    if hdiutil create -volname "$APP_NAME" -srcfolder "$WORK/dmg-root" -ov \
        -format UDZO "$TMP_DMG"; then
        break
    fi
    echo "hdiutil create failed (attempt $attempt), retrying..." >&2
    if [ "$attempt" = 3 ]; then
        exit 1
    fi
    sleep 5
done
mv "$TMP_DMG" "$DMG"
ls -lh "$DMG"
