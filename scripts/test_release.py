"""Synthetic changelogs and a fake gh. Nothing here reaches GitHub."""
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import release

VERSION = release.VERSION
TAG = f"v{VERSION}"
SHA = "c" * 40
BASE = f"https://github.com/example/axio/blob/{SHA}"
CHANGELOG = f"""# Changelog

## Unreleased

### Added

- Not in this release.

## {VERSION} (16 December 2026)

The first alpha. See [decision 8](docs/decisions.md#8--data-location-and-earlier-data).

### Breaking

- A breaking change ([#1](https://github.com/example/axio/pull/1)).

### Added

- Read [the guide](docs/guides/first-task.md) and [below](#added).

## {VERSION}0 (later)

- A later version whose number starts the same way.
"""


class Notes(unittest.TestCase):
    def test_notes_are_the_version_section_with_links_pinned_to_the_commit(self):
        text = release.notes(CHANGELOG, VERSION, BASE)
        self.assertTrue(text.startswith("The first alpha."))
        self.assertIn(f"[decision 8]({BASE}/docs/decisions.md#8--data-location-and-earlier-data)", text)
        self.assertIn(f"[the guide]({BASE}/docs/guides/first-task.md)", text)
        self.assertIn("[below](#added)", text)
        self.assertIn("[#1](https://github.com/example/axio/pull/1)", text)
        self.assertNotIn("Not in this release", text)
        self.assertNotIn("A later version", text)
        self.assertNotIn(f"## {VERSION}", text)
        self.assertTrue(text.endswith("\n"))

    def test_notes_say_the_archives_are_unsigned_and_what_checksums_show(self):
        text = release.notes(CHANGELOG, VERSION, BASE)
        notice = text.split("### Verify downloads\n", 1)[1]
        self.assertIn("unsigned", notice)
        self.assertIn("`SHA256SUMS` shows that a download matches what this release published, "
                      "not who built it", " ".join(notice.split()))
        self.assertIn(f"({BASE}/docs/alpha.md#verify-a-download)", notice)

    def test_a_missing_unreleased_repeated_or_empty_section_is_refused(self):
        cases = {
            "no section for": CHANGELOG.replace(f"## {VERSION} (16", "## 0.0.9 (16"),
            "still marks": CHANGELOG.replace("(16 December 2026)", "(unreleased candidate)"),
            "more than one section": CHANGELOG + f"\n## {VERSION}\n\n- Again.\n",
            "is empty": f"## {VERSION}\n\n\n## 0.0.1\n\n- Old.\n",
            "Breaking changes first": f"## {VERSION}\n\n### Added\n\n- New.\n\n### Breaking\n\n- Old.\n",
        }
        for reason, changelog in cases.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                release.notes(changelog, VERSION, BASE)


class Tag(unittest.TestCase):
    def test_the_tag_is_v_and_the_cargo_version(self):
        release.check_tag(TAG)
        for tag in (VERSION, f"V{VERSION}", f"v{VERSION}.1", f"{TAG} ", f"{TAG}\n",
                    f"refs/tags/{TAG}", "v0.0.1", ""):
            with self.subTest(tag=tag), self.assertRaisesRegex(ValueError, "must be"):
                release.check_tag(tag)


def fake(head=SHA, refs=(), releases=()):
    """Answer git and gh as GitHub would, recording each call."""
    calls = []

    def run(argv, **kwargs):
        calls.append(argv)
        assert kwargs.get("check"), "every call must check its exit status"
        if argv[:2] == ["git", "rev-parse"]:
            out = head + "\n"
        elif argv[:2] == ["gh", "api"] and "matching-refs" in " ".join(argv):
            out = "".join(f"{ref}\n" for ref in refs)
        elif argv[:2] == ["gh", "api"] and any(a.endswith("/releases") for a in argv):
            out = "".join(f"{tag}\n" for tag in releases)
        else:
            raise AssertionError(f"unexpected command {argv}")
        return subprocess.CompletedProcess(argv, 0, stdout=out)

    return calls, run


class Unused(unittest.TestCase):
    def test_an_unused_tag_passes_even_beside_longer_tags(self):
        calls, run = fake(refs=[f"refs/tags/{TAG}0"], releases=[f"{TAG}0", "v0.0.1"])
        with patch.object(release.subprocess, "run", side_effect=run):
            release.check_unused(TAG, "example/axio")
        self.assertIn(["gh", "api", f"repos/example/axio/git/matching-refs/tags/{TAG}",
                       "--jq", ".[].ref"], calls)
        self.assertIn(["gh", "api", "--paginate", "repos/example/axio/releases",
                       "--jq", ".[].tag_name"], calls)

    def test_an_existing_tag_or_release_is_refused(self):
        for refs, releases, reason in [
            ([f"refs/tags/{TAG}"], [], "tag .* already exists"),
            ([], [TAG], "release for .* already exists"),
        ]:
            _, run = fake(refs=refs, releases=releases)
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason), \
                    patch.object(release.subprocess, "run", side_effect=run):
                release.check_unused(TAG, "example/axio")


class Check(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.changelog = self.root / "CHANGELOG.md"
        self.changelog.write_text(CHANGELOG, encoding="utf-8")
        self.out = self.root / "notes.md"
        self.env = dict(GITHUB_REF="refs/heads/main", GITHUB_SHA=SHA, TAG=TAG,
                        GITHUB_REPOSITORY="example/axio",
                        GITHUB_SERVER_URL="https://github.com")

    def check(self, run, **env):
        with patch.object(release.subprocess, "run", side_effect=run):
            release.check(dict(self.env, **env), self.changelog, self.out)

    def test_a_dispatch_from_main_writes_the_notes(self):
        calls, run = fake()
        self.check(run)
        self.assertEqual(self.out.read_text(encoding="utf-8"),
                         release.notes(CHANGELOG, VERSION, BASE))
        self.assertEqual(calls[0], ["git", "rev-parse", "HEAD"])

    def test_another_ref_commit_or_tag_is_refused_before_any_notes(self):
        for env, reason in [
            (dict(GITHUB_REF="refs/heads/feature"), "from main"),
            (dict(GITHUB_REF=f"refs/tags/{TAG}"), "from main"),
            (dict(GITHUB_SHA="d" * 40), "dispatched commit"),
            (dict(GITHUB_SHA="main"), "full commit"),
            (dict(TAG="v0.0.1"), "must be"),
        ]:
            _, run = fake()
            with self.subTest(env=env), self.assertRaisesRegex(ValueError, reason):
                self.check(run, **env)
            self.assertFalse(self.out.exists())

    def test_an_existing_release_is_refused_before_any_notes(self):
        _, run = fake(releases=[TAG])
        with self.assertRaisesRegex(ValueError, "already exists"):
            self.check(run)
        self.assertFalse(self.out.exists())
