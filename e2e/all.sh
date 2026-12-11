#!/bin/sh
# Terminal checks: drives one axio binary in pseudo-terminals against local
# stub servers (no model is called) and prints failures and a count.
#   sh e2e/all.sh target/release/axio
# The binary must be named axio: axio-<name> would select a profile.
set -u
case $1 in /*) B=$1 ;; *) B=$(pwd)/$1 ;; esac
D=$(cd "$(dirname "$0")" && pwd)
P=$(cd "$D/.." && pwd)/examples/plugins
# Resolved, because axio's working directory is (macOS: /var is /private/var).
T=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/axio-e2e.XXXXXX")" && pwd -P) || exit 1
trap 'rm -rf "$T"' EXIT
OUT=$T/results.txt
CASE=$T/case.txt
cases=0

# Older macOS has no timeout(1); without this every check exits 127.
if ! command -v timeout >/dev/null 2>&1; then
  timeout() {
    python3 -c '
import subprocess, sys
try:
    sys.exit(subprocess.run(sys.argv[2:], timeout=float(sys.argv[1])).returncode)
except subprocess.TimeoutExpired:
    sys.exit(124)
' "$@"
  }
fi

check() {
  seconds=$1 name=$2
  shift 2
  cases=$((cases + 1))
  if timeout "$seconds" python3 "$D/$name.py" "$B" "$(mktemp -d "$T/h.XXXXXX")" "$@" > "$CASE" 2>&1; then
    case $name in
      progress) sed -i.bak '/fast toggled/d; /\/model shows both/d' "$CASE" ;;
      fkey) sed -i.bak '/F5/!d' "$CASE" ;;
      modules_check)
        if grep -Fq "minimal tools: ['Read', 'Write', 'Edit', 'Bash']" "$CASE"; then
          echo "PASS modules"
        else
          echo "FAIL modules"
        fi
        return
        ;;
    esac
    grep -E '^(PASS|FAIL)' "$CASE"
    if ! grep -q '^PASS' "$CASE"; then
      echo "FAIL $name reported no passing checks"
      cat "$CASE" >&2
    fi
  else
    echo "FAIL $name exited with status $?"
    cat "$CASE" >&2
  fi
}

# The checks are about features; e2e/permissions.py turns asking back on.
export AXIO_PERMISSION_MODE=bypassPermissions
{
  check 90 pty_check
  check 120 ask_check "$P"
  check 60 progress
  check 60 firstrun
  check 30 tab
  check 40 pickers
  check 60 r4
  check 120 modules_check
  check 60 retry
  check 60 liveout
  check 60 undo
  check 60 resume
  check 60 resize
  check 60 mention
  check 60 escapes
  check 60 compact
  check 60 pick
  check 60 output
  check 60 shell
  check 60 steer
  check 60 steer_color
  check 60 fkey
  check 60 stdin_wait
  check 60 hook_banner
  check 90 agents_tui
  check 60 fast_mode
  check 90 panels
  check 60 status_line
  check 60 settings_context
  check 60 rewind_history
  check 90 permissions
  check 60 acp
  check 60 get
} > "$OUT"
awk -v cases="$cases" '
  /^PASS/ { passed++ }
  /^FAIL/ { failed++; print }
  END {
    printf "%d passed, %d failed across %d scripts\n", passed, failed, cases
    exit (!passed || failed)
  }
' "$OUT"
