import contextlib
import io
import json
import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path

import changes

ROOT = Path(__file__).resolve().parents[2]


def change(path, status="M"):
    old = "000000" if status == "A" else "100644"
    new = "000000" if status == "D" else "100644"
    return changes.Change(status, old, new, path)


class RuleTests(unittest.TestCase):
    def full(self, *paths):
        """The reason a documentation change plus these paths needs full CI."""
        reason = changes.needs_full_ci([change("README.md"), *map(change, paths)])
        self.assertIsNotNone(reason, paths)
        return reason

    def test_markdown_outside_code_is_documentation(self):
        self.assertIsNone(changes.needs_full_ci([
            change("README.md"), change("CHANGELOG.md"), change("CLAUDE.md"),
            change("docs/capabilities/operations.md", "A"), change("docs/old.md", "D"),
        ]))

    def test_no_change_runs_full_ci(self):
        self.assertEqual(changes.needs_full_ci([]), "No files changed.")

    def test_a_file_that_is_not_markdown_runs_full_ci(self):
        for path in ("src/main.rs", "Cargo.lock", "LICENSE", "docs/diagram.svg", "README.MD",
                     "docs/guide.markdown", "docs/md", ".md.rs"):
            with self.subTest(path=path):
                self.assertEqual(self.full(path), f"`{path}` is not a Markdown file.")

    def test_markdown_under_github_runs_full_ci(self):
        for path in (".github/pull_request_template.md", ".github/ISSUE_TEMPLATE/bug.md",
                     ".GitHub/notes.md", "docs/.github/notes.md"):
            with self.subTest(path=path):
                self.assertIn(f"`{path}` is under `", self.full(path))

    def test_markdown_in_a_test_directory_runs_full_ci(self):
        for path in ("tests/notes.md", "crates/axio-term/tests/notes.md", "docs/tests/notes.md",
                     "docs/Test/notes.md"):
            with self.subTest(path=path):
                self.assertIn(f"`{path}` is under `", self.full(path))

    def test_markdown_in_a_fixtures_directory_runs_full_ci(self):
        for path in ("docs/fixtures/README.md", "docs/Fixture/a.md", "docs/test-fixtures/a.md",
                     "crates/axio-openai/tests/fixtures/README.md"):
            with self.subTest(path=path):
                self.assertIn(f"`{path}` is under `", self.full(path))

    def test_markdown_where_code_or_builds_read_runs_full_ci(self):
        for path in ("src/notes.md", "crates/axio-core/README.md", "docs/src/a.md",
                     "scripts/README.md", "benches/README.md", "examples/README.md"):
            with self.subTest(path=path):
                self.assertIn(f"`{path}` is under `", self.full(path))

    def test_an_instruction_file_that_axio_reads_runs_full_ci(self):
        for path in ("AGENTS.md", "docs/AGENTS.md", "docs/agents.md"):
            with self.subTest(path=path):
                self.assertEqual(self.full(path),
                                 f"`{path}` is an instruction file that Axio reads.")

    def test_a_link_or_submodule_runs_full_ci(self):
        for old, new in (("000000", "120000"), ("120000", "100644"), ("100644", "160000"),
                         ("000000", "160000")):
            with self.subTest(modes=(old, new)):
                status = "A" if old == "000000" else "M"
                reason = changes.needs_full_ci([changes.Change(status, old, new, "docs/a.md")])
                self.assertEqual(reason, "`docs/a.md` is not a regular file.")

    def test_a_change_of_type_or_an_unknown_status_runs_full_ci(self):
        for status in ("T", "U", "X", "R100", "C75"):
            with self.subTest(status=status):
                reason = changes.needs_full_ci([changes.Change(status, "100644", "100644",
                                                               "docs/a.md")])
                self.assertEqual(reason, f"`docs/a.md` has the change type `{status}`.")

    def test_every_added_modified_or_deleted_file_counts(self):
        for status in ("A", "M", "D"):
            with self.subTest(status=status):
                reason = changes.needs_full_ci([change("docs/a.md"), change("src/lib.rs", status)])
                self.assertEqual(reason, "`src/lib.rs` is not a Markdown file.")

    def test_raw_output_is_parsed_with_both_paths_of_a_rename(self):
        raw = (
            b":100644 100644 aaaa bbbb M\0docs/a b.md\0"
            b":000000 100644 0000 cccc A\0docs/new\nline.md\0"
            b":100644 000000 dddd 0000 D\0src/old.rs\0"
            b":100644 100644 eeee ffff R100\0src/x.rs\0docs/x.md\0"
            b":100644 100644 eeee ffff M\0docs/\xff.md\0"
        )
        self.assertEqual(changes.parse(raw), [
            changes.Change("M", "100644", "100644", "docs/a b.md"),
            changes.Change("A", "000000", "100644", "docs/new\nline.md"),
            changes.Change("D", "100644", "000000", "src/old.rs"),
            changes.Change("R100", "100644", "100644", "src/x.rs"),
            changes.Change("R100", "100644", "100644", "docs/x.md"),
            changes.Change("M", "100644", "100644", "docs/\udcff.md"),
        ])
        for raw in (b":100644 100644 aaaa M\0docs/a.md\0", b"docs/a.md\0",
                    b":100644 100644 aaaa bbbb M\0"):
            with self.subTest(raw=raw), self.assertRaises(ValueError):
                changes.parse(raw)


class Repository:
    """A throwaway repository with a pull request's merge commit at HEAD."""

    def __init__(self, test):
        directory = tempfile.TemporaryDirectory()
        test.addCleanup(directory.cleanup)
        # The runner's files sit beside the repository, not in it.
        self.home = Path(directory.name)
        self.root = self.home / "repo"
        self.root.mkdir()
        self.env = dict(
            os.environ, GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
            GIT_AUTHOR_NAME="Example", GIT_AUTHOR_EMAIL="example@example.com",
            GIT_COMMITTER_NAME="Example", GIT_COMMITTER_EMAIL="example@example.com",
        )
        self.git("init", "-q", "-b", "main")
        self.write("README.md", "Axio\n")
        self.write("docs/guide.md", "Guide\n")
        self.write("src/lib.rs", "pub fn f() {}\n")
        self.base = self.commit()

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

    def pull_request(self, edit, action="synchronize", label=None):
        """Merge a topic branch made by `edit` into a moved main, as GitHub does."""
        self.git("checkout", "-q", "-b", "topic", self.base)
        edit(self)
        head = self.commit()
        self.git("checkout", "-q", "main")
        self.write("other.txt", "Moved on.\n")
        self.base = self.commit()
        self.git("merge", "-q", "--no-ff", "-m", "merge", "topic")
        return self.event(head, action, label)

    def event(self, head, action="synchronize", label=None):
        event = self.home / "event.json"
        payload = dict(action=action, pull_request=dict(number=7, head=dict(sha=head)))
        if label:
            payload["label"] = dict(name=label)
        event.write_text(json.dumps(payload))
        return dict(
            GITHUB_EVENT_NAME="pull_request", GITHUB_EVENT_PATH=str(event),
            GITHUB_SHA=self.git("rev-parse", "HEAD"),
            GITHUB_OUTPUT=str(self.home / "output"),
            GITHUB_STEP_SUMMARY=str(self.home / "summary"),
            MATRIX_OS="macos-latest", PRIVACY="success",
        )


def read(path):
    return Path(path).read_text() if Path(path).exists() else ""


class GitTests(unittest.TestCase):
    def setUp(self):
        self.repo = Repository(self)

    def run_command(self, command, env, cwd=None):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            command(env, cwd or self.repo.root)
        return output.getvalue()

    def test_the_base_is_the_first_parent_of_the_merge_commit(self):
        env = self.repo.pull_request(lambda r: r.write("docs/guide.md", "Better guide\n"))
        self.assertEqual(changes.merge_base(env, self.repo.root), self.repo.base)
        self.assertEqual(changes.changed(self.repo.base, self.repo.root), [
            changes.Change("M", "100644", "100644", "docs/guide.md"),
        ])

    def test_both_sides_of_a_rename_count(self):
        def rename(source, target):
            def edit(repo):
                repo.git("mv", source, target)
            return edit

        env = self.repo.pull_request(rename("docs/guide.md", "docs/manual.md"))
        found = changes.changed(changes.merge_base(env, self.repo.root), self.repo.root)
        self.assertEqual({(c.status, c.path) for c in found},
                         {("D", "docs/guide.md"), ("A", "docs/manual.md")})
        self.assertIsNone(changes.needs_full_ci(found))
        for source, target, reason in (
            ("docs/guide.md", "src/guide.md", "`src/guide.md` is under `src/`"),
            ("src/lib.rs", "docs/lib.md", "`src/lib.rs` is not a Markdown file."),
        ):
            with self.subTest(source=source):
                repo = self.repo = Repository(self)
                env = repo.pull_request(rename(source, target))
                found = changes.changed(changes.merge_base(env, repo.root), repo.root)
                self.assertIn(reason, changes.needs_full_ci(found))

    def test_a_link_is_seen_as_a_link(self):
        def link(repo):
            os.symlink("../src/lib.rs", repo.root / "docs/lib.md")

        env = self.repo.pull_request(link)
        found = changes.changed(changes.merge_base(env, self.repo.root), self.repo.root)
        self.assertEqual(changes.needs_full_ci(found), "`docs/lib.md` is not a regular file.")

    def test_classify_writes_its_answer_for_the_check_jobs(self):
        env = self.repo.pull_request(lambda r: r.write("docs/guide.md", "Better guide\n"))
        self.run_command(changes.classify, env)
        self.assertEqual(read(env["GITHUB_OUTPUT"]), "docs=true\n")
        self.assertIn("### Documentation-only change", read(env["GITHUB_STEP_SUMMARY"]))

        repo = self.repo = Repository(self)
        env = repo.pull_request(lambda r: r.write("src/lib.rs", "pub fn g() {}\n"))
        self.run_command(changes.classify, env)
        self.assertEqual(read(env["GITHUB_OUTPUT"]), "docs=false\n")
        summary = read(env["GITHUB_STEP_SUMMARY"])
        self.assertIn("### Full CI", summary)
        self.assertIn("`src/lib.rs` is not a Markdown file.", summary)

    def test_an_empty_change_runs_full_ci(self):
        env = self.repo.pull_request(lambda r: None)
        self.run_command(changes.classify, env)
        self.assertEqual(read(env["GITHUB_OUTPUT"]), "docs=false\n")
        self.assertIn("No files changed.", read(env["GITHUB_STEP_SUMMARY"]))

    def classified(self, env, cwd=None):
        for name in ("GITHUB_OUTPUT", "GITHUB_STEP_SUMMARY"):
            Path(env[name]).unlink(missing_ok=True)
        self.run_command(changes.classify, env, cwd)
        return read(env["GITHUB_OUTPUT"]), read(env["GITHUB_STEP_SUMMARY"])

    def test_any_doubt_about_the_commit_runs_full_ci(self):
        env = self.repo.pull_request(lambda r: r.write("docs/guide.md", "Better guide\n"))
        head = self.repo.git("rev-parse", "HEAD^2")
        self.assertEqual(self.classified(env)[0], "docs=true\n")
        for changes_to_env, reason in (
            (dict(GITHUB_EVENT_NAME="push"), "Only a pull request"),
            (dict(GITHUB_SHA="b" * 40), "merge commit"),
            (dict(GITHUB_EVENT_PATH=str(self.repo.home / "missing.json")), "Could not classify"),
        ):
            with self.subTest(changes=changes_to_env):
                output, summary = self.classified(dict(env, **changes_to_env))
                self.assertEqual(output, "docs=false\n")
                self.assertIn(reason, summary)
        with self.subTest("a merge of some other head"):
            output, summary = self.classified(self.repo.event("c" * 40))
            self.assertEqual(output, "docs=false\n")
            self.assertIn("merge commit", summary)
        self.repo.event(head)
        with self.subTest("git failing outside a repository"):
            with tempfile.TemporaryDirectory() as elsewhere:
                output, summary = self.classified(env, Path(elsewhere))
            self.assertEqual(output, "docs=false\n")
            self.assertIn("Could not classify", summary)
        with self.subTest("a commit that is not a merge, as a shallow checkout shows"):
            self.repo.git("checkout", "-q", "--detach", self.repo.base)
            output, summary = self.classified(dict(env, GITHUB_SHA=self.repo.base))
            self.assertEqual(output, "docs=false\n")
            self.assertIn("merge commit", summary)

    def test_the_report_lists_the_files_and_every_skipped_step(self):
        def edit(repo):
            repo.write("docs/guide.md", "Better guide\n")
            repo.write("docs/new | page.md", "New\n")
            repo.git("rm", "-q", "README.md")

        env = self.repo.pull_request(edit)
        printed = self.run_command(changes.report, env)
        summary = read(env["GITHUB_STEP_SUMMARY"])
        self.assertIn("### Documentation-only change · check (macos-latest)", summary)
        self.assertIn("ran on Linux", summary)
        self.assertIn("| Modified | `docs/guide.md` |", summary)
        self.assertIn("| Added | `docs/new \\| page.md` |", summary)
        self.assertIn("| Deleted | `README.md` |", summary)
        for step in changes.SKIPPED:
            self.assertIn(f"| {step} |", summary)
        self.assertIn("gate-macos-latest", summary)
        self.assertIn("::notice title=Documentation-only change::", printed)

    def test_the_report_fails_unless_the_change_is_documentation_only(self):
        env = self.repo.pull_request(lambda r: r.write("src/lib.rs", "pub fn g() {}\n"))
        with self.assertRaisesRegex(SystemExit, "`src/lib.rs` is not a Markdown file."):
            self.run_command(changes.report, env)
        self.assertNotIn("Every changed file is documentation", read(env["GITHUB_STEP_SUMMARY"]))
        with self.assertRaises(SystemExit):
            self.run_command(changes.report, dict(env, GITHUB_EVENT_NAME="push"))

    def test_the_report_fails_without_a_passing_privacy_check(self):
        env = self.repo.pull_request(lambda r: r.write("docs/guide.md", "Better guide\n"))
        for outcome in ("failure", "skipped", ""):
            with self.subTest(outcome=outcome):
                with self.assertRaisesRegex(SystemExit, "privacy"):
                    self.run_command(changes.report, dict(env, PRIVACY=outcome))

    def test_an_approval_label_repeats_the_documentation_checks(self):
        env = self.repo.pull_request(lambda r: r.write("docs/guide.md", "Better guide\n"),
                                     action="labeled", label="size-approved")
        self.run_command(changes.report, dict(env, GATE_ONLY="true"))
        summary = read(env["GITHUB_STEP_SUMMARY"])
        self.assertIn("The `size-approved` label was added.", summary)
        self.assertIn("nothing for an approval label to approve", summary)
        self.assertIn("| Judge size and allocations |", summary)


class MarkdownReadTests(unittest.TestCase):
    def test_including_markdown_in_rust_is_found(self):
        for text in (
            '#![doc = include_str!("../README.md")]',
            '#[doc = include_str!(\n    "../../docs/guide.md"\n)]\nmod a;',
            'const A: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/A.MD"));',
            'include!("notes.md");',
            'let r = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"));',
            'const README: &str = env!("CARGO_PKG_README");',
        ):
            with self.subTest(text=text):
                self.assertNotEqual(changes.markdown_reads("src/lib.rs", text), [])

    def test_a_build_script_naming_markdown_is_found(self):
        self.assertNotEqual(changes.markdown_reads(
            "crates/a/build.rs", 'fn main() { println!("cargo:rerun-if-changed=README.md"); }'),
            [])

    def test_python_naming_markdown_is_found(self):
        for text in ('open("docs/performance.md")', "Path('x').glob('*.MD')"):
            with self.subTest(text=text):
                self.assertNotEqual(changes.markdown_reads(".github/ci/x.py", text), [])

    def test_other_reads_and_mentions_are_not(self):
        for path, text in (
            ("src/tests.rs", 'const T: &[u8] = include_bytes!("../tests/fixtures/text.sse");'),
            ("tests/cli.rs", 'workspace.put("work/AGENTS.md", "Indent with tabs.\\n");'),
            ("src/lib.rs", '//! See `docs/architecture.md`.\nfn f() {}'),
            ("tests/usage.rs",
             'Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/models.json")'),
            (".github/ci/x.py", "import hashlib\nhashlib.md5(b'')"),
            (".github/ci/changes.py", 'SUFFIX = ".md"'),
            (".github/ci/test_changes.py", 'change("README.md")'),
        ):
            with self.subTest(path=path):
                self.assertEqual(changes.markdown_reads(path, text), [])

    def test_only_the_always_checked_guide_test_may_read_public_markdown(self):
        reader = 'Path("README.md").read_text()'
        self.assertEqual(changes.markdown_reads(".github/ci/test_public_docs.py", reader), [])
        self.assertTrue(changes.markdown_reads("scripts/test_public_docs.py", reader))
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        step = workflow.split("- name: Check repository privacy", 1)[1].split("- name:", 1)[0]
        self.assertIn("env.DOCS_ONLY == 'true'", step)
        self.assertIn("python3 -B -m unittest discover -s .github/ci", step)

    def test_no_skipped_rust_or_python_source_reads_markdown(self):
        # A documentation-only change skips the build and tests only while
        # nothing in those skipped steps reads Markdown.
        listed = subprocess.run(["git", "ls-files", "-z", "--", "*.rs", "*.py"], cwd=ROOT,
                                check=True, capture_output=True).stdout
        paths = [p for p in listed.decode("utf-8", "surrogateescape").split("\0") if p]
        self.assertTrue(any(p.endswith(".rs") for p in paths))
        found = [
            finding for path in paths
            for finding in changes.markdown_reads(
                path, (ROOT / path).read_text(encoding="utf-8", errors="replace"))
        ]
        self.assertEqual(found, [], "Change changes.py before a source may read Markdown.")


class WorkflowTests(unittest.TestCase):
    """The report must account for every step of the check job."""

    def steps(self):
        workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        job = re.split(r"^  check:\n", workflow, flags=re.M)[1]
        job = re.split(r"^  \S", job, flags=re.M)[0]
        blocks = re.split(r"^      - ", job, flags=re.M)[1:]
        found = {}
        for block in blocks:
            name = re.search(r"^name: (.+)$", block, re.M)
            if name:
                condition = re.search(r"^        if: (.+)$", block, re.M)
                found[name.group(1)] = condition.group(1) if condition else ""
        return found

    def test_every_step_runs_or_is_reported_as_skipped(self):
        steps = self.steps()
        self.assertEqual(set(steps), {changes.REPORT_STEP, *changes.RAN, *changes.SKIPPED})
        for name in (changes.REPORT_STEP, *changes.RAN):
            with self.subTest(step=name):
                self.assertIn("env.DOCS_ONLY == 'true'", steps[name])
        for name in changes.SKIPPED:
            with self.subTest(step=name):
                self.assertTrue(any(guard in steps[name] for guard in (
                    "env.DOCS_ONLY != 'true'",
                    # Runs only on a manual run, never for a pull request.
                    "github.event_name == 'workflow_dispatch'",
                    # Runs only after the tests, which a documentation-only change skips.
                    "steps.tests.outcome == 'success'",
                    # Runs only when a push to main found platform evidence. A pull
                    # request never looks for any.
                    "env.EVIDENCE != ''",
                )), steps[name])
