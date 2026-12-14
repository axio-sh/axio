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

# Refuse a build folder outside the checkout, for the reason the message
# below gives. `cargo metadata` applies the environment and every Cargo
# configuration file, so ask it where this checkout builds.
root=$(pwd -P)
metadata=$(cargo metadata --locked --no-deps --format-version 1 </dev/null)

# Resolve links and `..`, which Cargo reports as given, in the part of a
# path that exists. A `..` left in the part still to be created stays
# unresolved, so the folder counts as outside.
physical() {
    local path=$1 rest=
    while [ ! -d "$path" ]; do
        rest=/${path##*/}$rest
        path=${path%/*}
        path=${path:-/}
    done
    printf '%s%s\n' "$(cd "$path" && pwd -P)" "$rest"
}

folder() {
    local key=$1 path
    path=$(printf '%s\n' "$metadata" | sed -n "s/.*\"$key\":\"\([^\"]*\)\".*/\1/p")
    if [ -z "$path" ]; then
        echo "cargo metadata did not report $key." >&2
        exit 1
    fi
    path=$(physical "$path")
    case $path in
        */../* | */..) ;;
        "$root"/*) printf '%s\n' "$path"; return ;;
    esac
    cat >&2 <<EOF
Cargo would build in $path, outside this checkout ($root).
Sharing a build folder between checkouts is unsafe: Cargo judges freshness
by file times, so this checkout's sources can look older than outputs built
from another checkout, and the checks would run that checkout's code.
To build in this checkout's target folder, unset CARGO_TARGET_DIR,
CARGO_BUILD_TARGET_DIR and CARGO_BUILD_BUILD_DIR, and remove
build.target-dir and build.build-dir from Cargo configuration files here,
in parent folders and in CARGO_HOME. To bound storage, run \`cargo clean\`
in each checkout once its work is handed off.
EOF
    exit 1
}
target=$(folder target_directory)
build=$(folder build_directory)
folders=("$target")
if [ "$build" != "$target" ]; then folders+=("$build"); fi

# Show what the build folders hold, since every checkout keeps its own.
storage() {
    local path
    for path in "${folders[@]}"; do
        if [ -d "$path" ]; then
            printf '\nBuild folder %s holds %s.' "${path#"$root"/}" \
                "$(du -sh "$path" | cut -f1)"
        fi
    done
    printf '\nRun `cargo clean` in this checkout once its work is handed off.\n'
}

if ! commit=$(git rev-parse --verify --quiet HEAD); then
    echo "Run this in a Git checkout with a commit, so the checks can name what they test." >&2
    exit 1
fi
if git --no-optional-locks diff --quiet HEAD --; then
    changes="no uncommitted changes"
else
    changes="uncommitted changes"
fi

printf 'Checking %s with %s, up to %s build jobs.\n' "$PWD" "$version" "$CARGO_BUILD_JOBS"
printf 'Commit %s, with %s to tracked files.\n' "$commit" "$changes"
start=$SECONDS
step() {
    local name=$1 status=0
    shift
    printf '\n==> %s: %s\n' "$name" "$*"
    "$@" </dev/null || status=$?
    if [ "$status" -ne 0 ]; then
        storage
        printf '\nLocal checks failed at %s with exit status %s after %ss.\n' \
            "$name" "$status" "$((SECONDS - start))" >&2
        exit "$status"
    fi
}
step "1/3 Formatting" cargo fmt --all -- --check
step "2/3 Lint" cargo clippy --locked --workspace --all-targets -- -D warnings
step "3/3 Tests" cargo test --locked --workspace
storage
head=$(git rev-parse HEAD)
if [ "$head" != "$commit" ]; then
    printf '\nLocal checks failed: HEAD moved from %s to %s during the run, %s\n' \
        "$commit" "$head" "so the results may mix both revisions. Run them again." >&2
    exit 1
fi
printf '\nLocal checks passed in %ss. GitHub Actions remains authoritative for merging.\n' \
    "$((SECONDS - start))"
