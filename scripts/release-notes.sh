#!/bin/sh
# Prints the CHANGELOG section for one version, and fails when the workspace
# Cargo.toml carries a different version or the section is missing.
#   sh scripts/release-notes.sh 0.1.0
# With --version it prints the workspace version instead of the notes, so
# that other scripts read Cargo.toml the same way.
#   sh scripts/release-notes.sh --version
set -eu
cd "$(dirname "$0")/.."
crate=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
if [ "${1:-}" = "--version" ]; then
  printf '%s\n' "$crate"
  exit 0
fi
version=${1:?usage: sh scripts/release-notes.sh X.Y.Z}
if [ "$crate" != "$version" ]; then
  echo "Cargo.toml says $crate, the tag says $version" >&2
  exit 1
fi
notes=$(awk -v v="$version" '
  index($0, "## [" v "]") == 1 { on = 1; next }
  on && /^## / { exit }
  on { print }
' CHANGELOG.md)
if [ -z "$(printf %s "$notes" | tr -d '[:space:]')" ]; then
  echo "CHANGELOG.md has no \"## [$version]\" section" >&2
  exit 1
fi
printf '%s\n' "$notes"
