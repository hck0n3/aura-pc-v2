#!/usr/bin/env bash
# Publish the current branch as a beta that Aura installs by itself.
#
# Creates a public prerelease for the version in src-tauri/tauri.conf.json and starts the Linux and
# Windows builds. When both are attached, the workflows move the `beta` pointer, and installs with
# "Beta versions" on are offered it. Nothing is ever marked Latest, so nobody else is.
#
# Needs no signing key and no main branch, unlike scripts/release.sh: the key stays in the repo
# secrets and the builds run from this branch. Only REST calls, so it works with any gh token.
#
# The owner decides when a beta is published. Running this is publishing.
#
# Usage:  scripts/publish-beta.sh notes.md [--yes]     without --yes it only checks and says what it would do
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
! grep -qxF "$TAG" <<<"$TAGS" || die "$TAG is already published. Bump the version"
# `sort -V` puts a release before its own betas, so the release is given a suffix that sorts last.
rank() { sed -n 's/^v\([0-9][^-]*\)$/\1-zz/p; s/^v\([0-9].*-.*\)$/\1/p'; }
TOP="$( (echo "$TAGS"; echo "$TAG") | rank | sort -V | tail -1)"
[ "$TOP" = "$VERSION" ] || die "$VERSION is not above ${TOP%-zz}, so nobody would be offered it"

echo "beta $TAG from $BRANCH ($SHA)"
[ "${2:-}" = "--yes" ] || { echo "checks passed; add --yes to publish"; exit 0; }

# The pointer installs read (BETA_MANIFEST in commands.rs). Made once, the workflows fill it.
if ! grep -qx beta <<<"$TAGS"; then
  gh api -X POST "repos/$REPO/releases" -f tag_name=beta -f target_commitish=main -f name="Beta channel" \
    -f body="Holds the file Aura reads to find the newest beta. Nothing to download here." \
    -F prerelease=true -f make_latest=false --jq '"created " + .html_url'
fi
gh api -X POST "repos/$REPO/releases" -f tag_name="$TAG" -f target_commitish="$SHA" -f name="$TAG" \
  -F body=@"$NOTES_FILE" -F prerelease=true -f make_latest=false --jq '"created " + .html_url'
for w in linux windows; do
  gh api -X POST "repos/$REPO/actions/workflows/$w-release.yml/dispatches" -f ref="$BRANCH" -f "inputs[tag]=$TAG"
  echo "started $w-release.yml"
done
