import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "harnesses"))

from replay import chunks
from report import PI_FIRST_RUN_ACTION, ROWS, table


class ReplayTests(unittest.TestCase):
    def test_newline_rich_fixture_changes_only_break_frequency(self):
        paragraph = list(chunks(15, 24))
        newline = list(chunks(15, 24, newline_rich=True))

        self.assertEqual([word for word, _ in paragraph], [word for word, _ in newline])
        self.assertEqual([text for _, text in newline], [word + "\n\n" for word, _ in paragraph])
        self.assertEqual([i for i, (_, text) in enumerate(paragraph) if "\n" in text], [11, 23])


class ReportTests(unittest.TestCase):
    def test_follow_up_substitutes_warm_start_and_prints_both_latencies(self):
        session = {
            "session_chunks_per_turn": [1200] + [120] * 9,
            "pi_startup_action": PI_FIRST_RUN_ACTION,
            "tools": {"pi": {"install": {"allocated_bytes": 2**20}, "summary": {
                field: {"n": 0} for _, field in ROWS
            }}},
        }
        session["tools"]["pi"]["summary"]["prompt_ready_ms"] = {
            "n": 5, "median": 5887, "min": 5800, "max": 5900,
        }
        startup = {"n": 5, "median": 180, "min": 160, "max": 200}

        def stream(median, p95):
            return {"prompt_ready_ms": startup, "token_to_pty_ms": {
                "n": 6000, "runs": 5, "median": median, "p95": p95,
                "run_medians": {"min": median, "max": median},
            }}

        pair = {"tools": {"pi": {"summaries": {
            "paragraph": stream(8, 17), "newline": stream(10, 20),
        }}}}
        rows = list(table(session, pair))
        self.assertIn("| TUI ready (ms) | 180.00 [160.00–200.00] (5) |", rows)
        self.assertIn("| Pi first-run TUI ready (ms) | 5887.00 [5800.00–5900.00] (5) |", rows)
        self.assertIn("| Chunk to PTY, paragraph (ms) | 8.00 / 17.00 [8.00–8.00] (5) |", rows)
        self.assertIn("| Chunk to PTY, newline-rich (ms) | 10.00 / 20.00 [10.00–10.00] (5) |", rows)
        del session["pi_startup_action"]
        self.assertFalse(any("Pi first-run" in row for row in table(session, pair)))
