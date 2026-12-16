"""Time a prebuilt axio in a pseudo-terminal: launch to the editable prompt
and key press to echo while idle and streaming. Offline and opt-in.

Each launch gets a new private home, data folder and working folder, a
minimal environment with no keys and the scripted provider, so no settings,
credentials, secret store or network are read. Every wait is bounded, and
a failed session is stopped before its temporary folder is removed.
"""
import argparse
from contextlib import contextmanager
import errno
import json
import math
import os
from pathlib import Path
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import time

if os.name == "posix":
    import fcntl
    import termios

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/ask/answer.json"
PLATFORMS = ("linux", "darwin")
ROWS, COLS = 30, 80
# Starting targets from the performance guide, in milliseconds. They guide
# work; they are not gates.
TARGETS = dict(first_frame=20, echo=8, streaming_echo=16)
PHASES = ("spawn", "setup_wait", "remaining_frame")
QUIET = 0.1
# A printable character absent from the fresh scripted editor and status row.
PROBE = b"^"
PULSE = re.compile(r"Pulse([0-9]{5})\.")

ESCAPES = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b.|[\x00-\x1f\x7f]")
DEVICE_ATTRIBUTES = re.compile(rb"\x1b\[0?c")
SYNC = re.compile(rb"\x1b\[\?2026([hl])")


def require_platform(platform=sys.platform):
    if platform not in PLATFORMS:
        raise SystemExit("terminal latency is measured on Linux and macOS only")


def visible(data):
    return ESCAPES.sub(b"", data).decode("utf-8", "replace").replace(" ", "")


def framed(data):
    """Whether no synchronized update is still open."""
    toggles = SYNC.findall(data)
    return not toggles or toggles[-1] == b"l"


def environment(home):
    return dict(
        PATH="/usr/bin:/bin", HOME=str(home), USERPROFILE=str(home), TERM="xterm-256color",
        TMPDIR=str(home / "tmp"), AXIO_DIR=str(home / "data"), AXIO_DEV_SCRIPT=str(FIXTURE),
        XDG_CONFIG_HOME=str(home / "config"), XDG_DATA_HOME=str(home / "local"),
        XDG_CACHE_HOME=str(home / "cache"), XDG_STATE_HOME=str(home / "state"),
    )


class Terminal:
    """One session on a new pseudo-terminal, read and answered as a
    terminal without the kitty keyboard protocol would."""

    def __init__(self, binary, home, timeout, streaming=False):
        self.timeout = timeout
        self.data = b""
        self.answered = 0
        work = home / "work"
        work.mkdir(mode=0o700)
        (home / "tmp").mkdir(mode=0o700)
        env = environment(home)
        if streaming:
            script = home / "stream.json"
            steps = [step for i in range(2000)
                     for step in ({"text": f"Pulse{i:05d}.\n"}, {"pause_ms": 16})]
            script.write_text(json.dumps({"replies": [steps]}), encoding="utf-8")
            env["AXIO_DEV_SCRIPT"] = str(script)
        self.master, slave = os.openpty()
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
            os.set_blocking(self.master, False)
            self.entered = None
            self.start = time.perf_counter()
            self.child = subprocess.Popen(
                [str(binary)], stdin=slave, stdout=slave, stderr=slave, cwd=work,
                env=env, start_new_session=True, close_fds=True)
            self.spawned = time.perf_counter()
        except BaseException:
            os.close(self.master)
            raise
        finally:
            os.close(slave)

    def read(self, until):
        """Reads until `until(data)` holds, returning when it first did."""
        deadline = time.perf_counter() + self.timeout
        while True:
            remaining = deadline - time.perf_counter()
            if remaining <= 0:
                return None
            if not select.select([self.master], [], [], remaining)[0]:
                continue
            try:
                chunk = os.read(self.master, 65536)
            except BlockingIOError:
                continue
            except OSError:
                chunk = b""
            now = time.perf_counter()
            if not chunk:
                raise RuntimeError("the session exited")
            self.data += chunk
            if self.entered is None and b"\x1b[?2004h" in self.data:
                self.entered = now
            queries = len(DEVICE_ATTRIBUTES.findall(self.data))
            if queries > self.answered:
                self.write(b"\x1b[?62;22c" * (queries - self.answered))
                self.answered = queries
            if until(self.data):
                return now

    def quiet(self):
        """Waits until the session has written nothing for a while."""
        deadline = time.perf_counter() + self.timeout
        while time.perf_counter() < deadline:
            if not select.select([self.master], [], [], QUIET)[0]:
                return
            self.read(lambda _: True)
        raise TimeoutError("the session kept writing while idle")

    def write(self, data):
        deadline = time.perf_counter() + self.timeout
        while data:
            if time.perf_counter() > deadline:
                raise TimeoutError("the session stopped reading input")
            try:
                data = data[os.write(self.master, data):]
            except BlockingIOError:
                select.select([], [self.master], [], 0.01)

    def first_frame(self):
        ready = self.read(lambda data: self.entered is not None and "AskAxio" in visible(data)
                          and framed(data))
        if ready is None:
            raise TimeoutError("no editable prompt before the timeout")
        return ready - self.start

    def reset(self):
        self.data = b""
        self.answered = 0

    def echo(self, streaming=False):
        if not streaming:
            self.quiet()
        if PROBE.decode() in visible(self.data):
            raise RuntimeError("echo probe already appears in the frame")
        self.reset()
        sent = time.perf_counter()
        self.write(PROBE)
        shown = self.read(lambda data: PROBE.decode() in visible(data) and framed(data))
        if shown is None:
            raise TimeoutError("no echo before the timeout")
        self.reset()
        self.write(b"\x7f")
        if self.read(lambda data: "AskAxio" in visible(data) and framed(data)) is None:
            raise TimeoutError("Backspace did not restore the empty editor")
        return shown - sent

    def progress(self, previous):
        """Require a new numbered line. Redraws of old lines do not count."""
        self.reset()

        def latest(data):
            return max(map(int, PULSE.findall(visible(data))), default=-1)

        if self.read(lambda data: framed(data) and latest(data) > previous) is None:
            raise TimeoutError("no progress in the scripted stream")
        return latest(self.data)

    def finish(self):
        self.write(b"\x04")
        # Exit messages can fill the slave buffer before the process exits.
        deadline = time.perf_counter() + self.timeout
        while self.child.poll() is None:
            remaining = deadline - time.perf_counter()
            if remaining <= 0:
                raise TimeoutError("session shutdown timed out")
            if select.select([self.master], [], [], remaining)[0]:
                try:
                    if not os.read(self.master, 65536):
                        break
                except BlockingIOError:
                    continue
                except OSError as error:
                    if error.errno != errno.EIO:
                        raise
                    break  # Linux reports a closed slave as EIO.
        try:
            status = self.child.wait(max(0, deadline - time.perf_counter()))
        except subprocess.TimeoutExpired as error:
            raise TimeoutError("session shutdown timed out") from error
        if status != 0:
            raise RuntimeError(f"session shutdown failed with status {status}")

    def close(self):
        try:
            if self.child.poll() is None:
                try:
                    os.killpg(self.child.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                self.child.wait(self.timeout)
        finally:
            os.close(self.master)


@contextmanager
def session(binary, timeout, streaming=False):
    binary = Path(binary).absolute()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError(f"not an executable file: {binary}")
    require_platform()
    with tempfile.TemporaryDirectory(prefix="axio-latency-") as root:
        terminal = Terminal(binary, Path(root).resolve(), timeout, streaming)
        try:
            yield terminal
            terminal.finish()
        finally:
            terminal.close()


def measure(binary, launches, keys, timeout):
    """Seconds from spawn to the editable prompt, and from each idle key press to echo."""
    result = {name: [] for name in ("first_frame", "echo", *PHASES)}
    for _ in range(launches):
        with session(binary, timeout) as terminal:
            result["first_frame"].append(terminal.first_frame())
            result["spawn"].append(terminal.spawned - terminal.start)
            result["setup_wait"].append(terminal.entered - terminal.spawned)
            result["remaining_frame"].append(result["first_frame"][-1] -
                                             (terminal.entered - terminal.start))
            for _ in range(keys):
                result["echo"].append(terminal.echo())
    return result


def measure_streaming(binary, launches, keys, timeout):
    """Separate launches keep the larger fixture out of startup samples."""
    samples = []
    for _ in range(launches):
        with session(binary, timeout, streaming=True) as terminal:
            terminal.first_frame()
            terminal.write(b"Count\r")
            pulse = terminal.progress(-1)
            for _ in range(keys):
                samples.append(terminal.echo(streaming=True))
                pulse = terminal.progress(pulse)
            terminal.reset()
            terminal.write(b"\x03")
            if terminal.read(lambda data: "Stopped." in visible(data) and framed(data)) is None:
                raise TimeoutError("the streaming turn did not stop")
    return samples


def summary(values):
    """Nearest-rank median and p95 and the maximum, in milliseconds."""
    ordered = sorted(values)
    rank = lambda p: round(ordered[math.ceil(p * len(ordered)) - 1] * 1000, 3)
    return dict(count=len(ordered), median=rank(0.5), p95=rank(0.95), max=rank(1))


def p95_launch(result):
    """Keep phases paired. Their individual p95 values can come from different launches."""
    frames = result["first_frame"]
    index = sorted(range(len(frames)), key=frames.__getitem__)[math.ceil(0.95 * len(frames)) - 1]
    phases = " ".join(f"{name}={round(result[name][index] * 1000, 3)}" for name in PHASES)
    return f"launch={index + 1} {phases} ms"


def misses(result):
    found = []
    for name, target in TARGETS.items():
        p95 = summary(result[name])["p95"]
        if p95 > target:
            found.append(f"{name} p95 {p95} ms > {target} ms")
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("binary", type=Path, help="a prebuilt axio, such as target/ship/axio")
    parser.add_argument("--launches", type=int, default=30, choices=range(1, 201), metavar="1-200")
    parser.add_argument("--keys", type=int, default=20, choices=range(1, 201), metavar="1-200")
    parser.add_argument("--timeout", type=float, default=5, help="seconds for each wait, at most 30")
    args = parser.parse_args()
    if not 0 < args.timeout <= 30:
        parser.error("--timeout must be above 0 and at most 30")
    require_platform()
    result = measure(args.binary, args.launches, args.keys, args.timeout)
    result["streaming_echo"] = measure_streaming(args.binary, args.launches, args.keys, args.timeout)
    for name, values in result.items():
        print(name, " ".join(f"{k}={v}" for k, v in summary(values).items()), "ms")
    print("first_frame_p95", p95_launch(result))
    for miss in misses(result):
        print("above target:", miss)


if __name__ == "__main__":
    main()
