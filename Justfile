# Shortcuts for Axio development. Run `just` to list them. Each recipe
# prints the git, gh or script command it runs, so it also works without
# just. Three recipes build: `check` for fast local feedback, with
# GitHub Actions authoritative; `build` for an evaluation build; and
# `live`, the only recipe that calls paid providers, for the live check.
# See CONTRIBUTING.md.

# Keep status reads from writing the index, and print without a pager so
# T3 action buttons never wait for input.
export GIT_OPTIONAL_LOCKS := "0"
export GIT_PAGER := "cat"
export GH_PAGER := "cat"

[private]
default:
    @{{ quote(just_executable()) }} --justfile {{ quote(justfile()) }} --list --unsorted

# Check tools, GitHub sign-in and the commit email without printing secrets
doctor:
    bash scripts/doctor.sh

# Show this checkout, its branch and local changes
status:
    git rev-parse --show-toplevel
    git log -1 --format='%h %s'
    git status --short --branch

# Show commits and changed files since a base, masking Git email fields
review base="main":
    bash scripts/review.sh {{ quote(base) }}

# List every worktree of this repository
worktrees:
    git worktree list

# Check formatting, lint and tests for the whole workspace with pinned Rust
[no-exit-message]
check:
    bash scripts/check.sh

# Build a release axio for real use, stamped with this checkout's commit
build:
    AXIO_REVISION="$(git rev-parse --short=12 HEAD)$(git diff --quiet HEAD -- || printf -- -modified)" cargo build --locked --release --bin axio

# Show this branch's pull request and its checks
[no-exit-message]
pr:
    gh pr view
    gh pr checks

# List the Markdown docs, or search them: just docs cancellation
docs term="":
    {{ if term == "" { "git ls-files -- '*.md'" } else { "git grep -n -i -I -e " + quote(term) + " -- '*.md'" } }}

# Check real providers within their limits; --task first-usable or past-fixes runs Stage 07; --dry-run starts nothing
[no-exit-message]
live *options:
    AXIO_REVISION="$(git rev-parse --short=12 HEAD)$(git diff --quiet HEAD -- || printf -- -modified)" cargo build --locked --bin axio
    python3 -B scripts/live.py {{ options }}
