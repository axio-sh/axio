"""Validate the reviewed public surface without fetching or running examples."""
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = {
    "overview": "README.md",
    "changes": "CHANGELOG.md",
    "commands": "docs/commands.txt",
    "first-task": "docs/guides/first-task.md",
    "troubleshooting": "docs/guides/troubleshooting.md",
    "settings-examples": "docs/guides/settings-examples.json",
}


class PublicDocs(unittest.TestCase):
    def test_reviewed_sources(self):
        manifest = json.loads((ROOT / "docs/public.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest, {"format": 1, "sources": PUBLIC})
        for name in PUBLIC.values():
            path = ROOT / name
            self.assertEqual(path.resolve(), path)
            self.assertTrue(path.is_file())
            if name.startswith("docs/guides/") and path.suffix == ".md":
                for link in re.findall(r"\]\(([^)]+)\)", path.read_text(encoding="utf-8")):
                    target = (path.parent / link).resolve().relative_to(ROOT).as_posix()
                    self.assertIn(target, PUBLIC.values())

    def test_candidate_version(self):
        cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        version = re.search(r'^version = "([^"]+)"', cargo, re.M)[1]
        notes = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        self.assertRegex(notes, rf"(?m)^## {re.escape(version)}(?: |$)")
