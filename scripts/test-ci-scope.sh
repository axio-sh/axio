#!/bin/sh
# Fixtures for scripts/ci-scope.sh: which changes need the macOS jobs.
set -eu
root=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' 0
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q --template= "$tmp/repo"
cd "$tmp/repo"
git config user.name "Axio test"
git config user.email "axio@example.invalid"
git config commit.gpgsign false
mkdir -p crates/a/src e2e docs .github/workflows scripts bench
cat > crates/a/src/lib.rs <<'RS'
pub fn plain() -> u32 {
    1
}

#[cfg(any(
    target_os = "macos",
    target_os = "ios"
))]
pub fn shell(
    login: bool,
) -> &'static str {
    if login { "zsh" } else { "sh" }
}

#[cfg_attr(target_os = "macos", path = "mac.rs")]
mod platform;
RS
printf 'pub fn open() -> u32 {\n    1\n}\n' > crates/a/src/mac.rs
printf 'import os\nprint(1)\n' > tool.py
printf 'x\n' > docs/a.md
printf 'name: other\n' > .github/workflows/other.yml
printf 'name: ci\n' > .github/workflows/ci.yml
printf '#!/bin/sh\n' > scripts/check-consistency.sh
printf 'x\n' > bench/README.md
git add -A
git commit -qm base
base=$(git rev-parse HEAD)

failures=0
expect() {
  want=$1 name=$2
  if out=$(MACOS_REQUESTED=${requested:-} bash "$root/scripts/ci-scope.sh" "$base" HEAD 2>&1); then
    case $out in *"macOS jobs needed"*) got=needed ;; *) got=skipped ;; esac
  else
    got=error
  fi
  if [ "$got" = "$want" ]; then
    echo "PASS $name"
  else
    echo "FAIL $name: wanted $want, got $got"
    printf '%s\n' "$out"
    failures=$((failures + 1))
  fi
  git reset -q --hard "$base"
}
change() { git add -A && git commit -qm change; }

# Rust and Python always run macOS: reading a change for platform code missed
# multi-line cfg attributes, multi-line signatures and cfg_attr modules.
sed -i.bak 's/    1$/    10/' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect needed "a Rust change outside platform code"
sed -i.bak 's/"zsh"/"bash"/' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect needed "a Rust change under a multi-line cfg and signature"
sed -i.bak 's/    1$/    2/' crates/a/src/mac.rs && rm crates/a/src/mac.rs.bak && change
expect needed "a module gated by cfg_attr(path)"
printf '\377\376\000binary' > crates/a/src/mac.rs && change
expect needed "a Rust file that is not UTF-8"
git rm -q crates/a/src/mac.rs && change
expect needed "a deleted Rust file"
printf 'pub fn x() {}\n' > 'crates/a/src/a b.rs' && change
expect needed "a Rust file with a space in its name"
printf 'print(2)\n' > tool.py && change
expect needed "a Python change"
printf '# lock\n' > Cargo.lock && change
expect needed "a build input"
printf 'x\n' > e2e/new.sh && change
expect needed "a terminal check"
mkdir -p crates/axio-tui && printf 'x\n' > crates/axio-tui/README.txt && change
expect needed "the terminal interface"
printf 'name: ci\non: push\n' > .github/workflows/ci.yml && change
expect needed "the ci workflow"
printf '#!/bin/sh\n' > scripts/ci-scope.sh && change
expect needed "the scope script"
printf 'x\n' > scripts/new-tool.sh && change
expect needed "a path not on the list of macOS-neutral files"

# The paths that cannot behave differently on macOS.
printf 'y\n' > docs/a.md && change
expect skipped "a docs change"
printf 'name: other\non: push\n' > .github/workflows/other.yml && change
expect skipped "another workflow"
printf '#!/bin/sh\ntrue\n' > scripts/check-consistency.sh && change
expect skipped "the consistency check"
printf 'y\n' > bench/README.md && change
expect skipped "the Linux-only benchmark"
printf 'y\n' > docs/a.md && printf 'print(3)\n' > tool.py && change
expect needed "a neutral change mixed with code"

printf 'z\n' > docs/a.md && change
requested="the ci:macos label" expect needed "the label"
if bash "$root/scripts/ci-scope.sh" "$base" no-such-revision > /dev/null 2>&1; then
  echo "FAIL an unreadable revision passes"
  failures=$((failures + 1))
else
  echo "PASS an unreadable revision fails"
fi
[ "$failures" -eq 0 ]
