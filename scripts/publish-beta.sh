#!/usr/bin/env bash
# Publish the current branch as a beta that Aura installs by itself.
#
# Starts the Linux and Windows builds for a public prerelease of the version in
# src-tauri/tauri.conf.json. When both are attached, the workflows move the `beta` pointer, and
# installs with "Beta versions" on are offered it. Nothing is ever marked Latest, so nobody else is.
#
# The owner creates the prerelease in the browser: Claude's sessions are not allowed to create
# releases. While one is missing, this prints links with the form already filled in. Run it again
# once they are published.
#
# Needs no signing key and no main branch, unlike scripts/release.sh: the key stays in the repo
# secrets and the builds run from this branch. Only REST calls, so it works with any gh token.
#
# The owner decides when a beta is published. Running this is publishing.
#
# Usage:  scripts/publish-beta.sh notes.md [--yes]     without --yes it checks, and prints the links if needed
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
link() { # link <tag> <target> <title> <body>
  jq -rn --arg r "$REPO" --arg t "$1" --arg b "$2" --arg n "$3" --arg d "$4" \
    '"https://github.com/\($r)/releases/new?prerelease=1&tag=\($t|@uri)&target=\($b|@uri)&title=\($n|@uri)&body=\($d|@uri)"'
}
MISSING=0
# The pointer installs read (BETA_MANIFEST in commands.rs). Made once, the workflows fill it.
if ! grep -qx beta <<<"$TAGS"; then
  MISSING=1
  echo "the owner has to publish the beta channel, only once:"
  link beta main "Beta channel" "Holds the file Aura reads to find the newest beta. Nothing to download here."
fi
if ! grep -qxF "$TAG" <<<"$TAGS"; then
  MISSING=1
  echo "the owner has to publish $TAG (nobody may push to $BRANCH until then):"
  link "$TAG" "$BRANCH" "$TAG" "$(cat "$NOTES_FILE")"
fi
[ "$MISSING" = 0 ] || { echo "nothing started; run this again once they are published"; exit 0; }

# A person filled in that form, so check what came out of it.
for t in beta "$TAG"; do
  [ "$(gh api "repos/$REPO/releases/tags/$t" --jq '.prerelease and (.draft | not)')" = true ] \
    || die "$t is not marked as a prerelease"
done
[ "$(gh api "repos/$REPO/commits/$TAG" --jq .sha)" = "$SHA" ] || die "$TAG does not point at $SHA"
[ "$(gh api "repos/$REPO/releases/tags/$TAG" --jq '.assets | length')" = 0 ] \
  || die "$TAG already has files. Bump the version, or start a failed build again by hand"
[ "${2:-}" = "--yes" ] || { echo "checks passed; add --yes to start the builds"; exit 0; }

for w in linux windows; do
  gh api -X POST "repos/$REPO/actions/workflows/$w-release.yml/dispatches" -f ref="$BRANCH" -f "inputs[tag]=$TAG"
  echo "started $w-release.yml"
done
