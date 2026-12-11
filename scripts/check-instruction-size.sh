#!/bin/sh
# Fails when an instruction file grows past its budget. An agent reads these
# files whole, in every session, so a file that keeps growing is a file that
# stops being read.
#
#   sh scripts/check-instruction-size.sh
set -eu
cd "$(dirname "$0")/.."

# AGENTS.md is 7930 bytes and 125 lines today. The budget is 20% above that
# (9516 bytes, 150 lines): room to write, and a hard stop before the file
# is too long to take in at once. The generated header at the top (umbra
# sync --headers) counts towards it as well, so when the company rules grow,
# the budget is raised in the same pull request.
max_bytes=9516
max_lines=150

fail() {
  echo "instruction-size: $*" >&2
  exit 1
}

check() {
  file=$1
  [ -f "$file" ] || return 0
  bytes=$(wc -c < "$file" | tr -d ' ')
  lines=$(wc -l < "$file" | tr -d ' ')
  if [ "$bytes" -gt "$max_bytes" ] || [ "$lines" -gt "$max_lines" ]; then
    fail "$file is $bytes bytes and $lines lines, over the budget of $max_bytes bytes and $max_lines lines"
  fi
  echo "instruction-size: $file is $bytes bytes and $lines lines (budget $max_bytes bytes and $max_lines lines)"
}

check AGENTS.md

# CLAUDE.md is a pointer at AGENTS.md, not a second copy of the
# instructions: it is only measured when it says more than that.
if [ -f CLAUDE.md ]; then
  pointers=$(grep -c '^[[:space:]]*@' CLAUDE.md || true)
  said=$(grep -c '[^[:space:]]' CLAUDE.md || true)
  if [ "$pointers" -eq "$said" ]; then
    echo "instruction-size: CLAUDE.md only points at AGENTS.md, not measured"
  else
    check CLAUDE.md
  fi
fi

echo "instruction-size: every instruction file is within its budget"
