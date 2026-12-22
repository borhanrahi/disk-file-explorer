#!/usr/bin/env bash
# Build Linux packages for RustEx: .deb (Debian/Ubuntu/Mint),
# .rpm (Fedora/RHEL/openSUSE), .AppImage (any distro) and a .tar.gz.
# Run from the repo root: bash packaging/linux/build-packages.sh <version> [binary] [outdir]
set -euo pipefail

VERSION="${1:?usage: build-packages.sh <version> [binary] [outdir]}"
BIN="${2:-target/release/rustex}"
OUT="${3:-dist}"
ARCH="x86_64"
APP="rustex"
DESKTOP="packaging/linux/${APP}.desktop"
ICON="assets/logo/rustex-app-icon.svg"
PNG_ICON="assets/logo/variants/icon-256.png"
ROOT="$(pwd)"

mkdir -p "$OUT" "$OUT/.pkg"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# AppStream metadata, installed next to the desktop file so software centres
# can show the app instead of warning about missing metadata. appstreamcli
# wants a reverse-DNS id and a file named after it.
APPDATA_ID="com.github.borhanrahi.RustEx"
APPDATA_NAME="$APPDATA_ID.metainfo.xml"
APPDATA="$TMP/$APPDATA_NAME"
cat > "$APPDATA" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>$APPDATA_ID</id>
  <name>RustEx</name>
  <summary>Native file manager and disk toolkit</summary>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT</project_license>
  <description>
    <p>A fast native file manager with a disk analyzer, junk cleaner, uninstaller, archive browsing and a media player in the same window.</p>
  </description>
  <launchable type="desktop-id">$APP.desktop</launchable>
  <url type="homepage">https://github.com/borhanrahi/rustex</url>
  <url type="bugtracker">https://github.com/borhanrahi/rustex/issues</url>
  <developer id="com.github.borhanrahi">
    <name>Borhan Uddin</name>
  </developer>
  <content_rating type="oars-1.1"/>
  <releases>
    <release version="$VERSION" date="$(date +%F)"/>
  </releases>
</component>
EOF

# --- .deb --------------------------------------------------------------------
DEB="$TMP/deb"
mkdir -p "$DEB/DEBIAN" "$DEB/usr/bin" "$DEB/usr/share/applications" \
    "$DEB/usr/share/icons/hicolor/scalable/apps" "$DEB/usr/share/metainfo"
install -m755 "$BIN" "$DEB/usr/bin/$APP"
install -m644 "$DESKTOP" "$DEB/usr/share/applications/$APP.desktop"
install -m644 "$ICON" "$DEB/usr/share/icons/hicolor/scalable/apps/$APP.svg"
install -m644 "$APPDATA" "$DEB/usr/share/metainfo/$APPDATA_NAME"
cat > "$DEB/DEBIAN/control" <<EOF
Package: $APP
Version: $VERSION
Section: utils
Priority: optional
Architecture: amd64
Installed-Size: $(du -sk "$DEB/usr" | cut -f1)
Depends: libc6, libxkbcommon0, libwayland-client0, libxcb1, libfontconfig1, libfreetype6, libvulkan1
Maintainer: RustEx <noreply@users.noreply.github.com>
Description: Native file explorer, disk analyzer and media hub
 A desktop file explorer with disk analyzer, storage tools and a media player.
EOF
dpkg-deb --build --root-owner-group "$DEB" "$OUT/${APP}_${VERSION}_amd64.deb"

# --- .rpm --------------------------------------------------------------------
if command -v rpmbuild >/dev/null 2>&1; then
    RPMTOP="$TMP/rpm"
    mkdir -p "$RPMTOP/BUILD" "$RPMTOP/RPMS" "$RPMTOP/SOURCES" "$RPMTOP/SPECS" "$RPMTOP/SRPMS"
    cat > "$RPMTOP/SPECS/$APP.spec" <<EOF
%define debug_package %{nil}
Name: $APP
Version: $VERSION
Release: 1
Summary: Native file explorer, disk analyzer and media hub
License: MIT
BuildArch: x86_64
AutoReqProv: no
%description
A desktop file explorer with disk analyzer, storage tools and a media player.
%install
install -Dm755 "$ROOT/$BIN" %{buildroot}/usr/bin/$APP
install -Dm644 "$ROOT/$DESKTOP" %{buildroot}/usr/share/applications/$APP.desktop
install -Dm644 "$ROOT/$ICON" %{buildroot}/usr/share/icons/hicolor/scalable/apps/$APP.svg
install -Dm644 "$APPDATA" %{buildroot}/usr/share/metainfo/$APPDATA_NAME
%files
/usr/bin/$APP
/usr/share/applications/$APP.desktop
/usr/share/icons/hicolor/scalable/apps/$APP.svg
/usr/share/metainfo/$APPDATA_NAME
EOF
    rpmbuild --define "_topdir $RPMTOP" -bb "$RPMTOP/SPECS/$APP.spec"
    cp "$RPMTOP"/RPMS/x86_64/*.rpm "$OUT/"
fi

# --- .tar.gz -----------------------------------------------------------------
STAGE="$TMP/tar"
mkdir -p "$STAGE/$APP"
install -m755 "$BIN" "$STAGE/$APP/$APP"
install -m644 "$DESKTOP" "$STAGE/$APP/$APP.desktop"
install -m644 "$ICON" "$STAGE/$APP/$APP.svg"
tar -C "$STAGE" -czf "$OUT/${APP}-linux-x64.tar.gz" "$APP"

# --- .AppImage ---------------------------------------------------------------
TOOL_DIR="$TMP/tool"
mkdir -p "$TOOL_DIR" "$TMP/AppDir/usr/bin" "$TMP/AppDir/usr/share/applications" \
    "$TMP/AppDir/usr/share/icons/hicolor/scalable/apps" "$TMP/AppDir/usr/share/metainfo"
APPDIR="$TMP/AppDir"
install -m755 "$BIN" "$APPDIR/usr/bin/$APP"
install -m644 "$DESKTOP" "$APPDIR/$APP.desktop"
# AppStream looks for the launchable desktop file under usr/share/applications.
install -m644 "$DESKTOP" "$APPDIR/usr/share/applications/$APP.desktop"
install -m644 "$ICON" "$APPDIR/$APP.svg"
install -m644 "$APPDATA" "$APPDIR/usr/share/metainfo/$APPDATA_NAME"
# .DirIcon must be a real raster icon, not a renamed SVG copy.
install -m644 "$PNG_ICON" "$APPDIR/.DirIcon"
install -m644 "$PNG_ICON" "$APPDIR/$APP.png"
ln -sf "usr/bin/$APP" "$APPDIR/AppRun"
APPIMAGE_TOOL="$TOOL_DIR/appimagetool-x86_64.AppImage"
curl -fsSL -o "$APPIMAGE_TOOL" \
    "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
chmod +x "$APPIMAGE_TOOL"
ARCH=x86_64 "$APPIMAGE_TOOL" --appimage-extract-and-run "$APPDIR" \
    "$OUT/RustEx-${VERSION}-${ARCH}.AppImage"

rmdir "$OUT/.pkg" 2>/dev/null || true
ls -lh "$OUT"/${APP}_*.deb "$OUT"/*.rpm "$OUT"/*.tar.gz "$OUT"/*.AppImage
