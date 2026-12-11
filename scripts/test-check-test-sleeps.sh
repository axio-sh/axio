#!/bin/sh
# Fixtures for scripts/check-test-sleeps.py: which sleeps count, and when the
# ratchet fails.
set -eu
root=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' 0
repo=$tmp/repo
mkdir -p "$repo/e2e" "$repo/crates/a/src" "$repo/crates/a/tests" "$repo/scripts"
cat > "$repo/e2e/wait.py" <<'PY'
import time
time.sleep(0.2)
# a comment saying time.sleep(1) is not a call
print("sleep(")
PY
cat > "$repo/crates/a/tests/it.rs" <<'RS'
use std::thread;
#[test]
fn waits() {
    thread::sleep(std::time::Duration::from_millis(5));
}
RS
cat > "$repo/crates/a/src/lib.rs" <<'RS'
pub fn backoff() {
    std::thread::sleep(std::time::Duration::from_millis(5));
}

fn sleep(_ms: u64) {}

#[cfg(test)]
pub(crate) fn helper() {
    std::thread::sleep(std::time::Duration::from_millis(1));
}

#[cfg(test)]
use std::time::Duration;

pub fn after() {
    sleep(1);
}

#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        std::thread::sleep(super::Duration::from_millis(1));
    }
}
RS

failures=0
check() {
  want=$1 name=$2 needle=${3:-}
  shift 3 || shift $#
  if out=$(python3 -I "$root/scripts/check-test-sleeps.py" --root "$repo" "$@" 2>&1); then
    got=pass
  else
    got=fail
  fi
  if [ "$got" = "$want" ] && { [ -z "$needle" ] || printf '%s' "$out" | grep -qF -- "$needle"; }; then
    echo "PASS $name"
  else
    echo "FAIL $name: wanted $want${needle:+ mentioning '$needle'}, got $got:"
    printf '%s\n' "$out" | sed 's/^/  /'
    failures=$((failures + 1))
  fi
}

check fail "no baseline yet" "--write"
check pass "--write records the counts" "" --write
grep -q '"e2e/wait.py": 1' "$repo/scripts/test-sleep-baseline.json" ||
  { echo "FAIL baseline: e2e/wait.py should hold 1 (comments and strings do not count)"; failures=$((failures + 1)); }
grep -q '"crates/a/src/lib.rs": 2' "$repo/scripts/test-sleep-baseline.json" ||
  { echo "FAIL baseline: lib.rs should hold 2 (only cfg(test) items count)"; failures=$((failures + 1)); }
check pass "counts match the baseline" ""

printf 'time.sleep(0.1)\n' >> "$repo/e2e/wait.py"
check fail "an added e2e sleep fails" "e2e/wait.py:5"
check fail "--write refuses a higher total" "above" --write

# insert_after FILE TEXT LINE and drop FILE TEXT edit the fixtures in place.
insert_after() {
  python3 -I -c 'import sys,pathlib; p=pathlib.Path(sys.argv[1]); s=p.read_text().splitlines(True); i=next(n for n,l in enumerate(s) if sys.argv[2] in l); s.insert(i+1, sys.argv[3]+"\n"); p.write_text("".join(s))' "$@"
}
drop() {
  python3 -I -c 'import sys,pathlib; p=pathlib.Path(sys.argv[1]); p.write_text("".join(l for l in p.read_text().splitlines(True) if sys.argv[2] not in l))' "$@"
}

drop "$repo/e2e/wait.py" "time.sleep(0.1)"
insert_after "$repo/crates/a/src/lib.rs" "pub fn after" "    std::thread::sleep(std::time::Duration::from_millis(9));"
check pass "a sleep outside test code does not count" ""

insert_after "$repo/crates/a/src/lib.rs" "fn t() {" "        std::thread::sleep(super::Duration::from_millis(2));"
check fail "an added sleep in a cfg(test) module fails" "crates/a/src/lib.rs:"

drop "$repo/crates/a/src/lib.rs" "from_millis(2)"
drop "$repo/crates/a/src/lib.rs" "super::Duration::from_millis(1)"
check fail "a removed sleep asks for --write" "--write"
check pass "--write lowers the baseline" "" --write
check pass "the lower baseline holds" ""

mv "$repo/e2e/wait.py" "$repo/e2e/wait2.py"
check fail "a moved file asks for --write" "--write"
check pass "--write takes a move at the same total" "" --write

# Forms Daybreak found the first version missed.
python3 -I -c 'import pathlib,sys; p=pathlib.Path(sys.argv[1]); p.write_text(p.read_text()+"\n#[cfg(all(test, unix))]\nmod gated {\n    fn w() {\n        std::thread::sleep(std::time::Duration::from_millis(1));\n    }\n}\n\n#[cfg(test)]\nmod outside;\n")' "$repo/crates/a/src/lib.rs"
check fail "a sleep under cfg(all(test, unix)) counts" "crates/a/src/lib.rs"
printf '#[test]\nfn w() {\n    std::thread::sleep(std::time::Duration::from_millis(1));\n}\n' > "$repo/crates/a/src/outside.rs"
check fail "a sleep in an out-of-line cfg(test) module counts" "crates/a/src/outside.rs:3"
printf 'from time import sleep as nap\nnap(0.01)\n' > "$repo/e2e/alias.py"
check fail "a sleep called through an alias counts" "e2e/alias.py:2"
rm "$repo/e2e/alias.py"
printf 'import time\ntime.sleep \\\n    (0.01)\n' > "$repo/e2e/split.py"
check fail "a sleep call split over two lines counts" "e2e/split.py:2"
rm "$repo/e2e/split.py"
printf '#[cfg(test)]\nmod t {\n    use std::thread::sleep as nap;\n    fn w() {\n        nap(std::time::Duration::from_millis(1));\n    }\n}\n' > "$repo/crates/a/tests/alias.rs"
check fail "a Rust sleep called through an alias counts" "crates/a/tests/alias.rs:5"
rm "$repo/crates/a/tests/alias.rs"
printf '{"e2e/wait2.py":' > "$repo/scripts/test-sleep-baseline.json"
check fail "a malformed baseline fails with a message" "is not a JSON object"
printf '[1]' > "$repo/scripts/test-sleep-baseline.json"
check fail "a baseline of the wrong shape fails with a message" "is not a JSON object"

if [ "$failures" -ne 0 ]; then
  echo "test-check-test-sleeps: $failures failed"
  exit 1
fi
echo "test-check-test-sleeps: all passed"
