import tempfile
import unittest
from pathlib import Path

from performance import cpu_percent, distribution, fixture_directory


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
