"""The GUI's speed kit: an `axio` built with `--features gui`, measured on
recorded sessions. See bench/README.md ("The GUI's speed kit").

    python3 bench/gui.py --head target/release/axio [--base other/axio] [--rounds N]
                         [--out report.json] [--screenshots DIR]

Each run opens `axio gui --bench` on one input and reads its stderr: the
app's marks (`axio-gui-bench: window`, `shown`, `scroll`, `stream`,
`idle`) and GPUI's own `frame duration` line for every frame it draws
(`GPUI_MEASUREMENTS=1`). Time is taken here, from the spawn. Once the app
says it is idle, memory and CPU are read from /proc, so this needs Linux,
and a display: CI runs it under Xvfb with Mesa's software renderer.

With --base, base and head run alternately (A B, B A, ...) and are judged
by the rules in gui-budgets.json, as compare.py judges the terminal. Without
it, head is compared with itself, which shows the runner's noise. The
absolute rules (idle CPU, frames drawn while idle) hold either way. Exits 1
when a blocking rule fails. Python 3.9+ standard library only.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import compare  # noqa: E402
import run as bench  # noqa: E402

BUDGETS = Path(__file__).resolve().parent / "gui-budgets.json"
MARK = "axio-gui-bench: "
FRAME = re.compile(r"^frame duration: ([0-9.]+)(ns|µs|us|ms|s)$")
TO_MS = {"ns": 1e-6, "µs": 1e-3, "us": 1e-3, "ms": 1.0, "s": 1000.0}
SETTLE_S = 1.0
IDLE_S = 3.0
TIMEOUT_S = 240

# A long reply as it streams in, a few characters a piece like model tokens.
REPLY = ("The renderer lays out each row once and reuses it until its text "
         "changes, so a reply that grows at the end costs one row per frame. ")


def frame_ms(line):
    """A GPUI `frame duration` line in milliseconds, or None."""
    m = FRAME.match(line.strip())
    return float(m.group(1)) * TO_MS[m.group(2)] if m else None


def read_run(lines):
    """What one run's stderr says: (seconds, line) pairs, in order."""
    out = {"marks": {}, "frames": {}, "items": None}
    phase = "start"
    for t, line in lines:
        if line.startswith(MARK):
            what = line[len(MARK):].split()
            out["marks"].setdefault(what[0], t)
            if what[0] == "shown" and len(what) > 1:
                out["items"] = int(what[1])
            phase = what[0]
            continue
        ms = frame_ms(line)
        if ms is not None:
            out["frames"].setdefault(phase, []).append(ms)
    return out


def pct(values, p):
    s = sorted(values)
    return s[min(len(s) - 1, int(round(p * (len(s) - 1))))] if s else None


def proc(pid, field):
    """A /proc/<pid>/status size field (VmRSS, VmHWM) in MiB."""
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith(field + ":"):
            return int(line.split()[1]) / 1024
    return None


def cpu_seconds(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    # utime and stime are fields 14 and 15; the split starts at field 3.
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def write_inputs(folder):
    """The recorded inputs: sessions in the form axio writes, and a reply in
    the pieces it streamed in."""
    files = {}
    for name, turns in {"small": 2, "long": 2500}.items():
        files[name] = folder / f"{name}.jsonl"
        bench.write_session(files[name], folder, turns)
    diff = "\n".join(
        ["diff --git a/src/parse.rs b/src/parse.rs", "--- a/src/parse.rs", "+++ b/src/parse.rs"]
        + [f"@@ -{n},3 +{n},3 @@\n-    let v{n} = old({n});\n+    let v{n} = new({n});\n     keep({n});"
           for n in range(1, 1251)])
    assert len(diff.splitlines()) >= 5000
    files["diff"] = folder / "diff.jsonl"
    with open(files["diff"], "w") as f:
        f.write(json.dumps({"type": "session", "version": 1, "cwd": str(folder), "created_ms": 0}) + "\n")
        for m in (
            {"role": "user", "content": [{"type": "text", "text": "Show me the whole change."}]},
            {"role": "assistant", "content": [{"type": "tool_call", "id": "d", "name": "Bash",
                                               "input": {"command": "git diff"}}]},
            {"role": "user", "content": [{"type": "tool_result", "id": "d", "output": diff, "is_error": False}]},
            {"role": "assistant", "content": [{"type": "text", "text": "That is the whole change."}]},
        ):
            f.write(json.dumps({"type": "message", "message": m}) + "\n")
    files["stream"] = folder / "stream.jsonl"
    bench.write_session(files["stream"], folder, 2)
    reply = REPLY * 80
    pieces = [reply[i:i + 6] for i in range(0, len(reply), 6)]
    files["reply"] = folder / "reply.jsonl"
    files["reply"].write_text("".join(json.dumps(p) + "\n" for p in pieces))
    return files


CASES = {
    # case: (session, streams a reply)
    "small": ("small", False),
    "long": ("long", False),
    "diff": ("diff", False),
    "stream": ("stream", True),
}


def run_once(exe, case, files, folder, theme=None, screenshot=None):
    session, streams = CASES[case]
    cmd = [str(exe), "gui", "-s", str(files[session]), "--bench"]
    if streams:
        cmd += ["--bench-stream", str(files["reply"])]
    if theme:
        cmd += ["--theme", theme]
    env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY",)}
    env.update(GPUI_MEASUREMENTS="1", AXIO_HOME=str(folder / "home"), HOME=str(folder))
    lines, done = [], threading.Event()
    t0 = time.monotonic()
    p = subprocess.Popen(cmd, cwd=folder, env=env, stdin=subprocess.DEVNULL,
                         stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    def reader():
        for raw in p.stderr:
            line = raw.decode(errors="replace").rstrip("\n")
            lines.append((time.monotonic() - t0, line))
            if line == MARK + "idle":
                done.set()
        done.set()

    threading.Thread(target=reader, daemon=True).start()
    try:
        if not done.wait(TIMEOUT_S) or p.poll() is not None:
            tail = "\n".join(l for _, l in lines[-40:])
            raise RuntimeError(f"{case}: no idle mark (exit {p.poll()}):\n{tail}")
        time.sleep(SETTLE_S)
        rss = proc(p.pid, "VmRSS")
        idle_from = len(lines)
        c0, w0 = cpu_seconds(p.pid), time.monotonic()
        time.sleep(IDLE_S)
        c1, w1 = cpu_seconds(p.pid), time.monotonic()
        peak = proc(p.pid, "VmHWM")
        idle_frames = sum(1 for _, l in lines[idle_from:] if frame_ms(l) is not None)
        if screenshot:
            subprocess.run(["import", "-window", "root", str(screenshot)], check=True, env=env)
    finally:
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
    r = read_run(lines)
    out = {
        f"{case}.window_ms": r["marks"]["window"] * 1000,
        f"{case}.shown_ms": r["marks"]["shown"] * 1000,
        f"{case}.rss_mib": rss,
        f"{case}.peak_rss_mib": peak,
        f"{case}.idle_cpu_pct": (c1 - c0) / (w1 - w0) * 100,
        f"{case}.idle_frames": idle_frames,
    }
    for phase in ("scroll", "stream"):
        frames = r["frames"].get(phase, [])
        if frames and (phase == "stream" or case in ("long", "diff")):
            out[f"{case}.{phase}_frame_p50_ms"] = statistics.median(frames)
            out[f"{case}.{phase}_frame_p95_ms"] = pct(frames, 0.95)
            out[f"{case}.{phase}_frames"] = len(frames)
    out[f"{case}.rows"] = r["items"]
    return out


def absolute(rules, samples):
    rows = []
    for key in sorted(samples):
        rule = compare.rule_for(rules, key)
        if rule and samples[key]:
            worst = max(samples[key])
            rows.append({"key": key, "max": rule["max"], "worst": worst, "unit": rule["unit"],
                         "status": "pass" if worst <= rule["max"] else "fail"})
    return rows


def absolute_table(rows):
    lines = ["| Measure | Worst run | Allowed | Result |", "|---|---|---|---|"]
    for r in rows:
        lines.append(f"| `{r['key']}` | {compare.fmt(r['worst'], r['unit'])} | at most "
                     f"{compare.fmt(r['max'], r['unit'])} | {'pass' if r['status'] == 'pass' else '**FAIL**'} |")
    return "\n".join(lines) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--head", type=Path, required=True, help="axio built with --features gui")
    ap.add_argument("--base", type=Path, help="the same from the base branch (default: head again)")
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--cases", default=",".join(CASES))
    ap.add_argument("--out", type=Path)
    ap.add_argument("--screenshots", type=Path, help="also save the window as PNG files here")
    a = ap.parse_args()
    if not sys.platform.startswith("linux"):
        sys.exit("bench/gui.py reads /proc: run it on Linux (CI runs it under Xvfb)")
    budgets = json.loads(BUDGETS.read_text())
    base_exe = a.base or a.head
    same = a.base is None
    cases = a.cases.split(",")
    folder = Path(tempfile.mkdtemp(prefix="axio-gui-bench-"))
    try:
        files = write_inputs(folder)
        (folder / "home").mkdir()
        if a.screenshots:
            a.screenshots.mkdir(parents=True, exist_ok=True)
            for case, theme in (("small", "light"), ("small", "dark"), ("long", "light")):
                run_once(a.head, case, files, folder, theme, a.screenshots / f"{case}-{theme}.png")
        base, head = {}, {}
        for i in range(a.rounds):
            order = [("base", base_exe, base), ("head", a.head, head)]
            if i % 2:
                order.reverse()
            for case in cases:
                for side, exe, into in order:
                    for key, value in run_once(exe, case, files, folder).items():
                        compare.add(into, key, [value])
                    bench.log(f"round {i + 1}/{a.rounds} {case} {side}")
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    rows = compare.compare(budgets["compare"]["measures"], base, head)
    checks = absolute(budgets["absolute"]["measures"], head)
    notes = []
    if same:
        notes.append("\nBase and head are the same binary here (no GUI on the base branch, or no "
                     "--base): the changes show the runner's noise.")
    report = (f"### GUI speed kit ({a.rounds} rounds)\n\n" + compare.table(rows, notes)
              + "\n" + absolute_table(checks))
    report += "\n| Head measure | Median | Runs |\n|---|---|---|\n" + "".join(
        f"| `{k}` | {statistics.median(v):.2f} | {len(v)} |\n" for k, v in sorted(head.items()) if v)
    print(report)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
            f.write(report + "\n")
    if a.out:
        a.out.write_text(json.dumps({"base": base, "head": head, "same_binary": same,
                                     "compare": rows, "absolute": checks}, indent=1))
    failed = [r for r in rows if r["status"] == "fail"] + [r for r in checks if r["status"] == "fail"]
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
