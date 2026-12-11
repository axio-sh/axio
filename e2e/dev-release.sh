#!/bin/sh
# Exercise versioning and installer routing without GitHub or credentials.
set -eu
root=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' 0
version() { sh "$root/scripts/dev-version.sh" "$@"; }
assert_equal() {
  if [ "$1" != "$2" ]; then
    printf 'expected %s, got %s\n' "$2" "$1" >&2
    exit 1
  fi
}

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q --template= "$tmp/repo"
cd "$tmp/repo"
git config user.name "Axio test"
git config user.email "axio@example.invalid"
git config commit.gpgsign false
git config tag.gpgsign false
manifest() {
  printf '[package]\nversion = "9.9.9"\n[workspace.package]\nversion = "%s"\n' "$1" > Cargo.toml
  git add Cargo.toml
}
commit() { git commit -qm "$1" --allow-empty; }
short_sha() { git rev-parse --short=7 HEAD; }

manifest 0.13.1
commit 'chore(release): 0.13.1'
assert_equal "$(version)" "0.13.1-dev.1+$(short_sha)"
git tag -a v0.13.1 -m 'axio 0.13.1'
assert_equal "$(version)" "0.13.2-dev.0+$(short_sha)"
commit 'fix: first PR (#10)'
first=$(short_sha)
git tag v0.13.2-dev.1
git tag v0.14.0-rc.1
commit 'docs: direct change'
manifest 0.14.0
commit 'feat: second PR (#11)'
short=$(short_sha)
assert_equal "$(version)" "0.14.0-dev.3+$short"
assert_equal "$(version --pr 11)" "0.14.0-pr.11+$short"
assert_equal "$(version --notes)" "$(cat <<EOF
Development build - not a release

Commit \`$short\`

### PRs merged since v0.13.1

- feat: second PR (#11) (\`$short\`)
- fix: first PR (#10) (\`$first\`)
EOF
)"

manifest 0.14.0-rc.2
commit 'chore(release): 0.14.0-rc.2'
assert_equal "$(version)" "0.14.0-rc.2-dev.4+$(short_sha)"
git tag v0.14.0-rc.2
assert_equal "$(version)" "0.14.1-dev.4+$(short_sha)"

# Stub downloads so the URL is checked before anything touches the network.
mkdir "$tmp/bin"
cat > "$tmp/bin/curl" <<'EOF'
#!/bin/sh
for url do :; done
printf '%s\n' "$url" >> "$AXIO_TEST_URLS"
exit 1
EOF
cat > "$tmp/bin/uname" <<'EOF'
#!/bin/sh
case "$1" in
  -s) echo Linux ;;
  -m) echo x86_64 ;;
esac
EOF
chmod +x "$tmp/bin/curl" "$tmp/bin/uname"
PATH="$tmp/bin:$PATH"
AXIO_TEST_URLS="$tmp/urls"
AXIO_INSTALL_DIR="$tmp/install"
export PATH AXIO_TEST_URLS AXIO_INSTALL_DIR
unset AXIO_DOWNLOAD_URL AXIO_VERSION

if sh "$root/scripts/formula.sh" v0.13.2-dev.4 > "$tmp/out" 2>&1; then
  echo "formula.sh accepted a development version" >&2
  exit 1
fi
test ! -e "$AXIO_TEST_URLS"
grep -Fq 'development build' "$tmp/out"
sh "$root/scripts/get.sh" > "$tmp/out" 2>&1 || :
AXIO_VERSION=0.13.2-dev.4 sh "$root/scripts/get.sh" > "$tmp/out" 2>&1 || :
repo=https://github.com/axio-sh/axio
asset=axio-x86_64-unknown-linux-musl
assert_equal "$(cat "$AXIO_TEST_URLS")" "$(printf '%s\n' \
  "$repo/releases/latest/download/$asset" \
  "$repo/releases/download/v0.13.2-dev.4/$asset")"
grep -Fq "\$base = \"https://github.com/\$repo/releases/latest/download\"" "$root/scripts/get.ps1"
echo "PASS development versions, PR notes and installer routing"
