import json
import sys
import tempfile
import unittest
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import patch

import size
from size import (
    build, compare, config_arguments, executables, judge, measure, needs_approval,
    needs_reason, profile_settings, render, verdict,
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


APP = "path+file:///synthetic/base#axio@0.0.1"
CORE = "path+file:///synthetic/base/crates/axio-core#0.0.1"
DEPENDENCY = "registry+https://github.com/rust-lang/crates.io-index#serde_json@1.0.0"
METADATA = {
    "workspace_members": [APP, CORE],
    "packages": [
        {"id": APP, "name": "axio", "targets": [{"name": "axio", "kind": ["bin"]}]},
        {"id": CORE, "name": "axio-core", "targets": [{"name": "axio_core", "kind": ["lib"]}]},
    ],
}


def artifact(package, name, fresh, executable=None):
    kind = "bin" if executable else "lib"
    return json.dumps(dict(
        reason="compiler-artifact", package_id=package, target=dict(name=name, kind=[kind]),
        fresh=fresh, filenames=[f"/synthetic/target/ship/deps/{name}"], executable=executable,
    ))


class BuildTests(unittest.TestCase):
    """Each size must come from a build of the revision in this run."""

    def build(self, *messages):
        """Build with Cargo replaced by one that reports these artifacts."""
        calls = []

        def cargo(*args, cwd=None, **env):
            calls.append(args)
            if args[1] == "metadata":
                return json.dumps(METADATA)
            # Without a JSON message format Cargo prints nothing on stdout.
            if "--message-format=json-render-diagnostics" not in args:
                return ""
            return "\n".join(messages)

        with tempfile.TemporaryDirectory() as target:
            suffix = ".exe" if sys.platform == "win32" else ""
            (Path(target) / "ship").mkdir()
            (Path(target) / "ship" / f"axio{suffix}").write_bytes(b"\0" * 4096)
            with patch("size.command", side_effect=cargo):
                sizes = build(Path("base"), target, {}, False, "1.0.0")
        return sizes, calls

    def test_members_built_in_this_run_are_measured(self):
        sizes, calls = self.build(
            artifact(DEPENDENCY, "serde_json", True),
            artifact(CORE, "axio_core", False),
            artifact(APP, "axio", False, "/synthetic/target/ship/axio"),
        )
        self.assertEqual(sizes, {"axio": 4096})
        self.assertEqual([call[1] for call in calls], ["metadata", "build"])

    def test_a_member_cargo_reused_from_another_build_is_not_measured(self):
        # Two checkouts that share a target directory: Cargo judges the
        # older checkout's library fresh and links the other checkout's build.
        with self.assertRaisesRegex(Exception, "Cargo reused `axio_core`") as raised:
            self.build(
                artifact(CORE, "axio_core", True),
                artifact(APP, "axio", False, "/synthetic/target/ship/axio"),
            )
        # The base's build errors only skip the comparison. This must fail.
        self.assertNotIsInstance(raised.exception, (RuntimeError, ValueError))

    def test_an_executable_cargo_did_not_report_building_is_not_measured(self):
        with self.assertRaisesRegex(Exception, "did not report building `axio`") as raised:
            self.build(artifact(CORE, "axio_core", False))
        self.assertNotIsInstance(raised.exception, (RuntimeError, ValueError))

    def test_a_reused_base_fails_the_ledger_instead_of_skipping_the_comparison(self):
        @contextmanager
        def checkout(path, sha):
            path.mkdir()
            (path / "Cargo.toml").write_text(MANIFEST, encoding="utf-8")
            yield

        reused = size.Unverified("Cargo reused `axio_core`.")
        with tempfile.TemporaryDirectory() as root, \
                patch("size.checkout", checkout), \
                patch("size.build", side_effect=[{"axio": 1}, reused]):
            with self.assertRaises(size.Unverified):
                measure(Path(root), {}, "1.0.0", "a" * 40, [])
