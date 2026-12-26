#!/usr/bin/env bash
# Install Aura's .deb or .rpm on a clean distro as its package manager would, and start it from the
# menu's command as an ordinary user. Runs INSIDE a container with the packages mounted at /pkgs:
#
#   docker run --rm -v "$PWD/target/release/bundle/linux:/pkgs:ro" \
#     -v "$PWD/scripts/linux-packages-check.sh:/check.sh:ro" ubuntu:22.04 bash /check.sh
#
# Only what the test itself needs is installed besides the package, so a library the package forgot
# to ask for fails here. No FUSE in a container: this also covers the launcher's way around that.
set -uo pipefail
export DEBIAN_FRONTEND=noninteractive
{
  if command -v apt-get; then
    apt-get update -qq
    apt-get install -y --no-install-recommends /pkgs/*.deb xvfb xauth dbus dbus-x11 libgl1-mesa-dri
  elif command -v dnf; then
    dnf install -y /pkgs/*.rpm xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon mesa-dri-drivers
  else
    zypper --non-interactive in -y --allow-unsigned-rpm /pkgs/*.rpm xvfb-run xauth dbus-1 Mesa-dri
  fi
} > /tmp/install.log 2>&1 || { tail -30 /tmp/install.log; echo "FAIL: it does not install"; exit 1; }

useradd -m listener 2>/dev/null
su listener -c 'cd && exec timeout 80 dbus-run-session -- xvfb-run -a -s "-screen 0 1280x800x24" aura-app' \
  > /tmp/run.log 2>&1 &
for _ in $(seq 80); do
  grep -q 'webview Mozilla/5\.0' /tmp/run.log && break
  kill -0 $! 2>/dev/null || break
  sleep 1
done
NAME="$(. /etc/os-release; echo "$PRETTY_NAME")"
if ! grep -q 'webview Mozilla/5\.0' /tmp/run.log; then
  grep -v dbus-daemon /tmp/run.log | tail -40
  echo "FAIL: $NAME, installed but the window never came up"; exit 1
fi
[ -x /home/listener/.local/share/aura-app/aura.AppImage ] || { echo "FAIL: no copy that can update itself"; exit 1; }
echo "PASS: $NAME, installed and opened"
