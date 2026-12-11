"""Unit tests for the GUI speed kit's reading of a run (bench/gui.py)."""
import unittest

import gui


class ReadRun(unittest.TestCase):
    def test_frame_lines_in_every_unit(self):
        self.assertEqual(gui.frame_ms("frame duration: 1.5ms"), 1.5)
        self.assertAlmostEqual(gui.frame_ms("frame duration: 850µs"), 0.85)
        self.assertEqual(gui.frame_ms("frame duration: 2s"), 2000.0)
        self.assertIsNone(gui.frame_ms("axio-gui-bench: idle"))

    def test_frames_fall_in_the_phase_marked_before_them(self):
        lines = [
            (0.10, "frame duration: 9ms"),
            (0.12, "axio-gui-bench: window"),
            (0.30, "axio-gui-bench: shown 12"),
            (0.30, "axio-gui-bench: scroll"),
            (0.31, "frame duration: 2ms"),
            (0.32, "frame duration: 4ms"),
            (0.40, "axio-gui-bench: stream"),
            (0.41, "frame duration: 3ms"),
            (0.50, "axio-gui-bench: idle"),
        ]
        r = gui.read_run(lines)
        self.assertEqual(r["marks"]["window"], 0.12)
        self.assertEqual(r["marks"]["shown"], 0.30)
        self.assertEqual(r["items"], 12)
        self.assertEqual(r["frames"]["scroll"], [2.0, 4.0])
        self.assertEqual(r["frames"]["stream"], [3.0])
        self.assertEqual(r["frames"]["start"], [9.0])

    def test_absolute_rules_judge_the_worst_run(self):
        rules = {"*.idle_frames": {"unit": "frames", "max": 0}}
        rows = gui.absolute(rules, {"small.idle_frames": [0, 1, 0], "small.rss_mib": [50]})
        self.assertEqual([(r["key"], r["status"]) for r in rows], [("small.idle_frames", "fail")])


if __name__ == "__main__":
    unittest.main()
