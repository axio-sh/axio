#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
if [[ $# -gt 1 || ( -n ${1:-} && ${1:-} != --voice-local && ${1:-} != --speech && ${1:-} != --models && ${1:-} != --window ) ]]; then
    echo "Usage: $0 [--voice-local | --speech | --models | --window]" >&2
    exit 2
fi
scratch=$(mktemp -d "${TMPDIR:-/tmp}/axio-desktop-check.XXXXXXXX")
trap 'rm -rf "$scratch"' EXIT
export RUSTUP_AUTO_INSTALL=0 CARGO_NET_OFFLINE=true
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$scratch/target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
unset RUSTUP_TOOLCHAIN
if [[ ${1:-} == --window ]]; then
    if [[ $(uname -s) == MINGW* || $(uname -s) == MSYS* ]]; then
        export CARGO_TARGET_DIR="$(cygpath -m "$CARGO_TARGET_DIR")"
    fi
    cargo clippy --locked --offline --all-targets --features window-trial --no-deps -- -D warnings
    cargo build --locked --offline --features window-trial
    python3 - "$scratch" <<'PY'
import os
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
project = root / "project"
project.mkdir()
source = project / "wave.txt"
original = b"lagoon\nx\nlagoon\n"
source.write_bytes(original)
app = Path(os.environ["CARGO_TARGET_DIR"]) / "debug" / ("axio-desktop.exe" if os.name == "nt" else "axio-desktop")
run = subprocess.run([app.resolve(), "--window-trial", project], cwd=root,
                     env=dict(os.environ, AXIO_DIR=str(root / "state")), timeout=90,
                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
sys.stdout.buffer.write(run.stdout)
run.check_returncode()
if b"Window trial passed." not in run.stdout or source.read_bytes() != original:
    sys.exit("The editor trial did not finish or changed the file on disk.")
PY
    exit 0
fi
if [[ ${1:-} == --models ]]; then
    : "${AXIO_WHISPER_CLI:?Set the local recognition executable}"
    : "${AXIO_WHISPER_MODEL:?Set the local speech model file}"
    : "${AXIO_ESPEAK_NG:?Set the local speech synthesizer}"
    : "${AXIO_LLAMA_COMPLETION:?Set the local completion executable}"
    : "${AXIO_LOCAL_GGUF:?Set the local conversation model file}"
    unset AXIO_VOICE_SOURCE AXIO_SDL2
    if [[ $(uname -s) == MINGW* || $(uname -s) == MSYS* ]]; then
        export CARGO_TARGET_DIR="$(cygpath -m "$CARGO_TARGET_DIR")"
    fi
    AXIO_TEST_MODELS=1 cargo test --locked --offline --features audio-fixtures \
        conversation::model_trial:: -- --ignored --test-threads=1 --nocapture
    if [[ -n ${AXIO_SPEEXDSP:-} ]]; then
        AXIO_TEST_MODELS=1 cargo test --locked --offline --features audio-fixtures \
            generated_speech_and_delayed_echo -- --nocapture
    fi
    exit 0
fi
check_speech() {
    local test
    for test in SpeechTrial ConversationTrial; do
        xcrun swiftc -target "$(uname -m)-apple-macosx26.0" -parse-as-library -warnings-as-errors \
            src/LocalSpeech.swift src/Conversation.swift "tests/$test.swift" -o "$scratch/$test"
        "$scratch/$test"
    done
}
if [[ ${1:-} == --speech ]]; then
    if [[ $(uname -s) != Darwin ]]; then
        echo "Use --voice-local to test the portable speech adapter." >&2
        exit 2
    fi
    check_speech
    exit 0
fi
cargo fmt --all -- --check
if [[ $(uname -s) != Darwin ]]; then
    # Git Bash launches native Rust tools with Windows paths.
    suffix=""
    if [[ $(uname -s) != Linux ]]; then
        suffix=".exe"
        mkdir -p "$CARGO_TARGET_DIR"
        export CARGO_TARGET_DIR="$(cygpath -m "$CARGO_TARGET_DIR")"
    fi
    ./build.sh
    export AXIO_TEST_ENGINE="$CARGO_TARGET_DIR/debug/axio$suffix"
    "$AXIO_TEST_ENGINE" --version
    modes=(default voice-demo)
    if [[ ${1:-} == --voice-local ]]; then
        modes+=(voice-local)
    fi
    for mode in "${modes[@]}"; do
        features=()
        if [[ $mode != default ]]; then features=(--features "$mode"); fi
        cargo clippy --locked --offline --all-targets --no-deps "${features[@]}" -- -D warnings
        cargo test --locked --offline "${features[@]}" -- --include-ignored
    done
    if [[ ${1:-} == --voice-local ]]; then
        ./build.sh --voice-local
        if [[ ${AXIO_TEST_PORTABLE_AUDIO:-} == 1 ]]; then
            : "${AXIO_SPEEXDSP:?Set an absolute SpeexDSP library path}"
            : "${AXIO_ESPEAK_NG:?Set an absolute eSpeak NG path}"
            : "${AXIO_SDL2:?Set an absolute SDL2 library path}"
            SDL_AUDIODRIVER=dummy cargo test --locked --offline --features audio-fixtures local::duplex::fixture -- --nocapture
        fi
    fi
    exit 0
fi
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit tests/TextViewUndo.m -o "$scratch/TextViewUndo"
"$scratch/TextViewUndo"
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit tests/TextViewReview.m -o "$scratch/TextViewReview"
"$scratch/TextViewReview"
xcrun clang -fobjc-arc -Wall -Werror -framework AppKit tests/TranscriptView.m -o "$scratch/TranscriptView"
"$scratch/TranscriptView"
cargo clippy --locked --offline --all-targets --no-deps -- -D warnings
./build.sh
export AXIO_TEST_ENGINE="$CARGO_TARGET_DIR/debug/Axio.app/Contents/Helpers/axio"
codesign --verify --strict "$AXIO_TEST_ENGINE"
"$AXIO_TEST_ENGINE" --version
cargo test --locked --offline -- --include-ignored
cargo clippy --locked --offline --all-targets --features voice-demo --no-deps -- -D warnings
cargo test --locked --offline --features voice-demo -- --include-ignored

# Exercise the same text services and local adapter used by the other hosts.
cargo clippy --locked --offline --all-targets --no-deps --features portable-ui,voice-local -- -D warnings
cargo test --locked --offline --features portable-ui,voice-local -- --include-ignored

# Explicit because this gate needs the macOS 26 SDK and installed English
# voices. It never opens the input device or downloads an asset.
if [[ ${1:-} == --voice-local ]]; then
    check_speech
    cargo clippy --locked --offline --all-targets --features voice-local --no-deps -- -D warnings
    ./build.sh --voice-local
    export AXIO_TEST_ENGINE="$CARGO_TARGET_DIR/debug/Axio Trial.app/Contents/Helpers/axio"
    cargo test --locked --offline --features voice-local -- --include-ignored
fi
