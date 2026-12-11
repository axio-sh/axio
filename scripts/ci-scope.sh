#!/usr/bin/env bash
# Decide whether a pull request needs the macOS jobs.
#
# Usage: ci-scope.sh <base-revision> <head-revision>
#
# Linux runs every check on every change to code. macOS runs only when a
# change can behave differently there:
#   - a changed line, before or after the change, inside a Rust item or block
#     gated on the platform (cfg on target_os, target_family, target_vendor,
#     unix or windows; std::env::consts), see ci-scope-rust.py, so removing a
#     branch counts too; or a Python file that reads the platform
#     (sys.platform, platform.system, os.name);
#   - the terminal interface (crates/axio-tui) or the terminal checks (e2e/),
#     which drive a real pty;
#   - build inputs (Cargo.toml, Cargo.lock, rust-toolchain.toml, build.rs);
#   - the installers, which run on the macOS shell and BSD tools;
#   - this script or the workflow that uses it.
# Set MACOS_REQUESTED to a reason to force the macOS jobs.
#
# Prints the reasons and writes macos=true|false to $GITHUB_OUTPUT. Exits
# non-zero when a revision or the diff cannot be read, so ci fails rather
# than skipping macOS without having looked.
set -euo pipefail

if [ "$#" -ne 2 ]; then
  printf 'usage: %s <base-revision> <head-revision>\n' "$0" >&2
  exit 2
fi
base=$1 head=$2

for revision in "$base" "$head"; do
  if ! git rev-parse --verify --quiet "$revision^{commit}" > /dev/null; then
    printf 'error: cannot read revision %s; cannot decide whether macOS is needed\n' "$revision" >&2
    exit 1
  fi
done

reasons=()
need() { reasons+=("$1"); }

if [ -n "${MACOS_REQUESTED:-}" ]; then
  need "$MACOS_REQUESTED"
fi

python_platform='sys\.platform|platform\.system|os\.name'

# Matches either side of the change, so removing a platform branch counts.
has_platform_code() {
  { git show "$head:$1" 2> /dev/null || true; git show "$base:$1" 2> /dev/null || true; } | grep -Eq "$2"
}

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
if ! git -c core.quotePath=false diff --name-only --no-renames -z "$base" "$head" > "$tmp"; then
  printf 'error: git diff %s %s failed; cannot decide whether macOS is needed\n' "$base" "$head" >&2
  exit 1
fi

while IFS= read -r -d '' path; do
  case $path in
    .github/workflows/ci.yml | scripts/ci-scope.sh)
      need "$path: the ci jobs changed" ;;
    Cargo.toml | Cargo.lock | rust-toolchain.toml | */Cargo.toml | */build.rs | .cargo/*)
      need "$path: build input changed" ;;
    crates/axio-tui/*)
      need "$path: terminal interface changed" ;;
    e2e/*)
      need "$path: terminal checks changed" ;;
    scripts/get.sh | scripts/get.ps1 | scripts/formula.sh)
      need "$path: installer changed" ;;
    *.rs)
      if python3 -I "$(dirname "$0")/ci-scope-rust.py" "$base" "$head" "$path"; then
        need "$path: changes a platform-specific item or block"
      else
        status=$?
        if [ "$status" -ne 1 ]; then
          printf 'error: could not read %s; cannot decide whether macOS is needed\n' "$path" >&2
          exit 1
        fi
      fi ;;
    *.py)
      if has_platform_code "$path" "$python_platform"; then
        need "$path: has a platform branch"
      fi ;;
  esac
done < "$tmp"

macos=false
if [ "${#reasons[@]}" -gt 0 ]; then
  macos=true
  printf 'macOS jobs needed:\n'
  printf '  %s\n' "${reasons[@]}"
else
  printf 'No change that can behave differently on macOS; macOS jobs skipped.\n'
fi
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  if [ "$macos" = true ]; then
    { printf '### macOS jobs run\n\n'; printf -- '- %s\n' "${reasons[@]}"; } >> "$GITHUB_STEP_SUMMARY"
  else
    printf 'No change that can behave differently on macOS; macOS jobs skipped.\n' >> "$GITHUB_STEP_SUMMARY"
  fi
fi
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  printf 'macos=%s\n' "$macos" >> "$GITHUB_OUTPUT"
fi
