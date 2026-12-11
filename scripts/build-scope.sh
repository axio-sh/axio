#!/usr/bin/env bash
# Decide whether a pull request builds its release artifacts.
#
# Usage: build-scope.sh <base-revision> <head-revision>
#
# ci builds, lints and tests every change to code on Linux, macOS and
# Windows, so the release build on a pull request adds only what ci does not
# do: release builds for each target, and the files that make them. It runs
# when one of those changes:
#   - the Cargo manifests, the lockfile, the toolchain, cargo config and
#     build scripts;
#   - the workflows that build and publish (pr-build, build-binaries,
#     release, dev-release) and the check they run (e2e/dev-release.sh);
#   - the installers and the version and formula scripts;
#   - ci.yml, whose coverage is why a source change skips the build;
#   - this script.
# Set BUILD_REQUESTED to a reason to build anyway (the ci:build label).
# Main builds every commit through dev-release, and releases build too.
#
# Not built on a pull request: a source change that only a release build
# for one target compiles (cfg on windows and not(debug_assertions), or on
# musl). dev-release builds it on main, and a red build there publishes
# nothing; the owner chose that over building every pull request.
#
# pr-build.yml runs the base branch's copy, so a pull request cannot change
# the rule for its own run.
#
# Prints the reasons and writes build=true|false to $GITHUB_OUTPUT. Exits
# non-zero when a revision or the diff cannot be read.
set -euo pipefail

if [ "$#" -ne 2 ]; then
  printf 'usage: %s <base-revision> <head-revision>\n' "$0" >&2
  exit 2
fi
base=$1 head=$2

for revision in "$base" "$head"; do
  if ! git rev-parse --verify --quiet "$revision^{commit}" > /dev/null; then
    printf 'error: cannot read revision %s\n' "$revision" >&2
    exit 1
  fi
done

reasons=()
if [ -n "${BUILD_REQUESTED:-}" ]; then
  reasons+=("$BUILD_REQUESTED")
fi

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
if ! git -c core.quotePath=false diff --name-only --no-renames -z "$base" "$head" > "$tmp"; then
  printf 'error: git diff %s %s failed\n' "$base" "$head" >&2
  exit 1
fi

while IFS= read -r -d '' path; do
  case $path in
    Cargo.toml | Cargo.lock | */Cargo.toml | rust-toolchain.toml | .cargo/* | build.rs | */build.rs | \
      .github/workflows/pr-build.yml | .github/workflows/build-binaries.yml | \
      .github/workflows/release.yml | .github/workflows/dev-release.yml | e2e/dev-release.sh | \
      .github/workflows/ci.yml | \
      scripts/get.sh | scripts/get.ps1 | scripts/formula.sh | scripts/dev-version.sh | \
      scripts/build-scope.sh)
      reasons+=("$path") ;;
  esac
done < "$tmp"

build=false
if [ "${#reasons[@]}" -gt 0 ]; then
  build=true
  printf 'build needed:\n'
  printf '  %s\n' "${reasons[@]}"
else
  printf 'No build input changed; ci builds and tests the code. Add the ci:build label to build anyway.\n'
fi
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  if [ "$build" = true ]; then
    { printf '### Release artifacts built\n\n'; printf -- '- %s\n' "${reasons[@]}"; } >> "$GITHUB_STEP_SUMMARY"
  else
    printf 'No build input changed; release artifacts not built. Add the ci:build label to build anyway.\n' >> "$GITHUB_STEP_SUMMARY"
  fi
fi
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  printf 'build=%s\n' "$build" >> "$GITHUB_OUTPUT"
fi
