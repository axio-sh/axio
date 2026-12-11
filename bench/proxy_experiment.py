"""One program versus a launcher proxy. Measured on hosted runners.

    python3 bench/proxy_experiment.py --release BIN --proxy-bin BIN --gui-bin BIN --out results.json

Lays out both installs under a temp directory and writes JSON plus a
markdown table (also appended to $GITHUB_STEP_SUMMARY when that is set).
The "one program" side is measured twice so a delta can be compared with
run-to-run noise. Python 3.9+ standard library only.
"""

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import run as bench  # noqa: E402

EXE = ".exe" if os.name == "nt" else ""
VERSION_RUNS = 200
FRAME_RUNS = 30
REQUEST_RUNS = 30
WORK_LAUNCHES = 100
GUI_RUNS = 40
WARMUP = 2


def log(msg):
    print(f"[proxy {time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)


def spread(samples):
    """Median, p10, p90, min, max. Samples stay in order of measurement."""
    xs = [float(x) for x in samples if x is not None]
    s = sorted(xs)
    n = len(s)
    if not n:
        return {"n": 0, "median": None, "p10": None, "p90": None, "min": None, "max": None}
    def at(q):
        return s[min(n - 1, int(round(q * (n - 1))))]
    return {
        "n": n,
        "median": round(statistics.median(s), 4),
        "p10": round(at(0.10), 4),
        "p90": round(at(0.90), 4),
        "min": round(s[0], 4),
        "max": round(s[-1], 4),
    }


def judge(one_a, one_b, proxy):
    """A delta is beyond noise when it is larger than the two one-program medians differ."""
    if one_a is None or proxy is None:
        return {"one_a": one_a, "one_b": one_b, "proxy": proxy, "delta": None,
                "noise": None, "beyond_noise": False}
    noise = None if one_b is None else abs(one_a - one_b)
    delta = proxy - one_a
    beyond = noise is not None and abs(delta) > noise
    return {
        "one_a": round(one_a, 4),
        "one_b": None if one_b is None else round(one_b, 4),
        "proxy": round(proxy, 4),
        "delta": round(delta, 4),
        "noise": None if noise is None else round(noise, 4),
        "beyond_noise": beyond,
    }


def base_env(home, port):
    env = {
        "PATH": os.environ.get("PATH", os.defpath),
        "HOME": str(home / "home"),
        "TMPDIR": str(home / "tmp"),
        "TEMP": str(home / "tmp"),
        "TMP": str(home / "tmp"),
        "XDG_CONFIG_HOME": str(home / "config"),
        "XDG_CACHE_HOME": str(home / "cache"),
        "XDG_DATA_HOME": str(home / "data"),
        "XDG_STATE_HOME": str(home / "state"),
        "AXIO_HOME": str(home / "axio"),
        "STUB_BASE_URL": f"http://127.0.0.1:{port}",
        "STUB_API_KEY": "dummy",
        "AXIO_PERMISSION_MODE": "bypassPermissions",
        "NO_COLOR": "1",
        "TERM": "xterm-256color",
        "LC_ALL": "C",
    }
    # Drop the caller's provider so the stub is the only one.
    for key in list(os.environ):
        if key.endswith("_API_KEY") or key.endswith("_BASE_URL") or key in ("AXIO_MODEL", "AXIO_PROFILE"):
            continue
        if key not in env:
            env.setdefault(key, os.environ[key])
    return env


def fresh_home(root):
    home = Path(tempfile.mkdtemp(prefix="h", dir=root))
    for name in ("home", "tmp", "config", "cache", "data", "state", "axio", "work"):
        (home / name).mkdir()
    return home


def serve():
    """A local model that records when the first request byte is read."""

    class Handler(bench.http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.0"

        def handle(self):
            self.server.first_at.append(time.perf_counter())
            super().handle()

        def do_POST(self):
            n = int(self.headers.get("Content-Length", "0") or 0)
            if n:
                self.rfile.read(n)
            body = (
                'data: {"choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}\n\n'
                "data: [DONE]\n\n"
            ).encode()
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.send_header("content-length", str(len(body)))
            self.send_header("connection", "close")
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    srv = bench.http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    srv.daemon_threads = True
    srv.first_at = []
    threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.02}, daemon=True).start()
    return srv


def rss_now(pid):
    """Current resident bytes, or None."""
    if pid is None:
        return None
    if sys.platform.startswith("linux"):
        try:
            for line in Path(f"/proc/{pid}/status").read_text().splitlines():
                if line.startswith("VmRSS:"):
                    return int(line.split()[1]) * 1024
        except (OSError, ValueError, IndexError):
            return None
    if sys.platform == "darwin":
        try:
            text = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)],
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  check=False).stdout.decode().strip()
            return int(text) * 1024 if text.isdigit() else None
        except (OSError, ValueError):
            return None
    if os.name == "nt":
        return _win_working_set(pid, peak=False)
    return None


def _win_working_set(pid, peak):
    import ctypes
    from ctypes import wintypes
    PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    class COUNTERS(ctypes.Structure):
        _fields_ = [
            ("cb", wintypes.DWORD),
            ("PageFaultCount", wintypes.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
        ]
    handle = kernel.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
    if not handle:
        return None
    try:
        info = COUNTERS()
        info.cb = ctypes.sizeof(info)
        ok = psapi.GetProcessMemoryInfo(handle, ctypes.byref(info), info.cb)
        if not ok:
            return None
        return int(info.PeakWorkingSetSize if peak else info.WorkingSetSize)
    finally:
        kernel.CloseHandle(handle)


def _win_children(parent):
    import ctypes
    from ctypes import wintypes
    TH32CS_SNAPPROCESS = 0x00000002
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    class ENTRY(ctypes.Structure):
        _fields_ = [
            ("dwSize", wintypes.DWORD),
            ("cntUsage", wintypes.DWORD),
            ("th32ProcessID", wintypes.DWORD),
            ("th32DefaultHeapID", ctypes.POINTER(ctypes.c_ulong)),
            ("th32ModuleID", wintypes.DWORD),
            ("cntThreads", wintypes.DWORD),
            ("th32ParentProcessID", wintypes.DWORD),
            ("pcPriClassBase", ctypes.c_long),
            ("dwFlags", wintypes.DWORD),
            ("szExeFile", ctypes.c_char * 260),
        ]
    snap = kernel.CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
    if snap == ctypes.c_void_p(-1).value or snap == -1:
        return []
    found = []
    try:
        entry = ENTRY()
        entry.dwSize = ctypes.sizeof(entry)
        if not kernel.Process32First(snap, ctypes.byref(entry)):
            return []
        while True:
            if entry.th32ParentProcessID == parent:
                found.append(int(entry.th32ProcessID))
            if not kernel.Process32Next(snap, ctypes.byref(entry)):
                break
    finally:
        kernel.CloseHandle(snap)
    return found


class Watch:
    """Peak resident bytes of a live process, and of its children on Windows."""

    def __init__(self, pid):
        self.pid = pid
        self.peak = rss_now(pid)
        self.proxy_peak = self.peak if os.name == "nt" else None
        self.child_peak = None
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()

    def _run(self):
        while not self._stop.is_set():
            cur = rss_now(self.pid)
            if cur is not None:
                self.peak = cur if self.peak is None else max(self.peak, cur)
                if os.name == "nt":
                    self.proxy_peak = self.peak
            if os.name == "nt":
                for child in _win_children(self.pid):
                    got = _win_working_set(child, peak=True)
                    if got is not None:
                        self.child_peak = got if self.child_peak is None else max(self.child_peak, got)
                        self.peak = max(self.peak or 0, self.child_peak)
            self._stop.wait(0.005)

    def close(self):
        self._stop.set()
        self._thread.join(timeout=1)
        return {"peak_rss_bytes": self.peak, "proxy_rss_bytes": self.proxy_peak,
                "child_rss_bytes": self.child_peak}


def run_exit(exe, args, env, cwd, timeout):
    """Time a process that should exit. Peak RSS from wait4 on Unix, sampled on Windows."""
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        [str(exe), *args], cwd=str(cwd), env=env,
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    proxy_peak = None
    child_peak = None
    if os.name == "nt":
        watch = Watch(proc.pid)
        try:
            out, err = proc.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.kill()
            out, err = proc.communicate()
            watch.close()
            raise RuntimeError(f"timed out {args}: {err[-300:]!r}")
        mem = watch.close()
        peak, proxy_peak, child_peak = mem["peak_rss_bytes"], mem["proxy_rss_bytes"], mem["child_rss_bytes"]
        code = proc.returncode
    else:
        out, err = b"", b""
        try:
            out, err = proc.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.communicate()
            raise RuntimeError(f"timed out {args}")
        code = proc.returncode
        # communicate reaped the child. resource.getrusage covers all children
        # of this process, which mixes runs. Use the Linux high-water file
        # only while alive; after exit, ask `ps` is too late. On Unix the
        # kernel still reports the child via wait4 if we wait ourselves.
        peak = None
    if code != 0:
        raise RuntimeError(f"exit {code}: {args} stderr={err[-400:]!r} stdout={out[-200:]!r}")
    return {"wall_ms": (time.perf_counter() - t0) * 1000, "peak": peak,
            "proxy_peak": proxy_peak, "child_peak": child_peak, "stdout": out}


def timed_exit(exe, args, env, cwd, timeout):
    t0 = time.perf_counter()
    if os.name == "nt":
        return run_exit(exe, args, env, cwd, timeout)
    return _exit_unix_from(exe, args, env, cwd, timeout, t0)


def measure_version(exe, root, runs):
    walls, peaks, proxy_peaks = [], [], []
    for i in range(runs + WARMUP):
        home = fresh_home(root)
        env = base_env(home, 9)
        got = timed_exit(exe, ["--version"], env, home / "work", 20)
        if b"axio" not in got["stdout"]:
            raise RuntimeError(f"--version did not name axio: {got['stdout']!r}")
        if i >= WARMUP:
            walls.append(got["wall_ms"])
            peaks.append(got["peak"])
            proxy_peaks.append(got["proxy_peak"])
        shutil.rmtree(home, ignore_errors=True)
    return pack(walls, peaks, proxy_peaks)


def measure_request_precise(exe, root, runs, args):
    """Start time is taken in this function so the first stub read is comparable."""
    srv = serve()
    walls, peaks, proxy_peaks, firsts = [], [], [], []
    try:
        for i in range(runs + WARMUP):
            home = fresh_home(root)
            env = base_env(home, srv.server_address[1])
            before = len(srv.first_at)
            t0 = time.perf_counter()
            if os.name == "nt":
                got = _exit_from(exe, args, env, home / "work", 30, t0)
            else:
                got = _exit_unix_from(exe, args, env, home / "work", 30, t0)
            if len(srv.first_at) <= before:
                raise RuntimeError(
                    f"no request for {args}: stdout={got['stdout'][-400:]!r} stderr={got['stderr'][-400:]!r}"
                )
            if i >= WARMUP:
                walls.append(got["wall_ms"])
                peaks.append(got["peak"])
                proxy_peaks.append(got["proxy_peak"])
                firsts.append((srv.first_at[before] - t0) * 1000)
            shutil.rmtree(home, ignore_errors=True)
    finally:
        srv.shutdown()
    out = pack(walls, peaks, proxy_peaks)
    out["first_request_ms"] = spread(firsts)
    return out


def _exit_unix_from(exe, args, env, cwd, timeout, t0):
    proc = subprocess.Popen(
        [str(exe), *args], cwd=str(cwd), env=env,
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    boxes = [b"", b""]

    def drain(stream, i):
        boxes[i] = stream.read()

    threads = [threading.Thread(target=drain, args=(proc.stdout, 0)),
               threading.Thread(target=drain, args=(proc.stderr, 1))]
    for t in threads:
        t.start()
    deadline = t0 + timeout
    peak, code = None, None
    while time.perf_counter() < deadline:
        try:
            pid, status, usage = os.wait4(proc.pid, os.WNOHANG)
        except ChildProcessError:
            break
        if pid:
            peak = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
            code = os.waitstatus_to_exitcode(status)
            break
        time.sleep(0.002)
    else:
        proc.kill()
        try:
            os.wait4(proc.pid, 0)
        except ChildProcessError:
            pass
        for t in threads:
            t.join(timeout=1)
        raise RuntimeError(f"timed out {args}")
    for t in threads:
        t.join(timeout=5)
    if code != 0:
        raise RuntimeError(f"exit {code}: {args} stderr={boxes[1][-400:]!r} stdout={boxes[0][-200:]!r}")
    return {"wall_ms": (time.perf_counter() - t0) * 1000, "peak": peak, "proxy_peak": None,
            "stdout": boxes[0], "stderr": boxes[1]}


def _exit_from(exe, args, env, cwd, timeout, t0):
    proc = subprocess.Popen(
        [str(exe), *args], cwd=str(cwd), env=env,
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    watch = Watch(proc.pid)
    try:
        out, err = proc.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        proc.kill()
        out, err = proc.communicate()
        watch.close()
        raise RuntimeError(f"timed out {args}: {err[-300:]!r}")
    mem = watch.close()
    if proc.returncode != 0:
        raise RuntimeError(f"exit {proc.returncode}: {args} stderr={err[-400:]!r} stdout={out[-200:]!r}")
    return {"wall_ms": (time.perf_counter() - t0) * 1000, "peak": mem["peak_rss_bytes"],
            "proxy_peak": mem["proxy_rss_bytes"], "stdout": out, "stderr": err}


def measure_work(exe, root, launches):
    srv = serve()
    walls, peaks, proxy_peaks = [], [], []
    try:
        t0 = time.perf_counter()
        for _ in range(launches):
            home = fresh_home(root)
            env = base_env(home, srv.server_address[1])
            start = time.perf_counter()
            if os.name == "nt":
                got = _exit_from(exe, ["work", "-m", "stub/m", "--max-turns", "1", "reply with ok"],
                                 env, home / "work", 60, start)
            else:
                got = _exit_unix_from(exe, ["work", "-m", "stub/m", "--max-turns", "1", "reply with ok"],
                                      env, home / "work", 60, start)
            walls.append(got["wall_ms"])
            peaks.append(got["peak"])
            proxy_peaks.append(got["proxy_peak"])
            shutil.rmtree(home, ignore_errors=True)
        total = (time.perf_counter() - t0) * 1000
    finally:
        srv.shutdown()
    out = pack(walls, peaks, proxy_peaks)
    out["total_ms"] = round(total, 4)
    return out


def measure_gui(exe, root, runs):
    walls, peaks, proxy_peaks = [], [], []
    for i in range(runs + WARMUP):
        home = fresh_home(root)
        env = base_env(home, 9)
        got = timed_exit(exe, ["gui"], env, home / "work", 20)
        if b"gui stand-in" not in got["stdout"]:
            raise RuntimeError(f"gui piece did not answer: {got['stdout']!r}")
        if i >= WARMUP:
            walls.append(got["wall_ms"])
            peaks.append(got["peak"])
            proxy_peaks.append(got["proxy_peak"])
        shutil.rmtree(home, ignore_errors=True)
    return pack(walls, peaks, proxy_peaks)


def measure_frame(exe, root, runs):
    """Pty: first byte and the drawn prompt. Then one key, to show the prompt takes it."""
    if not bench.HAS_PTY:
        return measure_first_byte(exe, root, runs)
    srv = bench.stub()
    firsts, prompts, keys, peaks = [], [], [], []
    try:
        for i in range(runs + WARMUP):
            tui = bench.Tui(root, srv, ["--no-session"], exe=exe)
            try:
                t_ready, end = tui.wait_for(bench.READY)
                t_key = tui.send("z")
                t_echo, _ = tui.wait_for(b"z", end)
                usage = tui.close()
            except Exception:
                try:
                    tui.close()
                except Exception:
                    pass
                raise
            if i >= WARMUP:
                firsts.append((tui.chunks[0][0] - tui.t0) * 1000)
                prompts.append((t_ready - tui.t0) * 1000)
                keys.append((t_echo - tui.t0) * 1000)
                peaks.append(usage["peak_rss_bytes"])
    finally:
        srv.shutdown()
    return {
        "first_output_ms": spread(firsts),
        "prompt_ready_ms": spread(prompts),
        "key_accepted_ms": spread(keys),
        "peak_rss_bytes": spread(peaks),
        "proxy_rss_bytes": spread([]),
        "windows_note": None,
    }


def _read_some(stream, box):
    try:
        box["b"] = stream.read(1)
    except Exception as exc:
        box["e"] = exc


def measure_first_byte(exe, root, runs):
    """Windows has no Python pty. Time process start to the first stdout byte.

    The TUI may never write when stdout is a pipe (it waits on a console).
    One probe decides that. A hang here used to consume the whole job.
    """
    walls, peaks, proxy_peaks = [], [], []
    note = "no pty: first stdout byte only; the prompt and keys were not measured"
    for i in range(runs + WARMUP):
        home = fresh_home(root)
        env = base_env(home, 9)
        t0 = time.perf_counter()
        proc = subprocess.Popen(
            [str(exe), "--no-session"], cwd=str(home / "work"), env=env,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        watch = Watch(proc.pid) if os.name == "nt" else None
        box = {}
        reader = threading.Thread(target=_read_some, args=(proc.stdout, box), daemon=True)
        reader.start()
        reader.join(3)
        chunk = box.get("b")
        if reader.is_alive() or not chunk:
            proc.kill()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass
            if watch:
                watch.close()
            shutil.rmtree(home, ignore_errors=True)
            note = ("no pty, and the TUI wrote no stdout byte within 3s "
                    "(a pipe is not a console). First frame, prompt and keys were not measured.")
            return {
                "first_output_ms": spread([]),
                "prompt_ready_ms": spread([]),
                "key_accepted_ms": spread([]),
                "peak_rss_bytes": spread([]),
                "proxy_rss_bytes": spread([]),
                "windows_note": note,
            }
        first = (time.perf_counter() - t0) * 1000
        proc.kill()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            pass
        mem = watch.close() if watch else {"peak_rss_bytes": None, "proxy_rss_bytes": None}
        if i >= WARMUP:
            walls.append(first)
            peaks.append(mem["peak_rss_bytes"])
            proxy_peaks.append(mem["proxy_rss_bytes"])
        shutil.rmtree(home, ignore_errors=True)
    return {
        "first_output_ms": spread(walls),
        "prompt_ready_ms": spread([]),
        "key_accepted_ms": spread([]),
        "peak_rss_bytes": spread(peaks),
        "proxy_rss_bytes": spread(proxy_peaks),
        "windows_note": note,
    }


def pack(walls, peaks, proxy_peaks):
    return {
        "wall_ms": spread(walls),
        "peak_rss_bytes": spread(peaks),
        "proxy_rss_bytes": spread(proxy_peaks),
    }


def layout(root, release, proxy_bin, gui_bin):
    one = root / "one"
    prox = root / "proxy"
    pieces = prox / "pieces"
    for path in (one, pieces):
        path.mkdir(parents=True)
    name = "axio" + EXE
    shutil.copy2(release, one / name)
    shutil.copy2(proxy_bin, prox / name)
    shutil.copy2(release, pieces / name)
    shutil.copy2(gui_bin, pieces / ("gui" + EXE))
    for alias in ("ax", "axio-full", "axio-min"):
        shutil.copy2(proxy_bin, prox / (alias + EXE))
        dest = pieces / (alias + EXE)
        try:
            os.link(pieces / name, dest)
        except OSError:
            shutil.copy2(release, dest)
    lines = [
        "version=0.14.0-proxy",
        f"tui={pieces / name}",
        f"gui={pieces / ('gui' + EXE)}",
        "",
    ]
    (prox / "axio.pieces").write_text("\n".join(lines), encoding="utf-8")
    return one / name, prox / name


def metric_rows(case, one_a, one_b, proxy):
    """Flatten the numeric spreads into judge() rows."""
    rows = []
    keys = sorted(set(one_a) | set(proxy))
    for key in keys:
        a, b, p = one_a.get(key), one_b.get(key) if one_b else None, proxy.get(key)
        if not isinstance(a, dict) or "median" not in a:
            continue
        bmed = None if not isinstance(b, dict) else b.get("median")
        pmed = None if not isinstance(p, dict) else p.get("median")
        row = judge(a.get("median"), bmed, pmed)
        row["case"] = case
        row["metric"] = key
        row["one_spread"] = None if a.get("p10") is None else f"{a['p10']}–{a['p90']}"
        row["proxy_spread"] = None if not isinstance(p, dict) or p.get("p10") is None else f"{p['p10']}–{p['p90']}"
        row["one_n"] = a.get("n")
        row["proxy_n"] = None if not isinstance(p, dict) else p.get("n")
        rows.append(row)
    return rows


def markdown(report):
    lines = [
        f"## Proxy experiment ({report['os']})",
        "",
        f"Proxy size: {report['proxy_bytes']} bytes. One program: {report['one_bytes']} bytes.",
        "",
        "Delta is proxy median minus the first one-program median. "
        "Noise is the absolute difference of the two one-program medians. "
        "Beyond noise means the absolute delta is larger than that.",
        "",
        "| Case | Metric | One median | One p10–p90 | Proxy median | Proxy p10–p90 | Delta | Noise | Beyond noise |",
        "|---|---|---:|---|---:|---|---:|---:|---|",
    ]
    for row in report["rows"]:
        lines.append(
            "| {case} | {metric} | {one_a} | {one_spread} | {proxy} | {proxy_spread} | {delta} | {noise} | {beyond} |".format(
                case=row["case"],
                metric=row["metric"],
                one_a=row["one_a"],
                one_spread=row["one_spread"] or "",
                proxy=row["proxy"],
                proxy_spread=row["proxy_spread"] or "",
                delta=row["delta"],
                noise=row["noise"],
                beyond="yes" if row["beyond_noise"] else "no",
            )
        )
    if report.get("notes"):
        lines += ["", "Notes:"]
        lines += [f"- {n}" for n in report["notes"]]
    return "\n".join(lines) + "\n"


def measure_side(exe, root, kind):
    log(f"{kind} version")
    version = measure_version(exe, root, VERSION_RUNS)
    log(f"{kind} frame")
    frame = measure_frame(exe, root, FRAME_RUNS)
    log(f"{kind} -p")
    request = measure_request_precise(
        exe, root, REQUEST_RUNS,
        ["--no-session", "--no-project-config", "-m", "stub/m", "-p", "hi"],
    )
    log(f"{kind} work x{WORK_LAUNCHES}")
    work = measure_work(exe, root, WORK_LAUNCHES)
    if kind == "proxy":
        log(f"{kind} gui")
        gui = measure_gui(exe, root, GUI_RUNS)
    else:
        gui = None
    return {"version": version, "frame": frame, "print": request, "work": work, "gui": gui}


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--release", type=Path, required=True)
    ap.add_argument("--proxy-bin", type=Path, required=True)
    ap.add_argument("--gui-bin", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    for path in (args.release, args.proxy_bin, args.gui_bin):
        if not path.is_file():
            ap.error(f"missing {path}")
    notes = []
    notes.append("On Unix the proxy execs the piece, so the proxy has no resident size of its own after the hand-off. On Windows it stays alive and proxy_rss_bytes is its sampled working set.")
    with tempfile.TemporaryDirectory(prefix="axio-proxy-exp-") as raw:
        root = Path(raw).resolve()
        one, prox = layout(root, args.release, args.proxy_bin, args.gui_bin)
        log("one program, pass A")
        one_a = measure_side(one, root, "one")
        log("one program, pass B (noise)")
        one_b = measure_side(one, root, "one")
        log("proxy")
        proxy = measure_side(prox, root, "proxy")
        for side in (one_a, one_b, proxy):
            note = (side.get("frame") or {}).get("windows_note")
            if note and note not in notes:
                notes.append(note)
    rows = []
    for case in ("version", "frame", "print", "work"):
        rows.extend(metric_rows(case, one_a[case], one_b[case], proxy[case]))
    total = judge(one_a["work"]["total_ms"], one_b["work"]["total_ms"], proxy["work"]["total_ms"])
    total.update(case="work", metric="total_ms", one_spread="", proxy_spread="",
                 one_n=WORK_LAUNCHES, proxy_n=WORK_LAUNCHES)
    rows.append(total)
    # The one program has no gui piece. Compare the hand-off only with itself
    # left blank is not noise. Report the proxy numbers and skip the judge.
    if proxy["gui"]:
        for key, block in proxy["gui"].items():
            if isinstance(block, dict) and "median" in block:
                rows.append({
                    "case": "gui", "metric": key, "one_a": None, "one_b": None,
                    "proxy": block["median"], "delta": None, "noise": None,
                    "beyond_noise": False,
                    "one_spread": "",
                    "proxy_spread": None if block.get("p10") is None else f"{block['p10']}–{block['p90']}",
                    "one_n": None, "proxy_n": block.get("n"),
                })
    report = {
        "schema": 1,
        "os": platform.system(),
        "arch": platform.machine(),
        "proxy_bytes": args.proxy_bin.stat().st_size,
        "one_bytes": args.release.stat().st_size,
        "gui_bytes": args.gui_bin.stat().st_size,
        "one_a": one_a,
        "one_b": one_b,
        "proxy": proxy,
        "rows": rows,
        "notes": notes,
    }
    text = markdown(report)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    sys.stdout.write(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as fh:
            fh.write(text)
    log(f"wrote {args.out}")


if __name__ == "__main__":
    main()
