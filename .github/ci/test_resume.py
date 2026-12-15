import contextlib
import io
import json
import os
import posixpath
import re
import subprocess
import tempfile
import tomllib
import unittest
from pathlib import Path

import changes
import resume

ROOT = Path(__file__).resolve().parents[2]
TIMED = "crates/axio-runtime"


def change(path, status="M"):
    old = "000000" if status == "A" else "100644"
    new = "000000" if status == "D" else "100644"
    return changes.Change(status, old, new, path)


class RuleTests(unittest.TestCase):
    def timed(self, path, status="M"):
        reason = resume.reason_to_time([change("LICENSE"), change(path, status)])
        self.assertIsNotNone(reason, path)
        self.assertIn(f"`{path}`", reason)
        return reason

    def test_a_change_off_the_resume_path_skips_the_timing(self):
        self.assertIsNone(resume.reason_to_time([
            change("LICENSE"), change("docs/notes.txt"), change("src/main.rs"),
            change("src/interactive/sessions.rs"), change("tests/cli.rs"),
            change("crates/axio-term/src/lib.rs"), change("scripts/check.sh"),
            change(".github/workflows/ci.yml"), change(".github/ci/size.py"),
            change(".github/ci/test_resume.py"), change("Justfile"),
        ]))

    def test_the_crates_the_timed_test_links_are_on_the_path(self):
        for path in ("crates/axio-runtime/src/session/mod.rs",
                     "crates/axio-runtime/src/session/history.rs",
                     "crates/axio-runtime/src/session/tests.rs",
                     "crates/axio-core/src/context.rs", "crates/axio-openai/src/lib.rs",
                     "crates/axio-anthropic/src/events.rs"):
            with self.subTest(path=path):
                self.assertIn("which the timed test builds", self.timed(path))

    def test_every_added_or_deleted_file_counts(self):
        for status in ("A", "D"):
            with self.subTest(status=status):
                self.timed("crates/axio-core/src/new.rs", status)

    def test_manifests_and_the_lockfile_are_on_the_path(self):
        # A manifest anywhere can change features that Cargo unifies.
        for path in ("Cargo.toml", "Cargo.lock", "crates/axio-term/Cargo.toml",
                     "crates/new/Cargo.toml"):
            with self.subTest(path=path):
                self.assertIn("how the timed test is built", self.timed(path))

    def test_the_toolchain_and_cargo_configuration_are_on_the_path(self):
        for path in ("rust-toolchain.toml", "rust-toolchain", ".cargo/config.toml",
                     "src/.cargo/config"):
            with self.subTest(path=path):
                self.assertIn("how the timed test is built", self.timed(path))

    def test_the_timing_workflow_and_its_scripts_are_on_the_path(self):
        for path in (".github/workflows/resume.yml", ".github/ci/resume.py",
                     ".github/ci/changes.py"):
            with self.subTest(path=path):
                self.assertIn("part of the timing itself", self.timed(path))

    def test_an_empty_change_times_the_resume(self):
        self.assertEqual(resume.reason_to_time([]),
                         "The push changed no files, so nothing rules the timing out.")

    def test_the_crates_cover_everything_the_timed_test_links(self):
        # Following path dependencies from the timed crate must stay within
        # CRATES, so a new dependency cannot leave the timing behind.
        seen, queue = set(), [TIMED]
        while queue:
            folder = queue.pop()
            if folder in seen:
                continue
            seen.add(folder)
            manifest = tomllib.loads((ROOT / folder / "Cargo.toml").read_text())
            tables = [manifest]
            tables += manifest.get("target", {}).values()
            for table in tables:
                for kind in ("dependencies", "dev-dependencies", "build-dependencies"):
                    for spec in table.get(kind, {}).values():
                        if isinstance(spec, dict) and "path" in spec:
                            queue.append(posixpath.normpath(posixpath.join(folder, spec["path"])))
        self.assertIn("crates/axio-core", seen)
        self.assertEqual(seen - {crate.rstrip("/") for crate in resume.CRATES}, set())


class Repository:
    """A throwaway repository on main, with pushes of one or more commits."""

    def __init__(self, test):
        directory = tempfile.TemporaryDirectory()
        test.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.root = self.home / "repo"
        self.root.mkdir()
        self.env = dict(
            os.environ, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
            GIT_AUTHOR_NAME="Example", GIT_AUTHOR_EMAIL="example@example.com",
            GIT_COMMITTER_NAME="Example", GIT_COMMITTER_EMAIL="example@example.com",
        )
        self.git("init", "-q", "-b", "main")
        self.write("LICENSE", "Apache-2.0\n")
        self.write("src/main.rs", "fn main() {}\n")
        self.write("crates/axio-runtime/src/session/mod.rs", "pub fn open() {}\n")
        self.first = self.commit()

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, env=self.env, check=True,
                              capture_output=True, text=True).stdout.strip()

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def event(self, name, before=None, sha=None):
        event = self.home / "event.json"
        event.write_text(json.dumps({} if before is None else dict(before=before)))
        return dict(
            GITHUB_EVENT_NAME=name, GITHUB_EVENT_PATH=str(event),
            GITHUB_SHA=sha or self.git("rev-parse", "HEAD"),
            GITHUB_OUTPUT=str(self.home / "output"),
            GITHUB_STEP_SUMMARY=str(self.home / "summary"),
        )


def read(path):
    return Path(path).read_text() if Path(path).exists() else ""


class DecideTests(unittest.TestCase):
    def setUp(self):
        self.repo = Repository(self)

    def decide(self, env, cwd=None):
        for name in ("GITHUB_OUTPUT", "GITHUB_STEP_SUMMARY"):
            Path(env[name]).unlink(missing_ok=True)
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            resume.decide(env, cwd or self.repo.root)
        return read(env["GITHUB_OUTPUT"]), read(env["GITHUB_STEP_SUMMARY"]), printed.getvalue()

    def push(self, *paths):
        before = self.repo.git("rev-parse", "HEAD")
        for path in paths:
            self.repo.write(path, f"{path} changed\n")
        self.repo.commit()
        return self.repo.event("push", before)

    def test_a_nightly_run_times_the_resume(self):
        output, summary, _ = self.decide(self.repo.event("schedule"))
        self.assertEqual(output, "time=true\n")
        self.assertIn("### Resume timing", summary)
        self.assertIn("nightly", summary)

    def test_a_manual_run_times_the_resume(self):
        output, summary, _ = self.decide(self.repo.event("workflow_dispatch"))
        self.assertEqual(output, "time=true\n")
        self.assertIn("by hand", summary)

    def test_a_push_on_the_resume_path_times_it(self):
        output, summary, _ = self.decide(self.push("crates/axio-runtime/src/session/mod.rs"))
        self.assertEqual(output, "time=true\n")
        self.assertIn("`crates/axio-runtime/src/session/mod.rs`", summary)

    def test_a_push_elsewhere_skips_the_timing_and_says_why(self):
        output, summary, printed = self.decide(self.push("src/main.rs", "docs/notes.txt"))
        self.assertEqual(output, "time=false\n")
        self.assertIn("### Resume timing skipped", summary)
        self.assertIn("none can change resume time", summary)
        self.assertIn("`docs/notes.txt`", summary)
        self.assertIn("`src/main.rs`", summary)
        self.assertIn("The nightly run times `main` again.", summary)
        self.assertIn("::notice title=Resume timing skipped::", printed)

    def test_every_commit_of_a_push_counts(self):
        before = self.repo.git("rev-parse", "HEAD")
        self.repo.write("crates/axio-core/src/context.rs", "pub fn f() {}\n")
        self.repo.commit()
        self.repo.write("LICENSE", "Changed\n")
        self.repo.commit()
        output, summary, _ = self.decide(self.repo.event("push", before))
        self.assertEqual(output, "time=true\n")
        self.assertIn("`crates/axio-core/src/context.rs`", summary)

    def test_any_doubt_about_a_push_times_the_resume(self):
        self.assertEqual(self.decide(self.push("src/main.rs"))[0], "time=false\n")
        before = self.repo.first
        for name, event, reason in (
            ("a new branch", lambda: self.repo.event("push", "0" * 40), "no earlier commit"),
            ("an unknown commit", lambda: self.repo.event("push", "c" * 40), "Could not tell"),
            ("no event", lambda: dict(self.repo.event("push", before),
                                      GITHUB_EVENT_PATH=str(self.repo.home / "none.json")),
             "Could not tell"),
            ("an unknown head", lambda: dict(self.repo.event("push", before),
                                             GITHUB_SHA="d" * 40), "Could not tell"),
        ):
            with self.subTest(name):
                output, summary, _ = self.decide(event())
                self.assertEqual(output, "time=true\n")
                self.assertIn(reason, summary)
        with self.subTest("git failing outside a repository"):
            with tempfile.TemporaryDirectory() as elsewhere:
                output, summary, _ = self.decide(self.repo.event("push", before), Path(elsewhere))
            self.assertEqual(output, "time=true\n")
            self.assertIn("Could not tell", summary)
        with self.subTest("a push that changed nothing"):
            before = self.repo.git("rev-parse", "HEAD")
            self.repo.commit()
            output, summary, _ = self.decide(self.repo.event("push", before))
            self.assertEqual(output, "time=true\n")
            self.assertIn("changed no files", summary)

    def test_a_pull_request_never_times_a_resume(self):
        output, summary, _ = self.decide(self.repo.event("pull_request"))
        self.assertEqual(output, "time=false\n")
        self.assertIn("Pull requests never time a resume", summary)


def workflow(name):
    return (ROOT / ".github/workflows" / name).read_text(encoding="utf-8")


def block(text, key, indent):
    """The lines under `key:` at `indent` spaces, up to the next key at that indent."""
    match = re.search(rf"^{' ' * indent}{re.escape(key)}:.*\n((?:(?:{' ' * indent} .*)?\n)*)",
                      text, re.M)
    return match.group(1) if match else None


class WorkflowTests(unittest.TestCase):
    COMMAND = ("cargo test --release --locked -p axio-runtime --lib "
               "session::tests::resuming_a_thousand_turns -- --ignored --exact --nocapture")

    def test_pull_requests_never_time_a_resume(self):
        self.assertNotIn("resuming_a_thousand_turns", workflow("ci.yml"))
        triggers = block(workflow("resume.yml"), "on", 0)
        self.assertIsNotNone(triggers)
        self.assertNotIn("pull_request", triggers)

    def test_the_timing_runs_nightly_after_relevant_merges_and_by_hand(self):
        text = workflow("resume.yml")
        triggers = block(text, "on", 0)
        self.assertRegex(block(triggers, "push", 2), r"branches: \[main\]")
        self.assertNotIn("paths", triggers)
        self.assertRegex(block(triggers, "schedule", 2), r"- cron: '[\d *]+'")
        self.assertIn("  workflow_dispatch:", triggers)
        decide = block(block(text, "jobs", 0), "decide", 2)
        self.assertIn("run: python3 -B .github/ci/resume.py", decide)
        timing = block(block(text, "jobs", 0), "resume", 2)
        self.assertIn("needs: decide", timing)
        self.assertIn("if: needs.decide.outputs.time == 'true'", timing)
        self.assertIn("os: [ubuntu-latest, macos-latest, windows-latest]", timing)
        self.assertIn(self.COMMAND, timing)
        self.assertIn("grep '^Resumed'", timing)

    def test_no_timing_job_can_stand_in_for_a_required_check(self):
        text = workflow("resume.yml")
        self.assertNotRegex(text, r"(?m)^name: CI$")
        jobs = re.findall(r"^  ([\w-]+):$", block(text, "jobs", 0), re.M)
        self.assertEqual(jobs, ["decide", "resume"])
        self.assertNotRegex(block(text, "jobs", 0), r"(?m)^    name: ")

    def test_workflows_stay_read_only_pinned_and_uncached(self):
        for name in ("ci.yml", "resume.yml", "rehearse.yml"):
            with self.subTest(workflow=name):
                text = workflow(name)
                self.assertRegex(text, r"(?m)^permissions:\n  contents: read\n")
                self.assertNotRegex(text, r":\s*write\b")
                for action in re.findall(r"uses: (\S+)", text):
                    self.assertRegex(action, r"@[0-9a-f]{40}$")
                self.assertNotIn("actions/cache", text)
                self.assertNotRegex(text, r"(?m)^\s+cache:")
