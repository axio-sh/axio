"""Run the hosted offline baseline. Only publish validated aggregates."""

import os
import re
import statistics
import subprocess
import sys
import tempfile
from contextlib import contextmanager
from datetime import datetime, timezone
from pathlib import Path
from time import perf_counter

# The last revision with `demo`. Its `axio ask` runs the same scripted workload.
SETUP = "a2e7209744bfa30334eb33130e2aa941f4fc2c34"
# Pin inputs by Git object so the reviewed tree remains runnable after squash.
INPUTS = {
    "Cargo.toml": "55c370871770dc37d3f2dc4aa66c9273273a8c36",
    "Cargo.lock": "61c5030099a51118bfdb10c9dea062d598aa8abe",
    "crates": "1364b40bb867bc0596392a3650b543365bac4f0d",
    "src": "5119fa3aded4c4c99b0db60899e95cc77d6964f1",
}


def percentile(ordered, p):
    return ordered[(len(ordered) * p - 1) // 100]


def distribution(samples):
    values = sorted(samples)
    return statistics.median(values), percentile(values, 95)


def cpu_percent(cpu_ns, wall_ns):
    if cpu_ns < 0 or wall_ns <= 0:
        raise ValueError("Invalid CPU or wall time")
    return 100 * cpu_ns / wall_ns


@contextmanager
def fixture_directory(parent):
    with tempfile.TemporaryDirectory(dir=parent) as root:
        path = Path(root)
        try:
            yield path
        except BaseException:
            if any(path.iterdir()):
                print("Fixture also left temporary entries", file=sys.stderr)
            raise
        if any(path.iterdir()):
            raise RuntimeError("Found leftover temporary entries in fixture directory")


def expected_counts(windows):
    counts = {}
    for source in ("setup", "runtime"):
        for flag in ("help", "version"):
            for phase, n in (("first", 1), ("pilot", 30), ("warm", 200)):
                counts[f"{source}.{flag}.{phase}"] = n
        for metric in ("ask.input", "ask.byte", "ask.prefix", "ask.exit", "peak"):
            counts[f"{source}.{metric}"] = 30
    metrics = ["validate", "prepare", "provide", "flush", "interrupt"]
    if windows:
        metrics.append("transport")
    for metric in metrics:
        counts[f"{metric}.pilot"] = 30
        counts[f"{metric}.warm"] = 200
    return dict(counts, growth=3, idle=3)


def parse_samples(text, platform):
    lines = text.splitlines()
    keys = {"page_bytes", "clock_step_ns"}
    keys.update(("cpu_ns_numer", "cpu_ns_denom") if platform == "darwin" else ("cpu_hz",))
    if platform == "win32":
        keys.add("qpc_hz")
    header = lines[0].split() if lines else []
    if not header or header[0] != "precision":
        raise ValueError("Missing counter precision")
    for field in header[1:]:
        key, _, value = field.partition("=")
        if key not in keys or not re.fullmatch(r"[1-9][0-9]{0,19}", value):
            raise ValueError("Invalid counter precision")
        keys.remove(key)
    if keys:
        raise ValueError("Incomplete counter precision")

    counts = expected_counts(platform == "win32")
    samples = {name: [] for name in counts}
    for number, line in enumerate(lines[1:], 2):
        fields = line.split()
        if not fields or fields[0] not in counts:
            raise ValueError(f"Unknown sample on line {number}")
        name, *raw = fields
        pattern = r"-?[0-9]{1,20}" if name == "growth" else r"[0-9]{1,20}"
        if len(raw) != (2 if name == "idle" else 1) or not all(
            re.fullmatch(pattern, value) for value in raw
        ):
            raise ValueError(f"Invalid {name} sample on line {number}")
        if name == "idle":
            cpu, wall = map(int, raw)
            if wall < 30_000_000_000:
                raise ValueError("Incomplete idle interval")
            samples[name].append(cpu_percent(cpu, wall))
        else:
            value = int(raw[0])
            if name.endswith(".peak") and value == 0:
                raise ValueError("Missing peak memory reading")
            samples[name].append(value)
    for name, n in counts.items():
        if len(samples[name]) != n:
            raise ValueError(f"Expected {n} samples for {name}, got {len(samples[name])}")
    return " ".join(header[1:]), samples


def table(samples):
    rows = [
        "| Metric | Unit | n | Median or individual observations | p95 | Min to max | IQR |",
        "|---|---|---:|---:|---:|---:|---:|",
    ]
    for name, values in samples.items():
        if name == "growth" or name.endswith(".peak"):
            unit, scale = "bytes", 1
        elif name == "idle":
            unit, scale = "% core", 1
        else:
            unit, scale = "ms", 1_000_000

        def show(value):
            return str(value) if unit == "bytes" else f"{value / scale:.4g}"

        row = f"| {name} | {unit} | {len(values)} |"
        if len(values) < 30:
            rows.append(f"{row} {', '.join(map(show, values))} | - | - | - |")
        else:
            ordered = sorted(values)
            median, p95 = distribution(ordered)
            iqr = percentile(ordered, 75) - percentile(ordered, 25)
            span = f"{show(ordered[0])} to {show(ordered[-1])}"
            rows.append(f"{row} {show(median)} | {show(p95)} | {span} | {show(iqr)} |")
    return "\n".join(rows)


def command(*args, cwd=None, **env):
    child_env = os.environ.copy()
    child_env.update({key: str(value) for key, value in env.items()})
    result = subprocess.run(
        args, cwd=cwd, env=child_env, capture_output=True,
        encoding="utf-8", errors="replace",
    )
    if result.returncode:
        for line in (result.stdout + "\n" + result.stderr).splitlines():
            if re.match(r"^(error\b|fatal:|thread .* panicked|assertion |\s*(left|right):)", line):
                for path in (os.environ["RUNNER_TEMP"], str(Path.cwd()), str(Path.home())):
                    line = line.replace(path, "<dir>").replace(path.replace("\\", "/"), "<dir>")
                print(line, file=sys.stderr)
        raise RuntimeError(f"{args[0]} {args[1]} failed with status {result.returncode}")
    return result.stdout.strip()


@contextmanager
def checkout(path, sha):
    command("git", "worktree", "add", "--detach", path, sha)
    try:
        if command("git", "rev-parse", "HEAD", cwd=path) != sha:
            raise RuntimeError("Unexpected source revision")
        yield
    finally:
        command("git", "worktree", "remove", "--force", path)


def measure(root, tmp, rustc, head):
    # Every build gets a new target directory under this run's root, so
    # Cargo cannot judge another revision's outputs fresh and reuse them.
    binaries, sizes, builds = {}, {}, {}
    scratch = dict(TMPDIR=tmp, TEMP=tmp, TMP=tmp)
    exe = "axio.exe" if sys.platform == "win32" else "axio"
    for name, sha in (("setup", SETUP), ("runtime", head)):
        source = root / name
        with checkout(source, sha):
            if command("rustc", "--version", cwd=source) != rustc:
                raise RuntimeError("Mismatched Rust toolchain")
            target = root / f"{name}-target"
            tree = command(
                "cargo", "tree", "--locked", "--edges", "normal,build", "--prefix", "none",
                "--no-dedupe", cwd=source, CARGO_TARGET_DIR=target, **scratch,
            )
            packages = set(re.findall(r"^(\S+ v[0-9]\S*)", tree, re.MULTILINE))
            dependencies = len(packages) - 1
            start = perf_counter()
            command(
                "cargo", "build", "--release", "--locked", cwd=source,
                CARGO_TARGET_DIR=target, **scratch,
            )
            builds[name] = f"{perf_counter() - start:.2f} s, {dependencies} dependencies"
            binaries[name] = target / "release" / exe
            stripped = root / f"{name}-stripped"
            command(
                "cargo", "build", "--release", "--locked", cwd=source,
                CARGO_TARGET_DIR=stripped, CARGO_PROFILE_RELEASE_STRIP="symbols", **scratch,
            )
            sizes[name] = (stripped / "release" / exe).stat().st_size

    raw = root / "samples"
    command(
        "cargo", "test", "--release", "--locked", "--workspace", "--bin", "axio",
        "--", "--ignored", "--exact", "interrupt::performance::baseline", "--nocapture",
        CARGO_TARGET_DIR=root / "harness", AXIO_SETUP=binaries["setup"],
        AXIO_RUNTIME=binaries["runtime"], AXIO_SAMPLES=raw, **scratch,
    )
    precision, samples = parse_samples(raw.read_text(encoding="utf-8"), sys.platform)
    return sizes, builds, precision, samples


def main():
    head = command("git", "rev-parse", "HEAD")
    if any(os.environ[key] != head for key in ("BASELINE_SHA", "GITHUB_SHA", "WORKFLOW_SHA")):
        raise SystemExit("Expected source, dispatch and workflow to match the checked-out SHA")
    command("git", "diff", "--quiet", SETUP, "--", "rust-toolchain.toml")
    for path, expected in INPUTS.items():
        if command("git", "rev-parse", f"HEAD:{path}") != expected:
            raise SystemExit(f"Unexpected change to measured input {path}")
    rustc = command("rustc", "--version")
    with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as directory:
        root = Path(directory).resolve()
        with fixture_directory(root) as tmp:
            sizes, builds, precision, samples = measure(root, tmp, rustc, head)

    env = os.environ
    date = datetime.now(timezone.utc).date()
    run, attempt = int(env["GITHUB_RUN_ID"]), int(env["GITHUB_RUN_ATTEMPT"])
    url = f"https://github.com/{env['GITHUB_REPOSITORY']}/actions/runs/{run}/attempts/{attempt}"
    runner = " ".join(env[k] for k in ("RUNNER_OS", "RUNNER_ARCH", "ImageOS", "ImageVersion"))
    summary = f"""### Offline baseline / {date} UTC / [Run {run}, attempt {attempt}]({url})

{runner} / {rustc} / {precision}

* Harness and workflow `{head}`
* Setup (before) `{SETUP}`
* Runtime (after) `{head}`
* Default `cargo build --release --locked` for timings. Separate `CARGO_PROFILE_RELEASE_STRIP=symbols` builds measured {sizes['setup']} bytes (setup) and {sizes['runtime']} bytes (runtime).
* One fresh release build each, setup first, after dependency resolution. Unique normal and build dependencies include Core. Setup {builds['setup']}. Runtime {builds['runtime']}.
* Launch to first pipe byte. First use per flag, help before version. Setup help also lists `demo`.
* `axio ask` from launch with `one two` and LF on stdin, answered by the scripted provider with `bytes=7`, a one-second pause and ` words=2` and LF, in a fresh private folder per run. Exit includes the pause. Peak covers the real run.
* Release fixtures on the new runtime measure internal intervals, gated interruption, 30 seconds idle and growth across 100 turns.
* Nearest-rank p95 and quartiles, IQR = Q3 - Q1. No failed or excluded samples. Fixture directory empty.

{table(samples)}
"""
    print(summary)
    with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
        output.write(summary)


if __name__ == "__main__":
    main()
