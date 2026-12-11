#!/bin/sh
# Fixtures for .github/scripts/ci-unacquired.py: which failed runs GitHub never gave
# a runner. A stand-in `gh` serves the API answers from files.
set -eu
root=$(CDPATH='' cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' 0
mkdir "$tmp/bin"
cat > "$tmp/bin/gh" <<'GH'
#!/bin/sh
[ "$1" = api ] || exit 2
case $2 in
  repos/o/r/actions/runs/7/jobs\?filter=latest\&per_page=100) f=jobs ;;
  repos/o/r/check-runs/*/annotations) f=${2#repos/o/r/check-runs/}; f=${f%/annotations} ;;
  *) echo "unexpected request: $2" >&2; exit 2 ;;
esac
[ -f "$FIXTURE/$f.json" ] || { echo "gh: HTTP 500" >&2; exit 1; }
cat "$FIXTURE/$f.json"
GH
chmod +x "$tmp/bin/gh"

not_acquired='{"annotation_level":"failure","message":"The job was not acquired by Runner of type hosted even after multiple attempts"}'
capacity='{"annotation_level":"notice","message":"Due to capacity constraints, jobs targeting macOS arm64 runners may experience longer queue times."}'
ok() { printf '{"id":%s,"name":"%s","conclusion":"success","steps":[{"name":"a"}],"labels":["%s"]}' "$1" "$2" "$3"; }
job() { printf '{"id":%s,"name":"%s","conclusion":"%s","steps":%s,"labels":["%s"]}' "$1" "$2" "$3" "$4" "$5"; }
gate='{"id":9,"name":"gate","conclusion":"failure","steps":[{"name":"a"}],"labels":["ubuntu-latest"]}'

failures=0
n=0
case_() {
  want=$1 name=$2
  n=$((n + 1))
  export FIXTURE="$tmp/f$n"
}
jobs() {
  mkdir -p "$FIXTURE"
  count=$(printf '[%s]' "$1" | python3 -I -c 'import json, sys; print(len(json.load(sys.stdin)))')
  printf '{"total_count":%s,"jobs":[%s]}' "${total:-$count}" "$1" > "$FIXTURE/jobs.json"
  total=
}
annotations() { mkdir -p "$FIXTURE"; printf '[%s]' "$2" > "$FIXTURE/$1.json"; }
check() {
  if out=$(PATH="$tmp/bin:$PATH" python3 -I "$root/.github/scripts/ci-unacquired.py" o/r 7 2>&1); then
    got=excused
  else
    got=not-excused
  fi
  if [ "$got" = "$want" ]; then
    echo "PASS $name"
  else
    echo "FAIL $name: wanted $want, got $got"
    printf '%s\n' "$out"
    failures=$((failures + 1))
  fi
}

case_ excused "a macOS job with no steps and the not-acquired annotation"
jobs "$(ok 1 'check (ubuntu-latest)' ubuntu-latest),$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest),$gate"
annotations 2 "$not_acquired,$capacity"
check

case_ excused "both macOS jobs never acquired, gate failed because of them"
jobs "$(job 2 'check (macos-latest)' cancelled '[]' macos-latest),$(job 3 'terminal (macos-latest)' cancelled '[]' macos-latest),$gate"
annotations 2 "$not_acquired"
annotations 3 "$capacity,$not_acquired"
check

case_ excused "the gate still running is not judged"
jobs "$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest),{\"id\":9,\"name\":\"gate\",\"conclusion\":null,\"steps\":[],\"labels\":[\"ubuntu-latest\"]}"
annotations 2 "$not_acquired"
check

case_ not-excused "a macOS job cancelled after it started"
jobs "$(job 2 'terminal (macos-latest)' cancelled '[{"name":"Set up job"}]' macos-latest)"
annotations 2 "$not_acquired"
check

case_ not-excused "no steps but only the capacity notice"
jobs "$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest)"
annotations 2 "$capacity"
check

case_ not-excused "no steps and no annotations"
jobs "$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest)"
annotations 2 ""
check

case_ not-excused "the message as part of a longer one"
jobs "$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest)"
annotations 2 '{"annotation_level":"failure","message":"error: The job was not acquired by Runner of type hosted even after multiple attempts"}'
check

case_ not-excused "an unacquired macOS job next to a real macOS failure"
jobs "$(job 2 'check (macos-latest)' failure '[{"name":"test"}]' macos-latest),$(job 3 'terminal (macos-latest)' cancelled '[]' macos-latest)"
annotations 2 "$not_acquired"
annotations 3 "$not_acquired"
check

case_ not-excused "an unacquired macOS job next to a failed Linux job"
jobs "$(job 1 'check (ubuntu-latest)' failure '[{"name":"test"}]' ubuntu-latest),$(job 3 'terminal (macos-latest)' cancelled '[]' macos-latest),$gate"
annotations 3 "$not_acquired"
check

case_ not-excused "a Linux job never acquired"
jobs "$(job 1 'check (ubuntu-latest)' cancelled '[]' ubuntu-latest)"
annotations 1 "$not_acquired"
check

case_ not-excused "a timed-out macOS job that ran"
jobs "$(job 2 'terminal (macos-latest)' timed_out '[{"name":"test"}]' macos-latest)"
annotations 2 "$not_acquired"
check

case_ not-excused "nothing failed, so nothing to excuse"
jobs "$(ok 1 'check (ubuntu-latest)' ubuntu-latest),$(ok 2 'terminal (macos-latest)' macos-latest)"
check

case_ not-excused "more jobs than the page holds"
total=101
jobs "$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest)"
annotations 2 "$not_acquired"
check

case_ not-excused "the annotations cannot be read"
jobs "$(job 2 'terminal (macos-latest)' cancelled '[]' macos-latest)"
check

case_ not-excused "the jobs cannot be read"
mkdir -p "$FIXTURE"
check

case_ not-excused "the jobs answer is not JSON"
mkdir -p "$FIXTURE"
printf 'not json' > "$FIXTURE/jobs.json"
check

case_ not-excused "a job without steps or labels in the answer"
jobs '{"id":2,"name":"terminal (macos-latest)","conclusion":"cancelled"}'
annotations 2 "$not_acquired"
check

case_ not-excused "a job id that is not a number"
jobs '{"id":"2/../../x","name":"terminal (macos-latest)","conclusion":"cancelled","steps":[],"labels":["macos-latest"]}'
annotations 2 "$not_acquired"
check

[ "$failures" -eq 0 ] || { echo "$failures case(s) failed"; exit 1; }
echo "all cases pass"
