#!/usr/bin/env bash
# Check the tools and settings Axio development relies on. Read-only, and
# safe for a shared terminal: it prints no tokens, names or addresses.
# Exit 1 only when Git is missing; every other tool is optional.
set -uo pipefail
cd "$(dirname "$0")/.."

report() { printf '%-14s %s\n' "$1" "$2"; }
if ! command -v git >/dev/null 2>&1; then
    report "Git" "not installed (required)"
    exit 1
fi
report "Git" "$(git --version | cut -d ' ' -f 3)"
if command -v just >/dev/null 2>&1; then
    report "just" "$(just --version | cut -d ' ' -f 2)"
else
    report "just" "not installed (optional)"
fi
if ! command -v gh >/dev/null 2>&1; then
    report "GitHub CLI" "not installed (needed by just pr)"
elif gh auth status --hostname github.com >/dev/null 2>&1; then
    report "GitHub CLI" "signed in to github.com"
else
    report "GitHub CLI" "not signed in, or GitHub is unreachable"
fi
channel=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
if ! command -v rustup >/dev/null 2>&1; then
    report "Rust $channel" "rustup not installed (needed by just check)"
elif RUSTUP_AUTO_INSTALL=0 rustup toolchain list 2>/dev/null \
    | awk -v c="$channel-" 'index($0, c) == 1 { found = 1 } END { exit !found }'; then
    report "Rust $channel" "installed"
else
    report "Rust $channel" "not installed (needed by just check)"
fi
case "$(git config user.email || true)" in
    *@users.noreply.github.com) report "Commit email" "GitHub no-reply: yes" ;;
    "") report "Commit email" "not set" ;;
    *) report "Commit email" "GitHub no-reply: no (see CONTRIBUTING.md)" ;;
esac
