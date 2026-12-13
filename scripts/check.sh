#!/usr/bin/env bash
# Check formatting, lint and tests for the whole Cargo workspace with the
# pinned toolchain, stopping at the first failure with its exit status.
# It never rewrites files or installs toolchains. GitHub Actions remains
# authoritative for cross-platform results and merging.
set -euo pipefail
cd "$(dirname "$0")/.."

channel=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
# Use the pinned toolchain even over a rustup directory override, and fail
# rather than download it.
export RUSTUP_TOOLCHAIN=$channel RUSTUP_AUTO_INSTALL=0
# Use at most four compile jobs and test threads; keep a lower setting.
case ${CARGO_BUILD_JOBS:-} in [1-4]) ;; *) export CARGO_BUILD_JOBS=4 ;; esac
case ${RUST_TEST_THREADS:-} in [1-4]) ;; *) export RUST_TEST_THREADS=4 ;; esac

if ! command -v cargo >/dev/null 2>&1; then
    echo "cargo is not installed. Install Rust $channel with rustup." >&2
    exit 1
fi
if command -v rustup >/dev/null 2>&1 && ! rustup toolchain list 2>/dev/null \
    | awk -v c="$channel-" 'index($0, c) == 1 { found = 1 } END { exit !found }'; then
    echo "Rust $channel is not installed. Install it with:" >&2
    echo "  rustup toolchain install $channel --profile minimal --component rustfmt,clippy" >&2
    exit 1
fi
version=$(rustc --version)
case $version in
    "rustc $channel "*) ;;
    *) echo "rust-toolchain.toml pins $channel, but rustc reports: $version" >&2; exit 1 ;;
esac

printf 'Checking %s with %s, up to %s build jobs.\n' "$PWD" "$version" "$CARGO_BUILD_JOBS"
start=$SECONDS
step() {
    local name=$1 status=0
    shift
    printf '\n==> %s: %s\n' "$name" "$*"
    "$@" </dev/null || status=$?
    if [ "$status" -ne 0 ]; then
        printf '\nLocal checks failed at %s with exit status %s after %ss.\n' \
            "$name" "$status" "$((SECONDS - start))" >&2
        exit "$status"
    fi
}
step "1/3 Formatting" cargo fmt --all -- --check
step "2/3 Lint" cargo clippy --locked --workspace --all-targets -- -D warnings
step "3/3 Tests" cargo test --locked --workspace
printf '\nLocal checks passed in %ss. GitHub Actions remains authoritative for merging.\n' \
    "$((SECONDS - start))"
