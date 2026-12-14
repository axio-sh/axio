import tempfile
import unittest
from pathlib import Path

from allocations import (
    compare, judge, needs_approval, order, overlay, parse, printed, processes, render,
    repeated, verdict,
)

OUTPUT = """
running 2 tests
allocations core-turn-60 11 1520
allocations core-turn-1000 15 16880
test core_turn ... ok
"""


def counts(allocations, size):
    return dict(allocations=allocations, bytes=size)


def row(base, head):
    return compare({"w": counts(*base)}, {"w": counts(*head)})[0]


class AllocationTests(unittest.TestCase):
    def test_counts_are_read_from_test_output(self):
        self.assertEqual(parse(OUTPUT), {
            "core-turn-60": counts(11, 1520), "core-turn-1000": counts(15, 16880),
        })
        with self.assertRaisesRegex(ValueError, "No allocation counts"):
            parse("test result: ok. 0 passed")
        with self.assertRaisesRegex(ValueError, "`core-turn-60` was reported twice"):
            parse(OUTPUT + "allocations core-turn-60 11 1520\n")

    def test_counts_are_read_after_another_tests_result(self):
        # Concurrent tests' results share stdout and arrive in several writes.
        for output in (
            "test counts_only_the_measuring_thread ... allocations core-turn-60 11 1520\n"
            "ok\nallocations core-turn-1000 15 16880\n",
            "allocations core-turn-60 11 1520\n"
            "test counts_only_the_measuring_thread ... okallocations core-turn-1000 15 16880\n\n",
        ):
            self.assertEqual(parse(output), {
                "core-turn-60": counts(11, 1520), "core-turn-1000": counts(15, 16880),
            })

    def test_runs_must_agree(self):
        first = parse(OUTPUT)
        self.assertEqual(repeated([first, parse(OUTPUT)]), first)
        other = dict(first, **{"core-turn-60": counts(12, 1520)})
        with self.assertRaisesRegex(ValueError, r"for `core-turn-60` \(different values\)\.$"):
            repeated([first, other])
        with self.assertRaisesRegex(
            ValueError, r"for `core-turn-1000` \(missing from process 2\)\.$",
        ):
            repeated([first, {"core-turn-60": counts(11, 1520)}])
        with self.assertRaisesRegex(
            ValueError, r"for `core-turn-60` \(missing from process 1\), "
            r"`core-turn-1000` \(different values\)\.$",
        ):
            repeated([{"core-turn-1000": counts(1, 8)}, first])

    def test_every_process_is_shown_when_they_disagree(self):
        first = parse(OUTPUT)
        other = dict(first, **{"core-turn-60": counts(12, 1544)})
        other["responses-decode-60"] = counts(3, 64)
        text = processes([first, other])
        self.assertIn("| Workload | Disagreement | Process 1 allocations | Process 1 bytes "
                      "| Process 2 allocations | Process 2 bytes |", text)
        self.assertIn("| `core-turn-60` | different values | 11 | 1,520 | 12 | 1,544 |", text)
        self.assertIn("| `core-turn-1000` | - | 15 | 16,880 | 15 | 16,880 |", text)
        self.assertIn(
            "| `responses-decode-60` | missing from process 1 | - | - | 3 | 64 |", text,
        )
        lines = text.splitlines()
        self.assertEqual(len(lines), 5)
        self.assertTrue(lines[2].startswith("| `core-turn-60`"))

    def test_every_allocation_line_is_printed_raw(self):
        text = printed([OUTPUT, "test w ... allocations core-turn-60 11 1520\nok\n"])
        self.assertIn("Process 1: `cargo test` exited with status 0 and printed:", text)
        self.assertIn("    'allocations core-turn-60 11 1520'", text)
        self.assertIn("    'allocations core-turn-1000 15 16880'", text)
        self.assertIn("Process 2: `cargo test` exited with status 0 and printed:", text)
        self.assertIn("    'test w ... allocations core-turn-60 11 1520'", text)
        self.assertNotIn("running 2 tests", text)

    def test_the_base_gets_the_heads_workloads(self):
        with tempfile.TemporaryDirectory() as directory:
            head, base = Path(directory, "head"), Path(directory, "base")
            files = {
                "crates/axio-core/tests/allocations.rs": "head core",
                "crates/axio-core/tests/support/counter.rs": "head counter",
                "crates/axio-new/tests/allocations.rs": "head new",
                "crates/axio-core/tests/cli.rs": "head other",
            }
            for path, text in files.items():
                (head / path).parent.mkdir(parents=True, exist_ok=True)
                (head / path).write_text(text)
            (base / "crates/axio-core/tests").mkdir(parents=True)
            (base / "crates/axio-core/tests/allocations.rs").write_text("base core")
            (base / "crates/axio-core/tests/cli.rs").write_text("base other")
            overlay(head, base)
            self.assertEqual((base / "crates/axio-core/tests/allocations.rs").read_text(),
                             "head core")
            self.assertEqual((base / "crates/axio-core/tests/support/counter.rs").read_text(),
                             "head counter")
            self.assertEqual((base / "crates/axio-new/tests/allocations.rs").read_text(),
                             "head new")
            self.assertEqual((base / "crates/axio-core/tests/cli.rs").read_text(),
                             "base other")

    def test_workloads_sort_by_size(self):
        names = ["core-turn-1000", "responses-decode-60", "core-turn-60"]
        self.assertEqual(sorted(names, key=order),
                         ["core-turn-60", "core-turn-1000", "responses-decode-60"])

    def test_difference_in_count_and_percent(self):
        change = row((100, 4000), (110, 3000))
        self.assertEqual(change["allocations"],
                         dict(base=100, head=110, delta=10, percent=10.0))
        self.assertEqual(change["bytes"]["percent"], -25.0)

    def test_approval_above_5_percent(self):
        self.assertFalse(needs_approval(row((100, 0), (105, 0))["allocations"]))
        self.assertTrue(needs_approval(row((100, 0), (106, 0))["allocations"]))
        self.assertFalse(needs_approval(row((100, 0), (90, 0))["allocations"]))
        self.assertTrue(needs_approval(row((0, 0), (1, 0))["allocations"]))
        self.assertFalse(needs_approval(row((0, 0), (0, 0))["allocations"]))

    def test_any_increase_is_flagged(self):
        failures, notes = verdict([row((100, 1000), (101, 1000))], gated=True, approved=False)
        self.assertEqual(failures, [])
        self.assertEqual(notes, ["`w` rose by +1 allocations (+1.00%)."])
        failures, notes = verdict([row((100, 1000), (100, 1001))], gated=True, approved=False)
        self.assertEqual(notes, ["`w` rose by +1 bytes (+0.10%)."])
        self.assertEqual(verdict([row((100, 1000), (90, 900))], True, False), ([], []))

    def test_a_large_increase_in_either_metric_fails_without_the_label(self):
        for change in (((100, 1000), (106, 1000)), ((100, 1000), (100, 1060))):
            failures, notes = verdict([row(*change)], gated=True, approved=False)
            self.assertEqual(notes, [])
            self.assertEqual(len(failures), 1)
            self.assertIn("allocations-approved", failures[0])

    def test_the_label_approves_but_still_flags(self):
        failures, notes = verdict([row((100, 1000), (200, 2000))], gated=True, approved=True)
        self.assertEqual(failures, [])
        self.assertEqual(notes, [
            "`w` rose by +100 allocations (+100.00%) and +1,000 bytes (+100.00%). "
            "That is more than 5%. Approved by the `allocations-approved` label.",
        ])

    def test_pushes_and_dispatches_report_without_failing(self):
        failures, notes = verdict([row((100, 1000), (200, 1000))], gated=False, approved=False)
        self.assertEqual(failures, [])
        self.assertIn("more than 5%", notes[0])

    def test_new_and_removed_workloads_are_noted_without_failing(self):
        rows = compare({"old": counts(1, 8)}, {"new": counts(5, 80)})
        failures, notes = verdict(rows, gated=True, approved=False)
        self.assertEqual(failures, [])
        self.assertEqual(notes, [
            "`new` is a new workload with no base count.", "`old` is no longer measured.",
        ])

    def test_summary_shows_every_column(self):
        text = render("Linux X64", [row((10, 1000), (11, 900))], [], [], ["Head `abc`."])
        self.assertIn("### Allocation counts · Linux X64", text)
        self.assertIn("* Head `abc`.", text)
        self.assertIn("| `w` | 10 | 11 | +1 (+10.00%) | 1,000 | 900 | -100 (-10.00%) |", text)
        self.assertIn("No workload allocates more than its base.", text)
        text = render("Linux X64", compare({}, {"w": counts(5, 50)}), ["x"], ["y"], [])
        self.assertIn("| `w` | - | 5 | - | - | 50 | - |", text)
        self.assertIn("**Failed:** x", text)
        self.assertIn("**Flagged:** y", text)
        text = render("Linux X64", [row((0, 0), (1, 8))], [], [], [])
        self.assertIn("| `w` | 0 | 1 | +1 (-) | 0 | 8 | +8 (-) |", text)

    def test_saved_counts_are_judged_with_labels_read_only_when_needed(self):
        saved = dict(platform="macOS ARM64", details=[], head_counts={"w": counts(200, 1000)},
                     base_counts={"w": counts(100, 1000)})
        text, failures = judge(saved, gated=True, approved=lambda: False)
        self.assertEqual(len(failures), 1)
        self.assertIn("allocations-approved", failures[0])
        text, failures = judge(saved, gated=True, approved=lambda: True)
        self.assertEqual(failures, [])
        self.assertIn("Approved by the `allocations-approved` label", text)

        def unread():
            raise AssertionError("labels read without need")

        same = dict(saved, head_counts={"w": counts(100, 1000)})
        self.assertEqual(judge(same, gated=True, approved=unread)[1], [])
        self.assertEqual(judge(dict(saved, base_counts=None), True, unread)[1], [])
