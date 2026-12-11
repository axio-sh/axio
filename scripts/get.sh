#!/bin/sh
# Installs axio on macOS and Linux:
#   curl -fsSL https://axio.sh/install | sh
#
# It downloads the release binary for this machine and installs it only when
# its SHA-256 is the one in the release's SHA256SUMS. Where no binary is
# published, it builds axio from source with cargo instead.
#
# It runs as you, without sudo, writes only the install folder and leaves your
# shell profile alone. Read it before you run it.
#
# AXIO_VERSION=X.Y.Z picks a version (default: the latest release);
# AXIO_INSTALL_DIR picks the folder (default: ~/.local/bin).
#
# To take axio out again, from the same folder:
#   curl -fsSL https://axio.sh/install | sh -s -- --uninstall
# To install axd beside the release, without replacing axio:
#   curl -fsSL https://axio.sh/install | sh -s -- --dev
# This file is axio-sh/axio's scripts/get.sh; axio.sh serves a copy of it.
set -eu
repo=axio-sh/axio
# The folder is settled before anything is written or removed. An empty
# HOME is no home: the default would be a folder at the root.
if [ -n "${AXIO_INSTALL_DIR:-}" ]; then
  dir=$AXIO_INSTALL_DIR
elif [ -n "${HOME:-}" ]; then
  dir=$HOME/.local/bin
else
  echo "axio: HOME is not set, so there is no default folder; set AXIO_INSTALL_DIR to the one to use" >&2
  exit 1
fi

# Removes what this script puts in the install folder and nothing else:
# axio, and the short names that are links to it. Keys, settings and
# sessions are the person's; it says where they are.
uninstall() {
  found=
  if [ -f "$dir/axio" ] || [ -L "$dir/axio" ]; then
    rm -f "$dir/axio"
    found=1
  fi
  for name in ax axio-full axio-min; do
    if [ -L "$dir/$name" ] && [ "$(readlink "$dir/$name")" = axio ]; then
      rm -f "$dir/$name"
      found=1
    fi
  done
  if [ -n "$found" ]; then
    echo "removed axio from $dir (with ax, axio-full and axio-min)"
  else
    echo "no axio in $dir; nothing was removed"
  fi
  left=$(command -v axio 2>/dev/null || true)
  if [ -n "$left" ]; then
    echo "another axio is still on your PATH: $left"
  fi
  home=${AXIO_HOME:-${HOME:+$HOME/.axio/agent}}
  if [ -n "$home" ] && [ -d "$home" ]; then
    echo "your keys, settings and sessions are still in $home; remove that folder to erase them"
  fi
}

# Removes axd only. The release axio, ax, axio-full and axio-min stay.
uninstall_dev() {
  if [ -f "$dir/axd" ] || [ -L "$dir/axd" ]; then
    rm -f "$dir/axd"
    echo "removed axd from $dir"
  else
    echo "no axd in $dir; nothing was removed"
  fi
  if [ -n "${HOME:-}" ] && [ -d "$HOME/.local/share/axio-dev" ]; then
    echo "dev builds and their settings are still in $HOME/.local/share/axio-dev; remove that folder to erase them"
  fi
  echo "the release axio was left as it is"
}

# Builds axd from main and puts it next to the release.
install_dev() {
  if ! command -v cargo >/dev/null 2>&1; then
    echo "axio: no cargo to build axd with." >&2
    echo "Install Rust from https://rustup.rs, then run this again." >&2
    exit 1
  fi
  echo "axio: building axd from main, which takes a few minutes"
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT INT TERM
  cargo install --git "https://github.com/$repo" --locked --root "$tmp/build" axio-dev || {
    echo "axio: could not build axd" >&2
    exit 1
  }
  mkdir -p "$dir"
  mv -f "$tmp/build/bin/axd" "$dir/axd"
  chmod 755 "$dir/axd"
  echo "installed axd in $dir"
  echo "the release axio in that folder was left as it is"
  echo "next: axd --pick chooses a build; axd runs it"
}

# The whole line is read before anything is done: one unknown word and
# nothing is removed.
dev=0
do_uninstall=0
for arg in "$@"; do
  case $arg in
    --uninstall) do_uninstall=1 ;;
    --dev) dev=1 ;;
    *)
      echo "axio: unknown option $arg (the only one is --uninstall)" >&2
      exit 2
      ;;
  esac
done
if [ "$do_uninstall" = 1 ] && [ "$dev" = 1 ]; then
  uninstall_dev
  exit 0
fi
if [ "$do_uninstall" = 1 ]; then
  uninstall
  exit 0
fi
if [ "$dev" = 1 ]; then
  install_dev
  exit 0
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$2" "$1"
  else
    wget -q -O "$2" "$1"
  fi
}
sum() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  else
    shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

# Leaves the release binary for $1 in $tmp/axio, checked against SHA256SUMS.
download() {
  if [ -n "${AXIO_DOWNLOAD_URL:-}" ]; then
    base=$AXIO_DOWNLOAD_URL # tests only
  elif [ -n "${AXIO_VERSION:-}" ]; then
    base=https://github.com/$repo/releases/download/v${AXIO_VERSION#v}
  else
    base=https://github.com/$repo/releases/latest/download
  fi
  asset=axio-$1
  fetch "$base/$asset" "$tmp/axio" || { echo "axio: could not download $base/$asset" >&2; exit 1; }
  fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS" || { echo "axio: could not download SHA256SUMS" >&2; exit 1; }
  want=$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
  got=$(sum "$tmp/axio")
  if [ -z "$want" ] || [ "$want" != "$got" ]; then
    echo "axio: $asset does not match SHA256SUMS; nothing was installed" >&2
    exit 1
  fi
}

# Leaves a binary built from source in $tmp/axio.
build() {
  if ! command -v cargo >/dev/null 2>&1; then
    echo "axio: no release binary for $1, and no cargo to build one with." >&2
    echo "Install Rust from https://rustup.rs, then run this again." >&2
    exit 1
  fi
  echo "axio: no release binary for $1; building from source, which takes a few minutes"
  # The repository holds two binary packages (axio, and axd's axio-dev);
  # cargo needs the one to install named.
  if [ -n "${AXIO_VERSION:-}" ]; then
    cargo install --git "https://github.com/$repo" --locked --root "$tmp/build" --tag "v${AXIO_VERSION#v}" axio
  else
    cargo install --git "https://github.com/$repo" --locked --root "$tmp/build" axio
  fi
  mv "$tmp/build/bin/axio" "$tmp/axio"
}

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) download aarch64-apple-darwin ;;
  Darwin-x86_64) download x86_64-apple-darwin ;;
  Linux-x86_64) download x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) download aarch64-unknown-linux-musl ;;
  MSYS* | MINGW* | CYGWIN*)
    echo "axio: on Windows, run this in PowerShell instead:" >&2
    echo "  irm https://axio.sh/install.ps1 | iex" >&2
    exit 1
    ;;
  *) build "$(uname -s) $(uname -m)" ;;
esac

mkdir -p "$dir"
chmod 755 "$tmp/axio"
mv -f "$tmp/axio" "$dir/axio"
for name in ax axio-full axio-min; do
  ln -sf axio "$dir/$name"
done
# Reported by the copy just installed, not by whichever axio is on PATH.
echo "installed $("$dir/axio" --version) in $dir (also ax, axio-full, axio-min)"
first=$(command -v axio 2>/dev/null || true)
if [ -z "$first" ] || ! [ "$first" -ef "$dir/axio" ]; then
  if [ -n "$first" ]; then
    echo "the axio on your PATH is $first, not this copy"
  fi
  echo "put $dir first on your PATH, for example: export PATH=\"$dir:\$PATH\""
fi
echo "next: axio starts a session and asks for a key the first time; axio --help lists the rest"
