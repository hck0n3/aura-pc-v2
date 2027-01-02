#!/usr/bin/env bash
# Let the AppImage start on distros older than the one it was built on.
#
# The bundle needs glibc 2.39 (Ubuntu 24.04), so on Linux Mint 21, Ubuntu 22.04, Debian 12 or
# RHEL 9 the loader refused it and, started from the desktop, nothing happened at all. Building on
# something older is not the way out: see the FreeType note at the top of linux-release.yml.
#
# So glibc travels too, in usr/lib/compat/, with its own loader. AppRun uses it only where the host's
# glibc is older than ours. Everywhere else nothing changes: a host newer than us has a Mesa that
# needs the host's own glibc, and a newer glibc runs older libraries but never the reverse.
#
#   - glibc and its loader only work as a pair, and an executable names the *host's* loader, so ours
#     is run by hand: `ld-linux --library-path … aura-app`. The path is given that way and not in
#     LD_LIBRARY_PATH because children inherit the variable: the host's xdg-open would get our glibc
#     under the host's loader and crash.
#   - The processes WebKit and GStreamer start get the same treatment from a two-line shell wrapper
#     in place of each binary, the real one next to it as *.bin.
#   - The libraries that normally have to be the host's (HOST_BASELINE in fix-appdir-tls.sh) come
#     from here on such a host, because there ours are the newer ones and it is the host's Mesa that
#     has to live with them. Its driver stack (GL, EGL, gbm, drm) is still the host's: it has to
#     match the kernel and the graphics card.
#
# Usage: scripts/bundle-compat-libs.sh <AppDir>     (called by fix-appdir-tls.sh, before it repacks)
set -euo pipefail
APPDIR="$(readlink -f "$1")"
COMPAT="$APPDIR/usr/lib/compat"
LIBDIR=/usr/lib/x86_64-linux-gnu
GLIBC="$(getconf GNU_LIBC_VERSION | cut -d' ' -f2)"
mkdir -p "$COMPAT"

for lib in ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libmvec.so.1 libresolv.so.2 libpthread.so.0 \
  libdl.so.2 librt.so.1 libutil.so.1 libanl.so.1 \
  libstdc++.so.6 libgcc_s.so.1 libwayland-client.so.0 libxkbcommon.so.0 libfreetype.so.6 \
  libharfbuzz.so.0 libfontconfig.so.1 libfribidi.so.0 libexpat.so.1 libz.so.1 libasound.so.2 \
  libusb-1.0.so.0 libcom_err.so.2 libgpg-error.so.0 libX11.so.6 libX11-xcb.so.1 libxcb.so.1 \
  libxcb-dri3.so.0; do
  [ -e "$LIBDIR/$lib" ] || { echo "$lib is not on the build host"; exit 1; }
  cp -L "$LIBDIR/$lib" "$COMPAT/$lib"
done
# The one part of the driver stack with a spare: WebKit will not even load without a function libgbm
# gained in Mesa 21.1 (Ubuntu 20.04 has 21.2, but Debian 11 and early 20.04 installs do not). Ours
# finds no driver of its own there, so WebKit draws without the GPU, which beats not starting.
mkdir -p "$COMPAT/gbm"
cp -L "$LIBDIR/libgbm.so.1" "$COMPAT/gbm/libgbm.so.1"
chmod +x "$COMPAT/ld-linux-x86-64.so.2"
echo "==> bundled glibc $GLIBC and $(find "$COMPAT" -name '*.so*' | wc -l) libraries for older distros"

wrapped=0
for bin in "$APPDIR"/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/WebKit*Process \
  "$APPDIR"/usr/bin/gst-plugin-scanner; do
  [ -e "$bin" ] || { echo "no $bin: did the bundle's layout change?"; exit 1; }
  wrapped=$((wrapped + 1))
  [ -e "$bin.bin" ] && continue
  mv "$bin" "$bin.bin"
  cat > "$bin" <<'SH'
#!/bin/sh
[ -z "$AURA_COMPAT_LIBS" ] || exec "$APPDIR/usr/lib/compat/ld-linux-x86-64.so.2" --library-path "$AURA_COMPAT_LIBS" "$0.bin" "$@"
exec "$0.bin" "$@"
SH
  chmod +x "$bin"
done
[ "$wrapped" -ge 3 ] || { echo "only $wrapped helper programs found, expected WebKit's two and GStreamer's"; exit 1; }

HOOK="$APPDIR/apprun-hooks/linuxdeploy-plugin-gtk.sh"
grep -q AURA_COMPAT_LIBS "$HOOK" || { sed "s/@GLIBC@/$GLIBC/g" >> "$HOOK" <<'EOS'

# Aura: a host whose glibc is older than the one this was built with runs on ours instead
# (scripts/bundle-compat-libs.sh). No answer at all means no glibc (Alpine, Void musl): ours too.
unset AURA_COMPAT_LIBS
_host="$( (getconf GNU_LIBC_VERSION || ldd --version) 2>/dev/null | head -n1 | grep -oE '[0-9]+\.[0-9]+' | tail -n1 || true)"
if [ "$(printf '%s\n' "${_host:-0}" "@GLIBC@" | sort -V | head -n1)" != "@GLIBC@" ]; then
  # What the gnutls block above put there would reach the host's programs. It goes in ours below.
  case "${LD_LIBRARY_PATH:-}" in
    "$APPDIR"*:*) export LD_LIBRARY_PATH="${LD_LIBRARY_PATH#*:}" ;;
    "$APPDIR"*) unset LD_LIBRARY_PATH ;;
  esac
  AURA_COMPAT_LIBS="$APPDIR/usr/lib/compat:$APPDIR/usr/lib"
  cat /usr/lib/x86_64-linux-gnu/libgbm.so.1 /usr/lib64/libgbm.so.1 /usr/lib/libgbm.so.1 2>/dev/null |
    grep -c gbm_bo_create_with_modifiers2 >/dev/null || AURA_COMPAT_LIBS="$APPDIR/usr/lib/compat/gbm:$AURA_COMPAT_LIBS"
  # Our gnutls reads one trust store path (defect 6). Without it the host's own comes first, and
  # ours only fills in the libraries it does not have.
  [ -e /etc/ssl/certs/ca-certificates.crt ] ||
    AURA_COMPAT_LIBS="$AURA_COMPAT_LIBS:/usr/lib/x86_64-linux-gnu:/usr/lib64:/lib64"
  export AURA_COMPAT_LIBS="$AURA_COMPAT_LIBS:$APPDIR/usr/lib/gnutls-fallback:/usr/lib/x86_64-linux-gnu:/lib/x86_64-linux-gnu:/usr/lib64:/lib64:/usr/lib"
fi
unset _host
EOS
}

# AppRun.wrapped only exists to set LD_LIBRARY_PATH and start usr/bin/aura-app from usr/, which is
# where the bundled WebKit's relative paths begin.
APPRUN="$APPDIR/AppRun"
if ! grep -q AURA_COMPAT_LIBS "$APPRUN"; then
  grep -q '^exec "$this_dir"/AppRun.wrapped' "$APPRUN" || { echo "AppRun does not end as expected"; exit 1; }
  sed -i '/^exec "$this_dir"\/AppRun.wrapped/i \
if [ -n "${AURA_COMPAT_LIBS:-}" ]; then\
  export APPDIR AURA_APPRUN="$this_dir/AppRun"\
  cd "$this_dir/usr"\
  exec lib/compat/ld-linux-x86-64.so.2 --library-path "$AURA_COMPAT_LIBS" "$this_dir/usr/bin/aura-app" "$@"\
fi\
' "$APPRUN"
fi
echo "==> AppRun falls back to the bundled glibc below $GLIBC"
