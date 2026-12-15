"""Synthetic archives only. Hosted jobs exercise the actual binaries."""
import json
from pathlib import Path
import tempfile
import unittest

import rehearse


class Rehearsal(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.out = self.root / "out"
        self.file = self.root / "binary"
        self.file.write_bytes(b"fixture")
        self.file.chmod(0o644)
        self.sha = "a" * 40

    def package(self, target, sha=None):
        return rehearse.package(self.file, self.out, target, sha or self.sha)

    def test_all_three_archives_round_trip_and_match_the_index(self):
        for target in rehearse.TARGETS:
            archive = self.package(target)
            binary = rehearse.unpack(archive, self.root / target, target)
            self.assertEqual(binary.read_bytes(), b"fixture")
            self.assertEqual(binary.name, "axio.exe" if target.startswith("x86_64-pc") else "axio")
        rehearse.index(self.out, self.sha)
        result = json.loads((self.out / "release.json").read_text())
        self.assertEqual(result["tag"], "v0.1.0-alpha.1")
        self.assertEqual(result["commit"], self.sha)
        self.assertEqual(result["status"], "unsigned-rehearsal")
        self.assertEqual(len(result["assets"]), 3)
        for line in (self.out / "SHA256SUMS").read_text().splitlines():
            digest, name = line.split()
            self.assertEqual(digest, rehearse.digest(self.out / name))

    def test_missing_mixed_or_modified_archives_cannot_be_indexed(self):
        a, b, c = rehearse.TARGETS
        archive = self.package(a)
        self.package(b)
        with self.assertRaises(ValueError):
            rehearse.index(self.out, self.sha)
        self.package(c, "b" * 40)
        with self.assertRaises(ValueError):
            rehearse.index(self.out, self.sha)
        self.package(c)
        archive.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            rehearse.index(self.out, self.sha)
        self.assertFalse((self.out / "release.json").exists())

    def test_unapproved_target_and_revision_are_rejected(self):
        for target, sha in [("unknown", self.sha), (next(iter(rehearse.TARGETS)), "main")]:
            with self.assertRaises(ValueError):
                self.package(target, sha)

    def test_each_workspace_member_has_the_release_version(self):
        manifest = rehearse.tomllib.loads((rehearse.ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        for member in manifest["workspace"]["members"]:
            with self.subTest(member=member):
                source = (rehearse.ROOT / member / "Cargo.toml").read_text(encoding="utf-8")
                self.assertEqual(rehearse.tomllib.loads(source)["package"]["version"], rehearse.VERSION)

    def test_hosted_rehearsal_keeps_executables_on_the_build_host(self):
        workflow = (rehearse.ROOT / ".github/workflows/rehearse.yml").read_text(encoding="utf-8")
        self.assertNotIn("upload-artifact", workflow)
        self.assertNotIn("download-artifact", workflow)
        self.assertNotIn("actions/cache", workflow)
        self.assertIn("scripts/rehearse.py build", workflow)
        for target in rehearse.TARGETS:
            self.assertEqual(workflow.count(f"target: {target}"), 1)

    def test_each_host_rejects_archive_changes_after_packaging(self):
        target = next(iter(rehearse.TARGETS))
        archive = self.package(target)
        archive.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "candidate mismatch"):
            rehearse.verify(self.out, target, self.sha)
