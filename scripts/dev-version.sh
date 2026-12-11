#!/bin/sh
# Run in the checkout to stamp. Development versions and notes need all tags.
set -eu
root=$(git rev-parse --show-toplevel)
cd "$root"
sha=$(git rev-parse --short=7 HEAD)

range=HEAD
last=
case "${1:-}" in
  ''|--notes)
    if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
      echo "dev-version.sh needs full history and release tags" >&2
      exit 1
    fi
    last=$(git describe --first-parent --tags --abbrev=0 \
      --match 'v[0-9]*.[0-9]*.[0-9]*' --exclude 'v*[!0-9.]*' HEAD 2>/dev/null || :)
    if [ -n "$last" ]; then
      range=$last..HEAD
    fi
    ;;
  --pr) ;;
  *) echo "usage: sh scripts/dev-version.sh [--notes | --pr NUMBER]" >&2; exit 2 ;;
esac

if [ "${1:-}" = --notes ]; then
  printf "Development build - not a release\n\nCommit \`%s\`\n\n" "$sha"
  printf '### PRs merged since %s\n\n' "${last:-the start of main}"
  git log --first-parent --abbrev=7 --format='%h %s' "$range" | awk '
    /\(#[0-9]+\)$/ || / Merge pull request #[0-9]+ from / {
      sha = $1
      sub(/^[^ ]+ /, "")
      printf "- %s (`%s`)\n", $0, sha
      found = 1
    }
    END { if (!found) print "- None" }
  '
  exit
fi

version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
if ! printf '%s\n' "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'; then
  echo "Cargo.toml needs a semantic workspace version" >&2
  exit 1
fi

if [ "${1:-}" = --pr ]; then
  case "${2:-}" in
    ''|*[!0-9]*) echo "expected a pull request number after --pr" >&2; exit 2 ;;
  esac
  printf '%s-pr.%s+%s\n' "${version%%+*}" "$2" "$sha"
else
  if git show-ref --verify --quiet "refs/tags/v$version"; then
    version=${version%%[-+]*}
    patch=${version##*.}
    version=${version%.*}.$((patch + 1))
  fi
  count=$(git rev-list --count "$range")
  printf '%s-dev.%s+%s\n' "${version%%+*}" "$count" "$sha"
fi
