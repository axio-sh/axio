"""Count allocations for fixed workloads at the head and against its base."""

import json
import os
import re
import shutil
import sys
import tempfile
import tomllib
from pathlib import Path
from time import perf_counter

from performance import checkout, command
from size import labels, number, percentage, report

APPROVAL_LABEL = "allocations-approved"
APPROVAL_PERCENT = 5
METRICS = ("allocations", "bytes")
TARGET = "allocations"
# The base runs the head's copies of these, so both revisions run one workload.
WORKLOADS = ("crates/*/tests/allocations.rs", "crates/axio-core/tests/support/counter.rs")
LINE = re.compile(r"^allocations (\S+) (\d+) (\d+)$", re.MULTILINE)


def parse(text):
    """Read `allocations <workload> <count> <bytes>` lines from test output."""
    counts = {}
    for name, allocations, size in LINE.findall(text):
        if name in counts:
            raise ValueError(f"Workload `{name}` was reported twice.")
        counts[name] = dict(allocations=int(allocations), bytes=int(size))
    if not counts:
        raise ValueError("No allocation counts were reported.")
    return counts


def repeated(runs):
    """Return the counts if every run reported the same, as they must."""
    first = runs[0]
    for other in runs[1:]:
        if other != first:
            changed = sorted(set(first) ^ set(other) | {
                name for name in set(first) & set(other) if first[name] != other[name]
            })
            names = ", ".join(f"`{name}`" for name in changed)
            raise ValueError(f"Counts differed between identical runs for {names}.")
    return first


def workload_files(root):
    return sorted(path.relative_to(root) for pattern in WORKLOADS for path in root.glob(pattern))


def overlay(head, base):
    """Copy the head's workload files over the base checkout."""
    for path in workload_files(head):
        (base / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(head / path, base / path)


def order(name):
    """Sort `x-60` before `x-1000`."""
    return [int(part) if part.isdigit() else part for part in re.split(r"(\d+)", name)]


def compare(base, head):
    """Pair counts by workload and metric. A missing side is None."""
    rows = []
    for name in sorted(set(base) | set(head), key=order):
        row = dict(name=name, new=name not in base, removed=name not in head)
        for metric in METRICS:
            before = base.get(name, {}).get(metric)
            after = head.get(name, {}).get(metric)
            delta = None if before is None or after is None else after - before
            percent = None if delta is None or before == 0 else 100 * delta / before
            row[metric] = dict(base=before, head=after, delta=delta, percent=percent)
        rows.append(row)
    return rows


def needs_approval(change):
    if change["delta"] is None or change["delta"] <= 0:
        return False
    return change["base"] == 0 or change["delta"] * 100 > APPROVAL_PERCENT * change["base"]


def describe(change, metric):
    text = f"{number(change['delta'], True)} {metric}"
    if change["percent"] is not None:
        text += f" ({percentage(change['percent'])})"
    return text


def verdict(rows, gated, approved):
    """Flag every increase. Fail one above the threshold on an unapproved pull request."""
    failures, notes = [], []
    for row in rows:
        name = row["name"]
        if row["new"]:
            notes.append(f"`{name}` is a new workload with no base count.")
            continue
        if row["removed"]:
            notes.append(f"`{name}` is no longer measured.")
            continue
        grew = [metric for metric in METRICS if (row[metric]["delta"] or 0) > 0]
        if not grew:
            continue
        message = f"`{name}` rose by " + " and ".join(
            describe(row[metric], metric) for metric in grew
        ) + "."
        if not any(needs_approval(row[metric]) for metric in grew):
            notes.append(message)
        elif not gated:
            notes.append(f"{message} That is more than {APPROVAL_PERCENT}%.")
        elif approved:
            notes.append(
                f"{message} That is more than {APPROVAL_PERCENT}%. "
                f"Approved by the `{APPROVAL_LABEL}` label."
            )
        else:
            failures.append(
                f"{message} More than {APPROVAL_PERCENT}% needs owner approval. An owner "
                f"approves it by adding the `{APPROVAL_LABEL}` label, which runs CI again."
            )
    return failures, notes


def change_cell(change):
    if change["delta"] is None:
        return "-"
    return f"{number(change['delta'], True)} ({percentage(change['percent'])})"


def render(platform, rows, failures, notes, details):
    lines = [
        f"### Allocation counts · {platform}",
        "",
        *[f"* {detail}" for detail in details],
        "",
        "| Workload | Base allocations | Head allocations | Change "
        "| Base bytes | Head bytes | Change |",
        "|---|---:|---:|---:|---:|---:|---:|",
    ]
    for row in rows:
        cells = [f"`{row['name']}`"]
        for metric in METRICS:
            change = row[metric]
            cells += [number(change["base"]), number(change["head"]), change_cell(change)]
        lines.append("| " + " | ".join(cells) + " |")
    lines.append("")
    lines += [f"**Failed:** {message}" for message in failures]
    lines += [f"**Flagged:** {message}" for message in notes]
    if not failures and not notes:
        lines.append("No workload allocates more than its base.")
    return "\n".join(lines) + "\n"


def run(source, env):
    output = command(
        "cargo", "test", "--locked", "--workspace", "--test", TARGET, "--", "--nocapture",
        cwd=source, **env,
    )
    return parse(output)


def measure_base(root, base, env, details):
    """Run the head's workloads in a worktree of the base. None if it cannot."""
    if base is None:
        details.append("No parent commit, so there is no base to compare.")
        return None
    source = root / "base"
    # Cargo names workspace members' artifacts by relative path, so the base
    # needs its own target directory or it would replace the head's builds.
    env = dict(env, CARGO_TARGET_DIR=root / "target")
    try:
        with checkout(source, base):
            overlay(Path.cwd(), source)
            counts = run(source, env)
    except (RuntimeError, ValueError) as error:
        details.append(
            f"Base `{base[:12]}` could not run the head's workloads, so counts are not compared."
        )
        print(f"::warning::Allocation count base run failed: {error}", file=sys.stderr)
        return None
    details.append(f"Base `{base[:12]}`, the first parent, running the head's workloads.")
    return counts


def main():
    # The Windows console code page would mangle the summary in the job log.
    sys.stdout.reconfigure(encoding="utf-8")
    env = os.environ
    start = perf_counter()
    platform = f"{env.get('RUNNER_OS', sys.platform)} {env.get('RUNNER_ARCH', '')}".strip()
    head = command("git", "rev-parse", "HEAD")
    toolchain = tomllib.loads(Path("rust-toolchain.toml").read_text(encoding="utf-8"))
    toolchain = toolchain["toolchain"]["channel"]
    try:
        base = command("git", "rev-parse", "--verify", "--quiet", "HEAD^1^{commit}")
    except RuntimeError:
        base = None

    gated = env.get("GITHUB_EVENT_NAME") == "pull_request"
    event = {}
    if gated:
        event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    approved = APPROVAL_LABEL in labels(event)

    cargo = dict(RUSTUP_TOOLCHAIN=toolchain)
    details = [
        f"Test profile, Rust {toolchain} for both revisions. Each workload runs once to "
        "warm up, then three times with identical counts. The head runs in two processes "
        "that must agree.",
        f"Head `{head[:12]}`.",
    ]
    try:
        head_counts = repeated([run(Path.cwd(), cargo), run(Path.cwd(), cargo)])
    except (RuntimeError, ValueError) as error:
        message = f"Could not count allocations at the head: {error}"
        report(env, f"### Allocation counts · {platform}\n\n**Failed:** {message}\n")
        raise SystemExit(message)
    with tempfile.TemporaryDirectory(dir=env["RUNNER_TEMP"]) as directory:
        base_counts = measure_base(Path(directory).resolve(), base, cargo, details)

    rows = compare(base_counts or {}, head_counts)
    failures, notes = ([], []) if base_counts is None else verdict(rows, gated, approved)
    details.append(f"Measured in {perf_counter() - start:.0f} s.")
    report(env, render(platform, rows, failures, notes, details))
    for message in failures:
        print(f"::error::{message}", file=sys.stderr)
    if failures:
        raise SystemExit("Allocation counts failed. See the job summary for the table.")


if __name__ == "__main__":
    main()
