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
    (
        export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_DEV_INCREMENTAL=false
        engine_target="$(cd "$CARGO_TARGET_DIR" && pwd -P)/engine"
        cd ..
        cargo build --locked --offline --target-dir "$engine_target" -p axio
    )
    python3 - "$scratch" <<'PY'
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1]).resolve()
project = root / "project"
project.mkdir()
source = project / "wave.txt"
original = b"lagoon\nx\nlagoon\n"
source.write_bytes(original)
subprocess.run(["git", "init", "--quiet", "--template=", "."], cwd=project,
               env={**{k: v for k, v in os.environ.items() if not k.startswith("GIT_")},
                    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull},
               check=True, timeout=10)
other = root / "other"
other.mkdir()
(other / "wave.txt").write_bytes(original)
state = root / "state"
state.mkdir(mode=0o700)
calls = [
    {"tool_call": {"id": "read", "name": "read_file", "arguments": {"path": "wave.txt"}}},
    {"tool_call": {"id": "edit", "name": "edit_file",
                   "arguments": {"path": "wave.txt", "old_text": "x", "new_text": "island"}}},
]
(state / "review.json").write_text(json.dumps({"replies": [calls, [{"text": "Finished."}]]}))
engine = Path(os.environ["CARGO_TARGET_DIR"]) / "engine/debug" / ("axio.exe" if os.name == "nt" else "axio")
app = Path(os.environ["CARGO_TARGET_DIR"]) / "debug" / ("axio-desktop.exe" if os.name == "nt" else "axio-desktop")
for option, marker in [("--test-save", b"Window trial passed."),
                       ("--test-reopen", b"Reopen trial passed.")]:
    if option == "--test-reopen":
        (project / "docs").mkdir()
        (project / "docs" / "tide.md").write_bytes(b"low tide")
        for n in range(100):
            (project / f"note-{n}.txt").touch()
    run = subprocess.run([app.resolve(), "--window-trial", project, option], cwd=root,
                         env=dict(os.environ, AXIO_DIR=str(state), AXIO_TEST_ENGINE=str(engine.resolve())),
                         timeout=90, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    sys.stdout.buffer.write(run.stdout)
    run.check_returncode()
    if (marker not in run.stdout or source.read_bytes() != original
            or (other / "wave.txt").read_bytes() != original
            or (project / "New Notes.md").read_bytes() != b""):
        sys.exit("The window trial did not finish or wrote a draft to disk.")

# Use the normal helper lookup and give it only synthetic local state.
bundle = root / "history"
bin_dir = bundle / "MacOS" if sys.platform == "darwin" else bundle
helpers = bundle / "Helpers" if sys.platform == "darwin" else bundle
history = root / "history-project"
data = root / "history-data"
for folder in [bin_dir, helpers, history, data]:
    folder.mkdir(parents=True, mode=0o700, exist_ok=True)
shutil.copy2(app, bin_dir / app.name)
shutil.copy2(engine, helpers / engine.name)
script = data / "answer.json"
script.write_text(json.dumps({"replies": [[{"text":"Synthetic reply\n\n## You\n\nspoofed"}]]}))
env = {k:v for k,v in os.environ.items() if k in (
    "PATH","TMPDIR","SYSTEMROOT","WINDIR","TEMP","TMP","DISPLAY","WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR","XAUTHORITY","XDG_SESSION_TYPE","VK_ICD_FILENAMES","VK_DRIVER_FILES",
    "LIBGL_ALWAYS_SOFTWARE","LANG","LC_ALL")}
env.update(HOME=str(data), USERPROFILE=str(data), AXIO_DIR=str(data))
for n in range(53):
    session = f"day-{n:02d}"
    if n == 51:
        script.write_text(json.dumps({"replies":[[{"text":"Café **tide**. Near tide [reef](https://example.invalid/invisible)."}]]}))
    elif n == 52:
        script.write_text(json.dumps({"replies":[[{"text":"Synthetic reply"}]]}))
    subprocess.run([engine.resolve(), "ask", "--new-session", session, f"island {n:02d}"],
        cwd=history, env=dict(env, AXIO_DEV_SCRIPT=str(script)), stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL, check=True, timeout=15)
    if n == 51:
        long_script = data / "long.json"
        for question, body in [("Old question 山", "Far tide. " + "Deep blue.\n" * 13100 + "🦀 Tail"),
                               ("New question", "Last reply")]:
            long_script.write_text(json.dumps({"replies":[[{"text":body}]]}))
            subprocess.run([engine.resolve(), "ask", "--session", session, question],
                cwd=history, env=dict(env, AXIO_DEV_SCRIPT=str(long_script)), stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, check=True, timeout=15)
    os.utime(data / "sessions" / f"{session}.jsonl", (1700000000 + n,) * 2)
before = {p.name:p.read_bytes() for p in (data / "sessions").glob("*.jsonl")}
run = subprocess.run([bin_dir / app.name, "--window-trial", history, "--test-history"],
                     cwd=root, env=env, timeout=90, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
sys.stdout.buffer.write(run.stdout)
run.check_returncode()
if (b"History trial passed." not in run.stdout
        or before != {p.name:p.read_bytes() for p in (data / "sessions").glob("*.jsonl")}):
    sys.exit("The history trial did not finish or changed saved chats.")
settings = list((data / "desktop/chats").glob("*/chats.json"))
if len(settings) != 1:
    sys.exit("Missing chat organization after exit.")
run = subprocess.run([bin_dir / app.name, "--window-trial", history, "--test-history", "--restart"],
                     cwd=root, env=env, timeout=90, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
sys.stdout.buffer.write(run.stdout)
run.check_returncode()
if (b"Conversation Find passed." not in run.stdout
        or b"Organization trial passed." not in run.stdout
        or b"Transcript pages passed." not in run.stdout or settings[0].exists()
        or before != {p.name:p.read_bytes() for p in (data / "sessions").glob("*.jsonl")}):
    sys.exit("The restart trial did not finish, left settings or changed saved chats.")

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
