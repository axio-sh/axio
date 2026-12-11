"""Print a footprint table or remove per-chunk samples from a JSON report."""

import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from run import stats


NAMES = {"axio": "Axio", "pi": "Pi", "fx": "fx", "opencode": "OpenCode", "codex": "Codex CLI"}
PI_FIRST_RUN_ACTION = "Dismiss the Radius overlay with two Esc keys once its title is visible."
ROWS = (
    ("`--version` (ms)", "version_ms"),
    ("TUI ready (ms)", "prompt_ready_ms"),
    ("Idle RSS (MiB)", "idle_rss_mib"),
    ("Idle peak (MiB)", "idle_peak_mib"),
    ("RSS after first reply (MiB)", "long_reply_rss_mib"),
    ("RSS after {turns} turns (MiB)", "session_rss_mib"),
    ("Session peak (MiB)", "session_peak_mib"),
    ("Idle CPU (ms CPU/s)", "idle_cpu_msec_per_second"),
)


def slim_report(report):
    records = list(report["tools"].values())
    if "follow_up" in report:
        records.append(report["follow_up"]["fx_control"])
    for record in records:
        for run in record["runs"]:
            delays = run.pop("token_delays_ms", None)
            if delays is not None:
                latency = stats([delay for delay in delays if delay is not None], "ms")
                latency.pop("samples", None)
                latency["eligible_chunks"] = len(delays)
                run["token_to_pty_ms"] = latency
            if "server_chunk_spacing_ms" in run:
                run["server_chunk_spacing_ms"].pop("samples", None)
    report["schema"] = 2


def spread(stat):
    return f"[{stat['min']:.2f}–{stat['max']:.2f}]"


def measurement(stat):
    if not stat["n"]:
        return "—"
    return f"{stat['median']:.2f} {spread(stat)} ({stat['n']})"


def latency_measurement(stat):
    if not stat["n"]:
        return "—"
    p95 = f"{stat['p95']:.2f}" if "p95" in stat else "—"
    return f"{stat['median']:.2f} / {p95} {spread(stat['run_medians'])} ({stat['runs']})"


def table(report, pair=None):
    tools = report["tools"]
    records = list(tools.values())
    turns = len(report["session_chunks_per_turn"])

    def row(label, cells):
        return "| " + " | ".join([label, *cells]) + " |"

    yield row("Measure", [NAMES[name] for name in tools])
    yield row("---", ["---:"] * len(tools))
    for label, field in ROWS:
        if pair is not None and field == "prompt_ready_ms":
            yield row(label, [measurement(pair["tools"][name]["summaries"]["paragraph"][field])
                              for name in tools])
            if "pi" in tools and report.get("pi_startup_action") == PI_FIRST_RUN_ACTION:
                yield row("Pi first-run TUI ready (ms)", [
                    measurement(tools[name]["summary"][field]) if name == "pi" else "—" for name in tools
                ])
            continue
        yield row(label.format(turns=turns), [measurement(record["summary"][field]) for record in records])
    yield row("Install payload (MiB, one reading)",
              [f"{record['install']['allocated_bytes'] / 2**20:.2f}" for record in records])
    if pair is None:
        yield row("Chunk to PTY (ms)",
                  [latency_measurement(record["summary"]["token_to_pty_ms"]) for record in records])
    else:
        for stream, label in (("paragraph", "paragraph"), ("newline", "newline-rich")):
            yield row(f"Chunk to PTY, {label} (ms)", [
                latency_measurement(pair["tools"][name]["summaries"][stream]["token_to_pty_ms"])
                for name in tools
            ])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    output = parser.add_mutually_exclusive_group()
    output.add_argument("--slim", action="store_true", help="print JSON with per-run summaries")
    output.add_argument("--latency-pair", type=Path, help="combine session and paired-latency reports")
    args = parser.parse_args()
    report = json.loads(args.report.read_text())
    if args.slim:
        slim_report(report)
        print(json.dumps(report, indent=2, allow_nan=False))
    else:
        pair = json.loads(args.latency_pair.read_text()) if args.latency_pair else None
        print("\n".join(table(report, pair)))


if __name__ == "__main__":
    main()
