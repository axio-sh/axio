import unittest

from size import (
    compare, config_arguments, executables, judge, needs_approval, needs_reason,
    profile_settings, render, verdict,
)

MANIFEST = """
[package]
name = "example"

[profile.ship]
inherits = "release"
opt-level = "z"
lto = "fat"
codegen-units = 1
strip = "symbols"
"""


def row(base, head):
    return compare({"axio": base}, {"axio": head})[0]


class SizeTests(unittest.TestCase):
    def test_profile_is_read_from_the_manifest(self):
        settings = profile_settings(MANIFEST)
        self.assertEqual(settings["opt-level"], "z")
        self.assertEqual(settings["codegen-units"], 1)
        self.assertIsNone(profile_settings('[package]\nname = "example"\n'))
        with self.assertRaisesRegex(ValueError, "profile.ship.package"):
            profile_settings(MANIFEST + '[profile.ship.package.core]\nopt-level = 3\n')

    def test_a_base_without_the_profile_gets_the_same_settings(self):
        arguments = config_arguments(dict(profile_settings(MANIFEST), incremental=False))
        self.assertEqual(arguments[::2], ["--config"] * 6)
        self.assertEqual(arguments[1::2], [
            'profile.ship.inherits="release"', 'profile.ship.opt-level="z"',
            'profile.ship.lto="fat"', "profile.ship.codegen-units=1",
            'profile.ship.strip="symbols"', "profile.ship.incremental=false",
        ])

    def test_executables_come_from_workspace_members_only(self):
        metadata = {
            "workspace_members": ["root", "core"],
            "packages": [
                {"id": "root", "name": "axio", "targets": [
                    {"name": "axio", "kind": ["bin"]}, {"name": "axio", "kind": ["lib"]},
                ]},
                {"id": "core", "name": "axio-core", "targets": [{"name": "core", "kind": ["lib"]}]},
                {"id": "dep", "name": "dep", "targets": [{"name": "tool", "kind": ["bin"]}]},
            ],
        }
        self.assertEqual(executables(metadata), {"axio": "axio"})

    def test_difference_in_bytes_and_percent(self):
        self.assertEqual(row(400_000, 410_000), dict(
            name="axio", base=400_000, head=410_000, delta=10_000, percent=2.5,
        ))
        self.assertEqual(row(400_000, 390_000)["percent"], -2.5)

    def test_reason_above_50_kb(self):
        self.assertFalse(needs_reason(row(2_000_000, 2_050_000)))
        self.assertTrue(needs_reason(row(2_000_000, 2_050_001)))
        self.assertFalse(needs_reason(row(2_050_001, 0)))

    def test_approval_above_5_percent(self):
        self.assertFalse(needs_approval(row(400_000, 420_000)))
        self.assertTrue(needs_approval(row(400_000, 420_001)))
        self.assertFalse(needs_approval(row(400_000, 100)))
        self.assertTrue(needs_approval(row(0, 1)))

    def test_new_and_removed_executables(self):
        rows = compare({"old": 10}, {"new": 20})
        self.assertEqual([r["name"] for r in rows], ["new", "old"])
        self.assertTrue(needs_approval(rows[0]))
        self.assertFalse(needs_approval(rows[1]))
        failures, notes = verdict(rows, gated=True, approved=False)
        self.assertEqual(len(failures), 1)
        self.assertIn("`new` is a new executable", notes[0])
        self.assertIn("`old` is no longer built", notes[1])

    def test_a_large_increase_fails_a_pull_request_without_the_label(self):
        rows = [row(1_000_000, 1_060_000)]
        failures, notes = verdict(rows, gated=True, approved=False)
        self.assertEqual(len(failures), 1)
        self.assertIn("size-approved", failures[0])
        self.assertIn("50 KB", notes[0])

    def test_the_label_approves_but_still_flags(self):
        failures, notes = verdict([row(1_000_000, 1_060_000)], gated=True, approved=True)
        self.assertEqual(failures, [])
        self.assertEqual(len(notes), 2)
        self.assertIn("Approved", notes[1])

    def test_pushes_and_dispatches_report_without_failing(self):
        failures, notes = verdict([row(1_000_000, 1_060_000)], gated=False, approved=False)
        self.assertEqual(failures, [])
        self.assertEqual(len(notes), 2)

    def test_reason_without_approval(self):
        failures, notes = verdict([row(4_000_000, 4_060_000)], gated=True, approved=False)
        self.assertEqual(failures, [])
        self.assertEqual(len(notes), 1)

    def test_summary_shows_every_column(self):
        rows = [row(400_000, 410_000)]
        text = render("Linux X64", rows, [], [], ["Profile `ship`."])
        self.assertIn("### Size ledger · Linux X64", text)
        self.assertIn("* Profile `ship`.", text)
        self.assertIn("| `axio` | 400,000 | 410,000 | +10,000 | +2.50% |", text)
        self.assertIn("Within the ledger thresholds.", text)
        text = render("Linux X64", compare({}, {"axio": 5}), ["x"], ["y"], [])
        self.assertIn("| `axio` | - | 5 | - | - |", text)
        self.assertIn("**Failed:** x", text)
        self.assertIn("**Flagged:** y", text)

    def test_saved_sizes_are_judged_with_labels_read_only_when_needed(self):
        saved = dict(platform="Linux X64", details=["Head `abc`."],
                     head_sizes={"axio": 1_060_000}, base_sizes={"axio": 1_000_000})
        reads = []

        def approved(answer):
            return lambda: reads.append(answer) or answer

        text, failures = judge(saved, gated=True, approved=approved(False))
        self.assertEqual(len(failures), 1)
        self.assertIn("**Failed:**", text)
        text, failures = judge(saved, gated=True, approved=approved(True))
        self.assertEqual(failures, [])
        self.assertIn("Approved by the `size-approved` label", text)
        self.assertEqual(reads, [False, True])

        def unread():
            raise AssertionError("labels read without need")

        small = dict(saved, head_sizes={"axio": 1_001_000})
        self.assertEqual(judge(small, gated=True, approved=unread)[1], [])
        self.assertEqual(judge(saved, gated=False, approved=unread)[1], [])
        text, failures = judge(dict(saved, base_sizes=None), gated=True, approved=unread)
        self.assertEqual(failures, [])
        self.assertIn("| `axio` | - | 1,060,000 | - | - |", text)
