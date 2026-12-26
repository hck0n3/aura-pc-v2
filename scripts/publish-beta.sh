#!/usr/bin/env bash
# Publish the current branch as a beta that Aura installs by itself.
#
# The Linux build creates a public prerelease for the version in src-tauri/tauri.conf.json, then it
# and the Windows build attach their files. When both are there, the workflows move the `beta`
# pointer (macOS joins when its build ends), and installs with "Beta versions" on are offered it.
# Nothing is ever marked Latest, so nobody else is.
#
# Needs no signing key and no main branch, unlike scripts/release.sh: the key stays in the repo
# secrets and the builds run from this branch. Only REST calls, so it works with any gh token.
#
# The owner decides when a beta is published. Running this with --yes is publishing.
#
# Usage:  scripts/publish-beta.sh notes.md [--yes]     without --yes it only checks
set -euo pipefail
cd "$(dirname "$0")/.."
REPO="hck0n3/aura-pc-v2"
die() { echo "ERROR: $*" >&2; exit 1; }

NOTES_FILE="${1:-}"
[ -s "$NOTES_FILE" ] || die "usage: scripts/publish-beta.sh notes.md [--yes]"
VERSION="$(jq -r .version src-tauri/tauri.conf.json)"
TAG="v$VERSION"
[[ "$VERSION" == *-* ]] || die "$VERSION is not a beta. Releases go through scripts/release.sh"
[ "$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)" = "$VERSION" ] \
  || die "Cargo.toml and tauri.conf.json disagree on the version"
git diff --quiet HEAD || die "uncommitted changes"

BRANCH="$(git branch --show-current)"
SHA="$(git rev-parse HEAD)"
git fetch --quiet origin "$BRANCH"
[ "$SHA" = "$(git rev-parse FETCH_HEAD)" ] || die "$BRANCH is not pushed"

TAGS="$(gh api "repos/$REPO/releases?per_page=100" --jq '.[].tag_name')"
# `sort -V` puts a release before its own betas, so the release is given a suffix that sorts last.
rank() { sed -n 's/^v\([0-9][^-]*\)$/\1-zz/p; s/^v\([0-9].*-.*\)$/\1/p'; }
TOP="$( (echo "$TAGS"; echo "$TAG") | rank | sort -V | tail -1)"
[ "$TOP" = "$VERSION" ] || die "$VERSION is not above ${TOP%-zz}, so nobody would be offered it"

echo "beta $TAG from $BRANCH ($SHA)"
# The pointer installs read (BETA_MANIFEST in commands.rs). Made once by the owner, filled by the builds.
grep -qx beta <<<"$TAGS" || die "there is no prerelease tagged beta (RELEASING.md §8)"
if grep -qxF "$TAG" <<<"$TAGS"; then
  die "$TAG already exists. Bump the version, or start a failed build again by hand"
fi
[ "${2:-}" = "--yes" ] || { echo "checks passed; add --yes to publish"; exit 0; }

start() { # start <workflow> <more inputs as JSON>
  jq -n --arg r "$BRANCH" --arg t "$TAG" --argjson more "$2" '{ref: $r, inputs: ({tag: $t} + $more)}' \
    | gh api -X POST "repos/$REPO/actions/workflows/$1-release.yml/dispatches" --input -
  echo "started $1-release.yml"
}
start linux "$(jq -n --arg c "$SHA" --rawfile n "$NOTES_FILE" '{beta_commit: $c, notes: $n}')"
# Windows and macOS build from the tag, which the Linux run makes in its first seconds.
for _ in $(seq 30); do
  sleep 10
  [ "$(gh api "repos/$REPO/commits/$TAG" --jq .sha 2>/dev/null)" = "$SHA" ] && { start windows '{}'; start macos '{}'; exit 0; }
done
die "$TAG did not appear in five minutes: see the Linux run, then start windows-release.yml and macos-release.yml by hand with tag=$TAG"
