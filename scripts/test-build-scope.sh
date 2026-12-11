#!/bin/sh
# Fixtures for scripts/build-scope.sh: which changes build pull request
# artifacts.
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
mkdir -p crates/a/src .github/workflows scripts e2e docs
printf 'fn main() {}\n' > crates/a/src/main.rs
printf '[package]\n' > crates/a/Cargo.toml
printf 'x\n' > docs/a.md
printf 'name: other\n' > .github/workflows/other.yml
printf '#\n' > scripts/keep.sh
printf '#\n' > e2e/keep.sh
git add -A
git commit -qm base
base=$(git rev-parse HEAD)

failures=0
expect() {
  want=$1 name=$2
  : > "$tmp/output"
  if out=$(BUILD_REQUESTED=${requested:-} GITHUB_OUTPUT="$tmp/output" bash "$root/scripts/build-scope.sh" "$base" HEAD 2>&1); then
    # What the workflow reads is the output file, not the message.
    case $(cat "$tmp/output") in build=true) got=needed ;; build=false) got=skipped ;; *) got="output '$(cat "$tmp/output")'" ;; esac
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

printf 'fn main() { println!(); }\n' > crates/a/src/main.rs && change
expect skipped "a source change (ci builds and tests it on every OS)"
printf 'y\n' > docs/a.md && change
expect skipped "a docs change"
printf '[package]\nname = "a"\n' > crates/a/Cargo.toml && change
expect needed "a crate manifest"
printf '# lock\n' > Cargo.lock && change
expect needed "the lockfile"
printf '[workspace]\n' > Cargo.toml && change
expect needed "the workspace manifest"
printf '[toolchain]\n' > rust-toolchain.toml && change
expect needed "the toolchain"
mkdir -p .cargo && printf '[build]\n' > .cargo/config.toml && change
expect needed "cargo config"
printf 'fn main() {}\n' > crates/a/build.rs && change
expect needed "a build script"
for f in pr-build.yml build-binaries.yml release.yml dev-release.yml; do
  printf 'name: x\n' > ".github/workflows/$f" && change
  expect needed "the $f workflow"
done
for f in get.sh get.ps1 formula.sh dev-version.sh build-scope.sh; do
  printf '#\n' > "scripts/$f" && change
  expect needed "scripts/$f"
done
printf '#\n' > e2e/dev-release.sh && change
expect needed "the dev-release check the build runs"
printf 'name: ci\n' > .github/workflows/ci.yml && change
expect needed "ci, whose coverage lets source changes skip the build"
printf 'name: other\non: push\n' > .github/workflows/other.yml && change
expect skipped "another workflow"
printf 'z\n' > docs/a.md && change
requested="the ci:build label" expect needed "the label"
if bash "$root/scripts/build-scope.sh" "$base" no-such-revision > /dev/null 2>&1; then
  echo "FAIL an unreadable revision passes"
  failures=$((failures + 1))
else
  echo "PASS an unreadable revision fails"
fi
[ "$failures" -eq 0 ]
