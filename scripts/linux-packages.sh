#!/usr/bin/env bash
# Wrap the finished AppImage in a .deb and an .rpm, so Linux installs Aura with a double click.
#
# A browser saves the AppImage without permission to run, and then opening it does nothing. An
# installer has no such step, puts Aura in the menu and in "Open with", and names what the system
# has to bring. Tauri's own .deb and .rpm are not used: they link the system's WebKitGTK and mpv, so
# each only works on the distros that have the build host's versions, and neither can update itself.
#
# What gets installed is the very same AppImage, plus a launcher that keeps the person's own copy of
# it in ~/.local/share/aura-app. That copy is what runs, because the updater replaces the AppImage it
# was started from and could not write in /opt.
#
# Usage: scripts/linux-packages.sh <AppImage> <AppDir> <version> <out-dir>
set -euo pipefail
APPIMAGE="$(readlink -f "$1")"; APPDIR="$(readlink -f "$2")"; VERSION="$3"
mkdir -p "$4"; OUT="$(readlink -f "$4")"
# ~ sorts below everything in both formats: 1.6.0~rc.16 comes before 1.6.0.
PKGVER="${VERSION/-/\~}"
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT
ROOT="$WORK/root"
umask 022

install -Dm755 "$APPIMAGE" "$ROOT/opt/aura/aura.AppImage"
install -Dm644 LICENSE "$ROOT/usr/share/doc/aura/copyright"
mkdir -p "$ROOT/usr/bin" "$ROOT/usr/share/applications"
for size in 32 64 128 256 512; do
  icon="$APPDIR/usr/share/icons/hicolor/${size}x${size}/apps/aura-app.png"
  [ "$size" != 256 ] || icon="$APPDIR/usr/share/icons/hicolor/256x256@2/apps/aura-app.png"
  [ -e "$icon" ] || { echo "no icon at $icon"; exit 1; }
  # The @2 one is 512 pixels wide, and hicolor has a directory for exactly that.
  dir="${size}x${size}"; [ "$size" != 256 ] || dir="256x256@2"
  install -Dm644 "$icon" "$ROOT/usr/share/icons/hicolor/$dir/apps/aura-app.png"
done
sed -e 's/^Name=.*/Name=Aura Hi-Res/' -e '/^X-AppImage/d' \
  "$APPDIR/usr/share/applications/aura.desktop" > "$ROOT/usr/share/applications/aura.desktop"
grep -q '^Exec=aura-app %F$' "$ROOT/usr/share/applications/aura.desktop" || { echo "unexpected Exec in aura.desktop"; exit 1; }

sed "s/@VERSION@/$VERSION/" > "$ROOT/usr/bin/aura-app" <<'SH'
#!/bin/sh
# Starts the person's own copy of Aura, which updates itself. See scripts/linux-packages.sh.
packaged=/opt/aura/aura.AppImage
dir="${XDG_DATA_HOME:-$HOME/.local/share}/aura-app"
own="$dir/aura.AppImage"

# First start, or a package installed since: take the packaged one. Otherwise leave the copy alone,
# it may have updated itself past the package.
if [ ! -x "$own" ] || [ "$(cat "$dir/package-version" 2>/dev/null)" != "@VERSION@" ]; then
  if mkdir -p "$dir" && cp "$packaged" "$own.$$" && chmod 755 "$own.$$" && mv -f "$own.$$" "$own"; then
    echo "@VERSION@" > "$dir/package-version"
  else
    rm -f "$own.$$"
    own="$packaged" # a full disk or a read-only home: run it all the same, without updates
  fi
fi

# An AppImage mounts itself with FUSE. Where that is not possible it can unpack itself instead.
if [ ! -w /dev/fuse ] || ! { command -v fusermount3 || command -v fusermount; } >/dev/null; then
  export APPIMAGE_EXTRACT_AND_RUN=1
fi
exec "$own" "$@"
SH
chmod 755 "$ROOT/usr/bin/aura-app"

SUMMARY="Aura Hi-Res, reproductor de música"
DESCRIPTION="Tu música de YouTube Music y la de tu computadora, sincronizada con Aura en tu teléfono."

# The libraries the bundle leaves to the system (HOST_BASELINE in fix-appdir-tls.sh). Every desktop
# has them; naming them is what gets the odd missing one installed.
mkdir -p "$ROOT/DEBIAN"
cat > "$ROOT/DEBIAN/control" <<CONTROL
Package: aura
Version: $PKGVER
Architecture: amd64
Maintainer: hck0n3 <hck0n3@users.noreply.github.com>
Installed-Size: $(du -sk "$ROOT" | cut -f1)
Depends: fuse3 | fuse, ca-certificates, libgl1, libegl1, libgles2, libgbm1, libwayland-client0, libxkbcommon0, libx11-xcb1, libxcb-dri3-0, libfontconfig1, libfreetype6, libharfbuzz0b, libfribidi0, libasound2t64 | libasound2, libusb-1.0-0, libgpg-error0, libcom-err2, libdrm2, libexpat1, zlib1g, libx11-6, libxcb1, libstdc++6
Recommends: xdg-utils
Section: sound
Priority: optional
Homepage: https://hck0n3.github.io/aura-pc-v2/
Description: $SUMMARY
 $DESCRIPTION
CONTROL
# Not compressed again: the AppImage already is.
dpkg-deb --root-owner-group -Znone --build "$ROOT" "$OUT/aura_${VERSION}_amd64.deb" >/dev/null
rm -rf "$ROOT/DEBIAN"

cat > "$WORK/aura.spec" <<SPEC
Name: aura
Version: $PKGVER
Release: 1
Summary: $SUMMARY
License: GPL-3.0-or-later
URL: https://hck0n3.github.io/aura-pc-v2/
AutoReqProv: no
Requires: fuse3
Requires: ca-certificates
$(for lib in libGL.so.1 libEGL.so.1 libGLESv2.so.2 libgbm.so.1 libwayland-client.so.0 libxkbcommon.so.0 libX11-xcb.so.1 \
  libxcb-dri3.so.0 libfontconfig.so.1 libfreetype.so.6 libharfbuzz.so.0 libfribidi.so.0 libasound.so.2 \
  libusb-1.0.so.0 libgpg-error.so.0 libcom_err.so.2 libdrm.so.2 libexpat.so.1 libz.so.1 libX11.so.6 \
  libxcb.so.1 libstdc++.so.6; do echo "Requires: $lib()(64bit)"; done)
%description
$DESCRIPTION
%files
%dir /opt/aura
/opt/aura/aura.AppImage
/usr/bin/aura-app
/usr/share/applications/aura.desktop
/usr/share/icons/hicolor/*/apps/aura-app.png
%doc /usr/share/doc/aura
SPEC
# No strip, no build-id links, no repacking: the payload is one finished file.
rpmbuild -bb --quiet --target x86_64 --buildroot "$ROOT" \
  --define "_topdir $WORK/rpm" --define "_rpmdir $OUT" --define "_build_name_fmt aura_${VERSION}_x86_64.rpm" \
  --define "_binary_payload w1.gzdio" --define "_build_id_links none" \
  --define "__os_install_post %{nil}" --define "debug_package %{nil}" "$WORK/aura.spec"
ls -l "$OUT/aura_${VERSION}_amd64.deb" "$OUT/aura_${VERSION}_x86_64.rpm"
