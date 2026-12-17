#!/bin/bash
# Build a local development bundle without changing installed commands.
set -euo pipefail
cd "$(dirname "$0")"
scratch=$(mktemp -d "${TMPDIR:-/tmp}/axio-desktop.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
export RUSTUP_AUTO_INSTALL=0 CARGO_NET_OFFLINE=true
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
unset RUSTUP_TOOLCHAIN
mkdir -p "${CARGO_TARGET_DIR:-target}"
export CARGO_TARGET_DIR="$(cd "${CARGO_TARGET_DIR:-target}" && pwd -P)"
cargo build --locked --offline

# The two workspaces pin different toolchains. Build the helper from the
# checkout being tested, including local engine changes.
engine_target="$CARGO_TARGET_DIR/engine"
(
    cd ..
    unset AXIO_REVISION
    if git diff --quiet HEAD -- Cargo.toml Cargo.lock rust-toolchain.toml src crates; then
        export AXIO_REVISION="$(git rev-parse HEAD)"
    fi
    export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
    cargo build --locked --offline --target-dir "$engine_target" -p axio
)

mkdir "$scratch/Axio.iconset"
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit Icon.m -o "$scratch/icon"
"$scratch/icon" "$scratch/Axio.iconset"
iconutil -c icns "$scratch/Axio.iconset" -o "$scratch/Axio.icns"
plutil -lint Info.plist
app="$CARGO_TARGET_DIR/debug/Axio.app"
mkdir -p "$app/Contents/"{MacOS,Resources,Helpers}
install -m 755 "$CARGO_TARGET_DIR/debug/axio-desktop" "$app/Contents/MacOS/Axio"
install -m 755 "$engine_target/debug/axio" "$app/Contents/Helpers/axio"
codesign --force --sign - --timestamp=none "$app/Contents/Helpers/axio"
install -m 644 Info.plist "$app/Contents/"
install -m 644 "$scratch/Axio.icns" "$app/Contents/Resources/"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"

# The sample is editable. Rebuilding must preserve changes to the local copy.
sample="$CARGO_TARGET_DIR/debug/Nocturne"
if [[ ! -e "$sample" && ! -L "$sample" ]]; then
    mkdir "$sample"
    install -m 644 Nocturne/{README.md,guide.json} "$sample/"
fi
echo "Built $app"
