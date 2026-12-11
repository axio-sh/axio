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
mkdir -p crates/a/src e2e docs
cat > crates/a/src/lib.rs <<'RS'
pub fn plain() -> u32 {
    1
}

#[cfg(unix)]
pub fn shell() -> &'static str {
    "sh"
}

#[cfg(windows)]
pub fn shell() -> &'static str {
    "cmd"
}

pub fn later() -> u32 {
    2
}
RS
printf 'import os\nprint(1)\n' > tool.py
printf 'x\n' > docs/a.md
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

sed -i.bak 's/    1$/    10/' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect skipped "a change outside platform code"
sed -i.bak 's/"sh"/"bash"/' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect needed "a change inside a cfg(unix) item"
sed -i.bak 's/"cmd"/"cmd.exe"/' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect needed "a change inside a cfg(windows) item"
sed -i.bak '/^#\[cfg(windows)\]$/,/^}$/d' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect needed "removing a platform item"
sed -i.bak 's/    2$/    20/' crates/a/src/lib.rs && rm crates/a/src/lib.rs.bak && change
expect skipped "a change after the platform items"
printf 'y\n' > docs/a.md && change
expect skipped "a docs change"
printf 'import sys\nprint(sys.platform)\n' > tool.py && change
expect needed "a Python file that reads the platform"
printf '# lock\n' > Cargo.lock && change
expect needed "a build input"
printf 'print(1)\n' > e2e/new.py && change
expect needed "a terminal check"
mkdir -p crates/axio-tui/src && printf '\n' > crates/axio-tui/src/x.rs && change
expect needed "the terminal interface"
printf 'z\n' > docs/a.md && change
requested="the ci:macos label" expect needed "the label"
if bash "$root/scripts/ci-scope.sh" "$base" no-such-revision > /dev/null 2>&1; then
  echo "FAIL an unreadable revision passes"
  failures=$((failures + 1))
else
  echo "PASS an unreadable revision fails"
fi
[ "$failures" -eq 0 ]
