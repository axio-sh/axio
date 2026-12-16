"""A fake executable plays Axio. Nothing here runs or times the real binary."""
import os
from pathlib import Path
import sys
import tempfile
import textwrap
import time
import unittest
from unittest.mock import patch

import terminal_latency

UNIX = sys.platform in terminal_latency.PLATFORMS

# Answers the device attributes query, then draws the editor and echoes
# each printable key in raw mode. Ctrl+D exits. Modes select faults.
FAKE = """\
#!{python}
import json, os, select, sys, termios, tty
report = {report!r}
mode = {mode!r}
with open(report, "w") as out:
    json.dump(dict(pid=os.getpid(), env=dict(os.environ), cwd=os.getcwd(),
                   tty=os.isatty(0) and os.isatty(1)), out)
if mode == "silent":
    while True:
        os.read(0, 1)
tty.setraw(0)
os.write(1, b"\\x1b[c")
reply = b""
while not reply.endswith(b"c"):
    reply += os.read(0, 1)
os.write(1, b"\\x1b[?2004h\\x1b[2J\\x1b[1;1H\\x1b[2mAsk \\x1b[0mAxio")
stream = None
while True:
    if stream is not None and not select.select([0], [], [], 0.02)[0]:
        os.write(1, stream[0]["text"].encode())
        if mode != "stalled":
            del stream[:2]
        continue
    key = os.read(0, 1)
    if key == b"\\r":
        with open(os.environ["AXIO_DEV_SCRIPT"]) as script:
            stream = json.load(script)["replies"][0]
    elif key == b"\\x03":
        stream = None
        if mode != "unstoppable":
            os.write(1, b"Stopped.")
    elif key == b"\\x04":
        assert stream is None
        os.write(1, b"\\x1b[?2004l")
        if mode == "verbose_exit":
            for _ in range(256):
                os.write(1, b"x" * 4096)
        sys.exit(1 if mode == "bad_exit" else 0)
    elif key == b"\\x7f":
        os.write(1, b"Ask Axio")
    elif mode == "redraw":
        os.write(1, b"Starting a new session")
    elif mode != "deaf":
        os.write(1, b"\\x1b[31m" + key + b"\\x1b[0m")
"""


@unittest.skipUnless(UNIX, "pseudo-terminals are measured on Linux and macOS")
class Harness(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.report = self.root / "report.json"

    def fake(self, mode="normal"):
        path = self.root / "axio"
        path.write_text(FAKE.format(python=sys.executable, report=str(self.report), mode=mode))
        path.chmod(0o755)
        return path

    def seen(self):
        import json
        return json.loads(self.report.read_text())

    def test_spawn_excludes_preparing_the_fixture_environment(self):
        clock = 0

        def prepare(home):
            nonlocal clock
            clock += 5
            return {}

        with patch("terminal_latency.environment", side_effect=prepare), \
                patch("terminal_latency.time.perf_counter", side_effect=lambda: clock), \
                patch("terminal_latency.subprocess.Popen"):
            terminal = terminal_latency.Terminal(self.root / "axio", self.root, 5)
            self.addCleanup(os.close, terminal.master)
            self.assertEqual(terminal.spawned - terminal.start, 0)

    def test_measures_first_frame_and_echo_then_cleans_up(self):
        result = terminal_latency.measure(self.fake(), launches=2, keys=3, timeout=5)
        self.assertEqual(len(result["first_frame"]), 2)
        self.assertEqual(len(result["echo"]), 6)
        for index, elapsed in enumerate(result["first_frame"]):
            parts = [result[name][index] for name in terminal_latency.PHASES]
            self.assertTrue(all(part >= 0 for part in parts))
            self.assertAlmostEqual(sum(parts), elapsed)
        for value in result["first_frame"] + result["echo"]:
            self.assertGreater(value, 0)
            self.assertLess(value, 5)
        seen = self.seen()
        self.assertTrue(seen["tty"])
        self.assertFalse(Path(seen["env"]["HOME"]).exists())
        with self.assertRaises(ProcessLookupError):
            os.kill(seen["pid"], 0)

    def test_session_is_isolated_offline_and_scripted(self):
        os.environ["OPENAI_API_KEY"] = "sk-synthetic"
        self.addCleanup(os.environ.pop, "OPENAI_API_KEY")
        terminal_latency.measure(self.fake(), launches=1, keys=1, timeout=5)
        env = self.seen()["env"]
        home = Path(env["HOME"])
        self.assertTrue(home.name.startswith("axio-latency-"))
        self.assertEqual(Path(self.seen()["cwd"]).parent, home)
        for name in ["AXIO_DIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"]:
            self.assertEqual(Path(env[name]).parent, home, name)
        self.assertEqual(env["AXIO_DEV_SCRIPT"], str(terminal_latency.FIXTURE))
        self.assertEqual(env["TERM"], "xterm-256color")
        self.assertEqual(Path(env["TMPDIR"]), Path(env["HOME"]) / "tmp")
        allowed = {"TMPDIR", "PATH", "HOME", "USERPROFILE", "TERM", "LANG", "AXIO_DIR", "AXIO_DEV_SCRIPT",
                   "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"}
        # The interpreter running the fake may add its own, such as locale coercion.
        extra = {name for name in env if not name.startswith(("__", "PYTHON", "LC_"))} - allowed
        self.assertEqual(extra, set())

    def test_a_session_that_never_draws_the_editor_is_killed_in_time(self):
        start = time.monotonic()
        with self.assertRaisesRegex(TimeoutError, "editable prompt"):
            terminal_latency.measure(self.fake("silent"), launches=1, keys=1, timeout=1)
        self.assertLess(time.monotonic() - start, 4)
        seen = self.seen()
        self.assertFalse(Path(seen["env"]["HOME"]).exists())
        with self.assertRaises(ProcessLookupError):
            os.kill(seen["pid"], 0)

    def test_a_key_that_is_never_echoed_fails(self):
        with self.assertRaisesRegex(TimeoutError, "echo"):
            terminal_latency.measure(self.fake("deaf"), launches=1, keys=1, timeout=1)
        with self.assertRaises(ProcessLookupError):
            os.kill(self.seen()["pid"], 0)

    def test_unrelated_redraw_does_not_count_as_echo(self):
        with self.assertRaisesRegex(TimeoutError, "echo"):
            terminal_latency.measure(self.fake("redraw"), launches=1, keys=1, timeout=1)

    def test_exit_output_is_drained(self):
        terminal_latency.measure(self.fake("verbose_exit"), launches=1, keys=1, timeout=2)

    def test_streaming_echo_requires_new_output_between_probes_and_a_clean_stop(self):
        samples = terminal_latency.measure_streaming(self.fake(), launches=2, keys=3, timeout=3)
        self.assertEqual(len(samples), 6)
        self.assertTrue(all(0 < elapsed < 3 for elapsed in samples))
        seen = self.seen()
        home = Path(seen["env"]["HOME"])
        self.assertEqual(Path(seen["env"]["AXIO_DEV_SCRIPT"]).parent, home)
        self.assertFalse(home.exists())
        with self.assertRaises(ProcessLookupError):
            os.kill(seen["pid"], 0)

    def test_redrawing_the_same_chunk_cannot_pass_as_streaming(self):
        with self.assertRaisesRegex(TimeoutError, "stream"):
            terminal_latency.measure_streaming(self.fake("stalled"), launches=1, keys=1, timeout=1)
        self.assertFalse(Path(self.seen()["env"]["HOME"]).exists())

    def test_streaming_shutdown_requires_a_stop_confirmation(self):
        with self.assertRaisesRegex(TimeoutError, "stop"):
            terminal_latency.measure_streaming(self.fake("unstoppable"), launches=1, keys=1, timeout=1)

    def test_failed_shutdown_is_not_a_successful_sample(self):
        with self.assertRaisesRegex(RuntimeError, "shutdown"):
            terminal_latency.measure(self.fake("bad_exit"), launches=1, keys=1, timeout=2)

    def test_missing_or_non_executable_binary_is_refused(self):
        plain = self.root / "plain"
        plain.write_text("")
        for path in [self.root / "absent", plain]:
            with self.assertRaisesRegex(ValueError, "executable"):
                terminal_latency.measure(path, launches=1, keys=1, timeout=1)


class Summary(unittest.TestCase):
    def test_rehearsal_offers_opt_in_unix_measurements(self):
        workflow = (terminal_latency.ROOT / ".github/workflows/rehearse.yml").read_text()
        self.assertIn("inputs.terminal_latency && runner.os != 'Windows'", workflow)
        self.assertLess(workflow.index("rehearse.py build"), workflow.index("terminal_latency.py target/ship/axio"))

    def test_nearest_rank_percentiles_in_milliseconds(self):
        values = [i / 1000 for i in range(1, 21)]
        result = terminal_latency.summary(values)
        self.assertEqual(result, dict(count=20, median=10.0, p95=19.0, max=20.0))

    def test_setup_marker_can_span_reads_or_share_the_first_frame(self):
        for chunks, expected in [
            ([b"notice", b"\x1b[?20", b"04h", b"Ask Axio"], 3),
            ([b"\x1b[?2004hAsk Axio"], 1),
        ]:
            terminal = object.__new__(terminal_latency.Terminal)
            terminal.master, terminal.data, terminal.answered = 1, b"", 0
            terminal.start, terminal.timeout, terminal.entered = 0, 30, None
            times = [0] + [tick for i in range(len(chunks)) for tick in (i, i + 1)]
            with patch("terminal_latency.time.perf_counter", side_effect=times), \
                    patch("terminal_latency.select.select", return_value=([1], [], [])), \
                    patch("terminal_latency.os.read", side_effect=chunks):
                self.assertEqual(terminal.first_frame(), len(chunks))
                self.assertEqual(terminal.entered, expected)

    def test_p95_breakdown_uses_one_launch_even_when_phase_peaks_differ(self):
        result = dict(first_frame=[0.020, 0.019] + [0.010] * 18,
                      spawn=[0.018, 0.001] + [0.002] * 18,
                      setup_wait=[0.001, 0.018] + [0.002] * 18,
                      remaining_frame=[0.001, 0.0] + [0.006] * 18)
        self.assertEqual(terminal_latency.p95_launch(result),
                         "launch=2 spawn=1.0 setup_wait=18.0 remaining_frame=0.0 ms")

    def test_target_check_reports_each_miss(self):
        result = dict(first_frame=[0.005] * 18 + [0.030] * 2, echo=[0.001] * 20,
                      streaming_echo=[0.016] * 20)
        self.assertEqual(terminal_latency.misses(result), ["first_frame p95 30.0 ms > 20 ms"])
        result["streaming_echo"] = [0.017] * 20
        self.assertEqual(terminal_latency.misses(result), [
            "first_frame p95 30.0 ms > 20 ms", "streaming_echo p95 17.0 ms > 16 ms"])

    def test_other_platforms_are_refused(self):
        with self.assertRaisesRegex(SystemExit, "Linux and macOS"):
            terminal_latency.require_platform("win32")


if __name__ == "__main__":
    unittest.main()
