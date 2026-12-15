import json
import sys
import tempfile
import unittest
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import patch

import size
from size import (
    build, compare, config_arguments, executables, measure, large_increase,
    needs_reason, profile_settings, render, growth_notes,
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

    def test_flag_above_5_percent(self):
        self.assertFalse(large_increase(row(400_000, 420_000)))
        self.assertTrue(large_increase(row(400_000, 420_001)))
        self.assertFalse(large_increase(row(400_000, 100)))
        self.assertTrue(large_increase(row(0, 1)))

    def test_new_and_removed_executables(self):
        rows = compare({"old": 10}, {"new": 20})
        self.assertEqual([r["name"] for r in rows], ["new", "old"])
        self.assertFalse(large_increase(rows[0]))
        self.assertFalse(large_increase(rows[1]))
        notes = growth_notes(rows)
        self.assertIn("`new` is a new executable", notes[0])
        self.assertIn("`old` is no longer built", notes[1])

    def test_large_growth_is_reported(self):
        notes = growth_notes([row(1_000_000, 1_060_000)])
        self.assertIn("50 KB", notes[0])
        self.assertIn("5%", notes[1])

    def test_summary_shows_every_column(self):
        rows = [row(400_000, 410_000)]
        text = render("Linux X64", rows, [], ["Profile `ship`."])
        self.assertIn("### Size ledger · Linux X64", text)
        self.assertIn("* Profile `ship`.", text)
        self.assertIn("| `axio` | 400,000 | 410,000 | +10,000 | +2.50% |", text)
        self.assertIn("Within the ledger thresholds.", text)
        text = render("Linux X64", compare({}, {"axio": 5}), ["y"], [])
        self.assertIn("| `axio` | - | 5 | - | - |", text)
        self.assertIn("**Flagged:** y", text)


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


class ComparisonBaseTests(unittest.TestCase):
    def test_schedule_includes_all_merges_in_the_day_before_head(self):
        with patch.object(size, "command", side_effect=["200000", "older"]) as git:
            self.assertEqual(size.comparison_base("schedule"), "older")
            git.assert_called_with("git", "rev-list", "--first-parent", "-1",
                                   "--before=@113600", "HEAD")

    def test_manual_run_isolates_the_latest_change(self):
        with patch.object(size, "command", return_value="parent") as git:
            self.assertEqual(size.comparison_base("workflow_dispatch"), "parent")
            self.assertIn("HEAD^1", git.call_args.args)
