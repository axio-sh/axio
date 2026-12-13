import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from performance import (
    INPUTS, checkout, cpu_percent, distribution, expected_counts, fixture_directory,
    main, parse_samples, table,
)


def trial():
    rows = ["precision page_bytes=4096 cpu_hz=100 clock_step_ns=20"]
    values = {"growth": "-4096", "idle": "30000000 30000000000"}
    for name, count in expected_counts(False).items():
        rows.extend([f"{name} {values.get(name, '1000000')}"] * count)
    return "\n".join(rows)


class PerformanceTests(unittest.TestCase):
    def test_nearest_rank_at_an_exact_boundary(self):
        self.assertEqual(distribution(range(200, 0, -1)), (100.5, 190))
        self.assertEqual(distribution(range(1, 31)), (15.5, 29))
        self.assertEqual(distribution([7]), (7, 7))

    def test_cpu_is_percent_of_one_core(self):
        self.assertAlmostEqual(cpu_percent(30_000_000, 30_000_000_000), 0.1)
        self.assertEqual(cpu_percent(0, 30_000_000_000), 0)
        with self.assertRaises(ValueError):
            cpu_percent(-1, 30_000_000_000)
        with self.assertRaises(ValueError):
            cpu_percent(1, 0)

    def test_counts_units_and_signed_resident_delta(self):
        _, samples = parse_samples(trial(), "linux")
        rendered = table(samples)
        self.assertIn("| runtime.version.warm | ms | 200 | 1 | 1 | 1 to 1 | 0 |", rendered)
        self.assertIn("| setup.peak | bytes | 30 | 1000000.0 | 1000000 |", rendered)
        self.assertIn("| runtime.peak | bytes | 30 | 1000000.0 | 1000000 |", rendered)
        self.assertIn("| growth | bytes | 3 | -4096, -4096, -4096 |", rendered)
        self.assertIn("| idle | % core | 3 | 0.1, 0.1, 0.1 |", rendered)

    def test_platform_counter_units_and_windows_transport(self):
        mac = trial().replace("cpu_hz=100", "cpu_ns_numer=125 cpu_ns_denom=3")
        parse_samples(mac, "darwin")
        windows = trial().replace("cpu_hz=100", "cpu_hz=10000000 qpc_hz=10000000")
        with self.assertRaisesRegex(ValueError, "transport"):
            parse_samples(windows, "win32")
        windows += "\ntransport.pilot 1" * 30 + "\ntransport.warm 2" * 200
        _, samples = parse_samples(windows, "win32")
        self.assertEqual(samples["transport.warm"], [2] * 200)

    def test_reject_partial_extra_or_malformed_data(self):
        data = trial()
        for bad in (
            data.rsplit("\n", 1)[0], data + "\ngrowth 1", data + "\nunknown 1",
            data.replace("cpu_hz=100", "cpu_hz=0"),
            data.replace("30000000000", "29999999999"),
            data.replace("peak 1000000", "peak 0"),
            data.replace("peak 1000000", "peak -1"),
            data.replace("demo.exit 1000000", "demo.exit 1.0"),
        ):
            with self.assertRaises(ValueError):
                parse_samples(bad, "linux")

    @patch("performance.command", return_value="a" * 40)
    def test_refuse_a_moved_branch_before_building(self, command):
        with patch.dict(os.environ, BASELINE_SHA="b" * 40):
            with self.assertRaises(SystemExit):
                main()
        command.assert_called_once_with("git", "rev-parse", "HEAD")

    @patch("performance.command", return_value="a" * 40)
    def test_refuse_unreviewed_inputs_before_building(self, command):
        head = "a" * 40
        with patch.dict(os.environ, BASELINE_SHA=head, GITHUB_SHA=head, WORKFLOW_SHA=head):
            with self.assertRaisesRegex(SystemExit, "measured input Cargo.toml"):
                main()
        command.assert_called_with("git", "rev-parse", "HEAD:Cargo.toml")

    @patch("performance.command")
    def test_refuse_an_unreviewed_workspace_lock_before_building(self, command):
        head = "a" * 40
        command.side_effect = [head, "", INPUTS["Cargo.toml"], "b" * 40]
        with patch.dict(os.environ, BASELINE_SHA=head, GITHUB_SHA=head, WORKFLOW_SHA=head):
            with self.assertRaisesRegex(SystemExit, "measured input Cargo.lock"):
                main()
        command.assert_called_with("git", "rev-parse", "HEAD:Cargo.lock")

    @patch("performance.command", return_value="a" * 40)
    def test_failed_revision_check_removes_the_checkout(self, command):
        with self.assertRaisesRegex(RuntimeError, "revision"):
            with checkout("synthetic", "b" * 40):
                self.fail("Unexpected checkout accepted")
        command.assert_called_with("git", "worktree", "remove", "--force", "synthetic")

    def test_an_unowned_leftover_fails_the_trial(self):
        with tempfile.TemporaryDirectory() as parent:
            with self.assertRaisesRegex(RuntimeError, "leftover"):
                with fixture_directory(parent) as root:
                    (root / "unexpected").touch()
            self.assertEqual(list(Path(parent).iterdir()), [])

    def test_fixture_failure_cleans_up_and_preserves_the_error(self):
        with tempfile.TemporaryDirectory() as parent:
            with self.assertRaisesRegex(TimeoutError, "deadline"):
                with fixture_directory(parent) as root:
                    (root / "partial").touch()
                    raise TimeoutError("deadline")
            self.assertEqual(list(Path(parent).iterdir()), [])
