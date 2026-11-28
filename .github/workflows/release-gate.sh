#!/usr/bin/env bash
# Release gate (audit #2 SUP2-03 + R4). Runs first in release.yml; every
# other job needs it. On a tag ref it fails unless
#   1. the tagged commit is an ancestor of (or equal to) origin/main, and
#   2. the tag is exactly v + the [package] version in Cargo.toml.
# A non-tag ref (workflow_dispatch dry run on a branch) passes: it builds
# but never attests (SUP2-01) and never publishes.
# Inputs (GitHub provides them): GITHUB_REF_TYPE, GITHUB_REF_NAME, GITHUB_SHA.
set -euo pipefail

ref_type=${GITHUB_REF_TYPE:?}
tag=${GITHUB_REF_NAME:?}
sha=${GITHUB_SHA:?}

if [ "$ref_type" != tag ]; then
  echo "gate: $ref_type '$tag' is not a tag: dry run, no attest, no publish"
  exit 0
fi

# 1. tag on main
git fetch --no-tags origin +refs/heads/main:refs/remotes/origin/main
if ! git merge-base --is-ancestor "$sha" origin/main; then
  echo "gate: tag $tag -> $sha is not on origin/main; refusing to release" >&2
  exit 1
fi
echo "gate: $sha is on origin/main"

# 2. tag == v + Cargo.toml [package] version
ver=$(awk '
  /^\[/ { inpkg = ($0 == "[package]") ; next }
  inpkg && /^version[ ]*=/ { v=$0; sub(/^[^"]*"/,"",v); sub(/".*/,"",v); print v; exit }
' Cargo.toml)
if [ -z "$ver" ]; then
  echo "gate: no [package] version in Cargo.toml" >&2
  exit 1
fi
if [ "$tag" != "v$ver" ]; then
  echo "gate: tag $tag != v$ver (Cargo.toml version); refusing to release" >&2
  exit 1
fi
echo "gate: tag $tag matches Cargo.toml version $ver: OK"
