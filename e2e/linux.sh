#!/bin/sh
# Checks both axio builds in a disposable Linux container, including bubblewrap.
#   sh e2e/linux.sh          (needs Docker; the repository is mounted read-only)
set -eu
R=$(cd "$(dirname "$0")/.." && pwd)
docker run --rm -i --cpus 4 --memory 4g --security-opt seccomp=unconfined \
  -v "$R:/src:ro" rust:1.98.1-bookworm bash -seu <<'LINUX'
apt-get update -qq > /dev/null
apt-get install -y -qq bubblewrap python3 > /dev/null
useradd -m u
cp -r /src /home/u/axio
rm -rf /home/u/axio/target
chown -R u /home/u
su u -s /bin/bash -c 'PATH=/usr/local/cargo/bin:$PATH RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/home/u/.cargo bash -seu' <<'CHECKS'
cd /home/u/axio
uname -m
cargo fmt --all -- --check
cargo clippy --workspace --exclude axio-gui --all-targets --locked -- -D warnings
cargo test --workspace --exclude axio-gui --locked
cargo build --release --locked
python3 e2e/golden_tui.py target/release/axio
sh e2e/all.sh target/release/axio

mkdir -p /home/u/sbx/h /home/u/sbx/p
git -C /home/u/sbx/p init -q
(cd /home/u/sbx/p && python3 /home/u/axio/e2e/sandbox_linux.py /home/u/axio/target/release/axio /home/u/sbx/h /home/u/sbx/p > /home/u/sbx/results)
cat /home/u/sbx/results
grep -q '^PASS' /home/u/sbx/results
if grep -q '^FAIL' /home/u/sbx/results; then exit 1; fi

cargo clippy -p axio --no-default-features --all-targets --locked -- -D warnings
cargo test -p axio --no-default-features --locked
cargo tree -p axio --no-default-features --locked -e features > /home/u/cli-tree
if grep -F axio-tui /home/u/cli-tree; then exit 1; fi
cargo build --release --no-default-features --locked
python3 e2e/cli_only.py target/release/axio
python3 e2e/stdin_wait.py target/release/axio /home/u/cli-stdin
CHECKS
LINUX
