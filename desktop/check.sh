#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
scratch=$(mktemp -d "${TMPDIR:-/tmp}/axio-desktop-check.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
export RUSTUP_AUTO_INSTALL=0 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$scratch/target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
unset RUSTUP_TOOLCHAIN
cargo fmt --all -- --check
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit tests/TextViewUndo.m -o "$scratch/TextViewUndo"
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit tests/TextViewReview.m -o "$scratch/TextViewReview"
"$scratch/TextViewReview"
"$scratch/TextViewUndo"
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit tests/TextViewReview.m -o "$scratch/TextViewReview"
"$scratch/TextViewReview"
cargo clippy --locked --offline --all-targets --no-deps -- -D warnings
./build.sh
export AXIO_TEST_ENGINE="$CARGO_TARGET_DIR/debug/Axio.app/Contents/Helpers/axio"
codesign --verify --strict "$AXIO_TEST_ENGINE"
"$AXIO_TEST_ENGINE" --version
cargo test --locked --offline -- --include-ignored
