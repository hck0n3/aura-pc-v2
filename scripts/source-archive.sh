#!/usr/bin/env bash
# Pack the source of the app being built, to be handed over next to its installers (GPL-3.0 §6).
#
# It holds the tracked files as they are on disk, so the player-cipher table a release bakes in is the
# one in the binary, and never a file git ignores: signing keys, lastfm.keys and local notes stay out.
#
# Usage:  scripts/source-archive.sh [out-dir]     prints the path of the archive
set -euo pipefail
OUT="${1:-target/release/bundle/source}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
cd "$(dirname "$0")/.."

VERSION="$(jq -r .version src-tauri/tauri.conf.json)"
NAME="aura_${VERSION}_source"

# A throwaway index: what the caller has staged is left alone.
GIT_INDEX_FILE="$(mktemp -u)"
export GIT_INDEX_FILE
trap 'rm -f "$GIT_INDEX_FILE"' EXIT
git read-tree HEAD
git add --update .
git archive --format=tar --prefix="$NAME/" "$(git write-tree)" | gzip -9n > "$OUT/$NAME.tar.gz"
echo "$OUT/$NAME.tar.gz"
