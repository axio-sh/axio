"""External footprint measurements in the shared Linux benchmark image."""

import argparse
import datetime
from bisect import bisect_right
import json
import os
from pathlib import Path
import platform
import re
import shlex
import socket
import signal
import subprocess
import sys
import tempfile
import time

import pyte

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from run import READY, Tui, log, stats, stub
from replay import KEY, PROMPT, Replay
from report import slim_report

TOOLS = {
    "axio": ("/opt/axio/axio", [], "axio.env.example", None),
    "pi": ("/opt/pi/node_modules/.bin/pi", ["--provider", "stub", "--model", "test"],
           "pi.json", "home/.pi/agent/models.json"),
    "fx": ("/opt/fx/fx", [], "fx.json", "home/.fx/settings.json"),
    "opencode": ("/opt/opencode/opencode", [], "opencode.json", "config/opencode/opencode.json"),
    "codex": ("/opt/codex/bin/codex", [], "codex.toml", "home/.codex/config.toml"),
}
PROMPT_READY = {
    "axio": READY,
    "pi": b"0.0%/128k (auto)",
    "fx": b"Run /help for commands",
    "opencode": b"Benchmark stub",
    "codex": b"test default",
}
QUIT = {"axio": b"\x15\x04", "fx": b"\x03\x03", "pi": b"\x03\x03",
        "opencode": b"\x03\x03", "codex": b"\x03\x03"}
TIME = "/usr/bin/time"
INTERVAL = 0.008
TURNS = (1200,) + (120,) * 9
STREAMS = ("paragraph", "newline")
CLOCK_TICKS = os.sysconf("SC_CLK_TCK")
MIB = 1024**2
ANSI = re.compile(rb"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])")
STYLE = re.compile(rb"\x1b(?:\[[0-9;:]*m|\]8;[^\x07\x1b]*(?:\x07|\x1b\\))")
WORDS = re.compile(rb"w[0-9]{5}")
SCREEN_WORDS = re.compile(r"w[0-9]{5}")
# A non-rendering xterm peer still has to answer terminal capability queries.
TERMINAL_REPLIES = {
    b"\x1b[c": b"\x1b[?1;2c",
    b"\x1b[0c": b"\x1b[?1;2c",
    b"\x1b[>c": b"\x1b[>0;276;0c",
    b"\x1b[>0c": b"\x1b[>0;276;0c",
    b"\x1b[6n": b"\x1b[1;1R",
    b"\x1b[?996n": b"\x1b[?997;1n",
    b"\x1b[?u": b"\x1b[?0u",
    b"\x1b]10;?\x07": b"\x1b]10;rgb:ffff/ffff/ffff\x07",
    b"\x1b]11;?\x07": b"\x1b]11;rgb:0000/0000/0000\x07",
    b"\x1b]10;?\x1b\\": b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\",
    b"\x1b]11;?\x1b\\": b"\x1b]11;rgb:0000/0000/0000\x1b\\",
}
QUERIES = re.compile(b"|".join(re.escape(query) for query in TERMINAL_REPLIES))
MAX_QUERY_LENGTH = max(map(len, TERMINAL_REPLIES))


def configure(tool, root, env, base):
    _, _, filename, destination = TOOLS[tool]
    env["BENCH_API_KEY"] = KEY
    config = (HERE / "config" / filename).read_text().replace("@BASE@", base)
    if destination is None:
        env.update(line.split("=", 1) for line in config.splitlines())
    else:
        path = root / destination
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(config)
        if tool == "pi":
            path.with_name("settings.json").write_bytes((HERE / "config/pi-settings.json").read_bytes())


def children(pid):
    # Threads share one address space. Check each thread's children to find
    # subprocesses forked by worker threads as well as by the group leader.
    for path in Path(f"/proc/{pid}/task").glob("*/children"):
        try:
            yield from map(int, path.read_text().split())
        except FileNotFoundError:
            pass


def reap_adopted_children():
    """Reap CLI helpers that outlive the timed command in this PID namespace."""
    reaped = 0
    while pids := set(children(os.getpid())):
        for pid in pids:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        for pid in pids:
            os.waitpid(pid, 0)
        reaped += len(pids)
    return reaped


def sample_tree(wrapper):
    pending, seen = list(children(wrapper)), set()
    rss = hwm = ticks = 0
    while pending:
        pid = pending.pop()
        if pid in seen:
            continue
        seen.add(pid)
        pending.extend(children(pid))
        try:
            status = Path(f"/proc/{pid}/status").read_text()
            stat = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        except FileNotFoundError:
            continue
        memory = {key: int(kib) * 1024 for key, kib in
                  re.findall(r"^(VmRSS|VmHWM):\s+(\d+) kB", status, re.M)}
        rss += memory.get("VmRSS", 0)
        hwm += memory.get("VmHWM", 0)
        ticks += sum(map(int, stat[11:15]))  # utime, stime and reaped children's CPU
    return rss, hwm, ticks, len(seen)


class MeteredTui(Tui):
    def __init__(self, root, server, tool):
        exe, args, _, _ = TOOLS[tool]

        def setup(home, cwd, env):
            configure(tool, home, env, f"http://127.0.0.1:{server.server_port}")

        self.tool = tool
        self.scan_from = 0
        self.last_sample = 0
        self.peak = 0
        self.processes = 0
        super().__init__(root, server, args, exe=exe, configure=setup,
                         prefix=(TIME, "-v", "-o", str(root / "time.txt")))
        self.time_file = root / "time.txt"

    def measure(self):
        rss, hwm, ticks, processes = sample_tree(self.pid)
        self.peak = max(self.peak, hwm)
        self.processes = max(self.processes, processes)
        self.last_sample = time.perf_counter()
        return rss, ticks

    def pump(self, timeout):
        got = super().pump(min(timeout, 0.1))
        if got:
            start = max(0, self.scan_from - MAX_QUERY_LENGTH + 1)
            for match in QUERIES.finditer(self.out, start):
                if match.end() <= self.scan_from:
                    continue
                reply = TERMINAL_REPLIES[match[0]]
                if match[0] == b"\x1b[6n" and self.out[match.start() - 4:match.start()] == b"\x1b[2G":
                    reply = b"\x1b[1;2R"
                self.send(reply)
            self.scan_from = len(self.out)
        if time.perf_counter() - self.last_sample >= 0.1:
            self.measure()
        return got

    def finish(self):
        if self.reaped is None:
            try:
                self.send(QUIT[self.tool])
            except OSError:
                pass
            deadline = time.perf_counter() + 1.5
            while time.perf_counter() < deadline:
                self.pump(0.02)
                pid, status, usage = os.wait4(self.pid, os.WNOHANG)
                if pid:
                    self.reaped = (status, usage)
                    break
            else:
                for pid in children(self.pid):
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                deadline = time.perf_counter() + 1
                while time.perf_counter() < deadline:
                    self.pump(0.02)
                    pid, status, usage = os.wait4(self.pid, os.WNOHANG)
                    if pid:
                        self.reaped = (status, usage)
                        break
        if self.reaped is None:
            os.killpg(self.pid, signal.SIGKILL)
            self.reaped = os.wait4(self.pid, 0)[1:]
        os.close(self.fd)
        if not self.time_file.exists():
            return {}
        return dict(line.strip().rsplit(": ", 1) for line in self.time_file.read_text().splitlines()
                    if ": " in line)


def wait_for_prompt(tui, tool):
    ready, offset = tui.wait_for(PROMPT_READY[tool])
    if tool != "axio":
        frame_end = b"\x1b[?2026l\x1b[?25h" if tool == "fx" else b"\x1b[?2026l"
        ready, _ = tui.wait_for(frame_end, offset)
    return ready


def pump_until(tui, deadline):
    while (remaining := deadline - time.perf_counter()) > 0:
        tui.pump(remaining)


def wait_for_turn(tui, server, index, count):
    deadline = time.perf_counter() + count * INTERVAL + 12
    while time.perf_counter() < deadline:
        if len(server.requests) > index:
            record = server.requests[index]
            if record["complete"]:
                return record["completed_at"]
        tui.pump(0.05)
    raise TimeoutError(f"turn {index + 1} did not complete: {server.requests[-2:]}")


class ReplayScreen(pyte.Screen):
    def report_device_status(self, mode, **kwargs):
        # Queries were handled during capture; pyte 0.8 also passes private
        # modes to this callback, whose default signature only accepts mode.
        pass


def token_delays(tui, output_end, sent):
    """Timestamp complete words, including words drawn by in-place TUI updates."""
    expected = dict(sent)
    seen = {}
    data = bytes(tui.out[:output_end])
    chunk_times, chunk_offsets = zip(*tui.chunks)

    # Full writes can scroll through the screen before the next read. Track
    # the original byte offset after removing only styling and hyperlinks.
    clean, removed_at, removed_bytes = bytearray(), [], [0]
    start = 0
    for match in STYLE.finditer(data):
        clean.extend(data[start:match.start()])
        removed_at.append(len(clean))
        removed_bytes.append(removed_bytes[-1] + match.end() - match.start())
        start = match.end()
    clean.extend(data[start:])
    for match in WORDS.finditer(clean):
        token = match[0].decode()
        if token in expected and token not in seen:
            last = match.end() - 1
            original = last + removed_bytes[bisect_right(removed_at, last)]
            read_at = chunk_times[bisect_right(chunk_offsets, original) - 1]
            if read_at >= expected[token]:
                seen[token] = read_at

    screen = ReplayScreen(100, 30)
    stream = pyte.ByteStream(screen)
    for i, (read_at, offset) in enumerate(tui.chunks):
        if offset >= output_end:
            break
        end = chunk_offsets[i + 1] if i + 1 < len(chunk_offsets) else output_end
        stream.feed(data[offset:min(end, output_end)])
        if read_at >= sent[0][1]:
            for row in screen.dirty:
                line = screen.buffer[row]
                text = "".join(line[column].data for column in range(100))
                for token in SCREEN_WORDS.findall(text):
                    if token in expected and expected[token] <= read_at < seen.get(token, float("inf")):
                        seen[token] = read_at
        screen.dirty.clear()
    return [round((seen[word] - written_at) * 1000, 4) if word in seen else None
            for word, written_at in sent]


def interactive(tool, turns, settle, idle_seconds, stream):
    with tempfile.TemporaryDirectory() as work, stub(handler=Replay, interval=INTERVAL) as server:
        server.turns, server.auxiliary = turns, []
        server.newline_rich = stream == "newline"
        tui = MeteredTui(Path(work), server, tool)
        result = {"stream": stream}
        try:
            ready = wait_for_prompt(tui, tool)
            result["prompt_ready_ms"] = (ready - tui.t0) * 1000
            pump_until(tui, ready + settle)
            if idle_seconds:
                rss, ticks_start = tui.measure()
                idle_start = time.perf_counter()
                result["idle_rss_mib"] = rss / MIB
                pump_until(tui, idle_start + idle_seconds)
                _, ticks_end = tui.measure()
                result["idle_cpu_msec_per_second"] = (
                    (ticks_end - ticks_start) / CLOCK_TICKS * 1000 / (tui.last_sample - idle_start)
                )
                result["idle_peak_mib"] = tui.peak / MIB
            if server.requests:
                raise RuntimeError("a model request preceded the first prompt")

            first_reply_end = None
            for index, count in enumerate(turns):
                tui.send(f"{PROMPT} {index + 1:02d}")
                tui.drain(0.2)
                tui.send("\r")
                completed = wait_for_turn(tui, server, index, count)
                if index in (0, len(turns) - 1):
                    pump_until(tui, completed + settle)
                    rss, _ = tui.measure()
                    result["long_reply_rss_mib" if index == 0 else "session_rss_mib"] = rss / MIB
                    if index == 0:
                        first_reply_end = len(tui.out)
                else:
                    pump_until(tui, completed + 0.35)
            result["session_peak_mib"] = tui.peak / MIB
            if len(server.requests) != len(turns) or len(server.sent) != sum(turns):
                raise RuntimeError("replay did not match the expected request and chunk counts")
            sent = server.sent[:turns[0]]
            result["token_delays_ms"] = token_delays(tui, first_reply_end, sent)
            result["server_chunk_spacing_ms"] = stats([
                (end - start) * 1000 for (_, start), (_, end) in zip(sent, sent[1:])
            ], "ms")
        except (TimeoutError, RuntimeError, OSError) as error:
            tail = ANSI.sub(b"", bytes(tui.out[-5000:])).decode(errors="replace").strip()[-360:]
            result["error"] = f"{error} | TUI tail {tail!r}"
        finally:
            result["gnu_time"] = tui.finish()
            result["adopted_children_reaped"] = reap_adopted_children()
            result["max_observed_processes"] = tui.processes
            server.shutdown()
        result["requests"] = [{k: v for k, v in r.items() if k != "completed_at"}
                              for r in server.requests]
        result["auxiliary_requests"] = [{k: v for k, v in r.items() if k != "completed_at"}
                                        for r in server.auxiliary]
        result["get_paths"] = server.gets
        return result


def version_run(tool, warmup=False):
    exe, _, _, _ = TOOLS[tool]
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        tmp = root / "tmp"
        tmp.mkdir()
        home = root / "home"
        home.mkdir()
        env = {"PATH": os.environ["PATH"], "LANG": "C", "HOME": str(home), "TMPDIR": str(tmp),
               **{f"XDG_{key}_HOME": str(root / key.lower())
                  for key in ("CONFIG", "DATA", "CACHE", "STATE")}}
        if warmup:
            return subprocess.check_output([exe, "--version"], env=env, cwd=root,
                                           text=True, timeout=20).strip()
        path = root / "hyperfine.json"
        subprocess.run(["hyperfine", "-N", "--runs", "1", "--export-json", str(path),
                        shlex.join([exe, "--version"])], cwd=root, env=env, check=True,
                       stdout=subprocess.DEVNULL, timeout=20)
        return json.loads(path.read_text())["results"][0]["times"][0] * 1000


def disk_usage(path):
    def du(*args):
        line = subprocess.check_output(["du", "-s", *args, str(path)], text=True)
        return int(line.split()[0])

    return {"allocated_bytes": du("-B1"), "apparent_bytes": du("--apparent-size", "-B1")}


def rotated(tools, number):
    offset = number % len(tools)
    return tools[offset:] + tools[:offset]


def summarize(versions, runs, first_reply_count):
    summary = {"version_ms": stats(versions, "ms")}
    for field, unit in (
        ("prompt_ready_ms", "ms"), ("idle_rss_mib", "MiB"), ("idle_peak_mib", "MiB"),
        ("long_reply_rss_mib", "MiB"), ("session_rss_mib", "MiB"),
        ("session_peak_mib", "MiB"), ("idle_cpu_msec_per_second", "ms CPU/s"),
    ):
        summary[field] = stats([run[field] for run in runs if field in run], unit)
    summary["token_to_pty_ms"] = summarize_latency(runs, first_reply_count)
    return summary


def summarize_latency(runs, first_reply_count):
    token_runs = [[delay for delay in run["token_delays_ms"] if delay is not None]
                  for run in runs if "token_delays_ms" in run]
    pooled = [delay for run in token_runs for delay in run]
    tokens = stats(pooled, "ms")
    tokens.pop("samples", None)  # retained by run, including misses
    tokens["runs"] = len(token_runs)
    tokens["eligible_chunks"] = len(token_runs) * first_reply_count
    tokens["run_medians"] = stats([stats(run, "ms")["median"] for run in token_runs if run], "ms")
    return tokens


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--version-runs", type=int, default=30)
    parser.add_argument("--only", choices=TOOLS, nargs="+", default=list(TOOLS))
    parser.add_argument("--quick", action="store_true", help="short functional smoke check")
    parser.add_argument("--raw", action="store_true", help="include individual chunk timings")
    parser.add_argument("--latency-pair", action="store_true",
                        help="interleave paragraph and newline-rich first replies")
    parser.add_argument("--image-digest", required=True)
    parser.add_argument("--axio-commit", required=True)
    parser.add_argument("--host-cpu", required=True)
    args = parser.parse_args()
    if sys.platform != "linux" or os.getpid() != 1 or socket.if_nameindex() != [(1, "lo")]:
        parser.error("run as PID 1 in the benchmark image with Docker --network none")
    if args.runs < 1 or args.version_runs < 1:
        parser.error("run counts must be positive")
    tools = args.only
    turns, settle, idle_seconds = ((36, 24, 24), 0.6, 0.5) if args.quick else (TURNS, 2, 10)
    version_rounds = 1 if args.quick else args.version_runs
    if args.latency_pair:
        turns, idle_seconds, version_rounds = turns[:1], 0, 0
    rounds = 1 if args.quick else args.runs
    out = {
        "schema": 1,
        "image_digest": args.image_digest,
        "axio_source_commit": args.axio_commit,
        "started_at_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "host_cpu": args.host_cpu,
        "platform": platform.platform(),
        "libc": platform.libc_ver(),
        "cpu_quota": Path("/sys/fs/cgroup/cpu.max").read_text().strip(),
        "memory_limit_bytes": int(Path("/sys/fs/cgroup/memory.max").read_text().strip()),
        "load_before": list(os.getloadavg()),
        "hyperfine": subprocess.check_output(["hyperfine", "--version"], text=True).strip(),
        "gnu_time": subprocess.check_output([TIME, "--version"], text=True).splitlines()[0],
        "node": subprocess.check_output(["node", "--version"], text=True).strip(),
        "node_distribution": disk_usage(Path("/opt/node")),
        "node_executable": disk_usage(Path("/opt/node/bin/node")),
        "shared_search_dependencies": {
            name: disk_usage(Path("/usr/bin", name).resolve()) for name in ("fdfind", "rg")
        },
        "terminal": {"columns": 100, "rows": 30, "term": "xterm-256color"},
        "pi_startup_action": "Seed radiusIntroShown in the fresh home before starting the clock.",
        "session_chunks_per_turn": turns,
        "chunk_interval_ms": INTERVAL * 1000,
        "idle_rss_delay_s": settle,
        "idle_cpu_window_s": idle_seconds,
        "version_orders": [],
        "tui_orders": [],
        "latency_pair": args.latency_pair,
        "tools": {},
    }
    for tool in tools:
        version = version_run(tool, warmup=True)
        out["tools"][tool] = {
            "version": version,
            "install": disk_usage(Path("/opt") / tool),
            "first_frame_marker": PROMPT_READY[tool].decode(),
            "version_samples": [],
            "version_children_reaped": reap_adopted_children(),
            "runs": [],
        }
        log(f"{tool}: {version}")
    for index in range(version_rounds):
        order = rotated(tools, index)
        out["version_orders"].append(order)
        for tool in order:
            record = out["tools"][tool]
            record["version_samples"].append(version_run(tool))
            record["version_children_reaped"] += reap_adopted_children()
    for index in range(rounds):
        order = rotated(tools, index)
        out["tui_orders"].append(order)
        for position, tool in enumerate(order):
            streams = rotated(STREAMS, index + position) if args.latency_pair else STREAMS[:1]
            for stream in streams:
                log(f"round {index + 1}/{rounds}: {tool} ({stream})")
                result = interactive(tool, turns, settle, idle_seconds, stream)
                out["tools"][tool]["runs"].append(result)
                if "error" in result:
                    log(result["error"])
                else:
                    visible = sum(delay is not None for delay in result["token_delays_ms"])
                    log(f"{tool}: ready {result['prompt_ready_ms']:.1f} ms, {visible}/{turns[0]} chunks seen")
    for record in out["tools"].values():
        versions = record.pop("version_samples")
        if args.latency_pair:
            record["summaries"] = {}
            for stream in STREAMS:
                runs = [run for run in record["runs"] if run["stream"] == stream]
                record["summaries"][stream] = {
                    "prompt_ready_ms": stats([run["prompt_ready_ms"] for run in runs
                                              if "prompt_ready_ms" in run], "ms"),
                    "token_to_pty_ms": summarize_latency(runs, turns[0]),
                }
        else:
            record["summary"] = summarize(versions, record["runs"], turns[0])
    out["load_after"] = list(os.getloadavg())
    if not args.raw:
        slim_report(out)
    json.dump(out, sys.stdout, indent=2, allow_nan=False)
    print()
    return int(any("error" in run for record in out["tools"].values() for run in record["runs"]))


if __name__ == "__main__":
    raise SystemExit(main())
