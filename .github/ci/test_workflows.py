"""Keep the merge checks distinct from optional measurements."""
import os
import re
import runpy
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

WORKFLOWS = Path(__file__).resolve().parents[1] / "workflows"


def workflow(name):
    return (WORKFLOWS / name).read_text(encoding="utf-8")


class WorkflowTests(unittest.TestCase):
    def test_workflows_are_read_only_pinned_and_uncached(self):
        self.assertEqual({p.name for p in WORKFLOWS.iterdir()},
                         {"ci.yml", "resume.yml", "rehearse.yml"})
        for path in WORKFLOWS.iterdir():
            text = workflow(path.name)
            self.assertIn("permissions:\n  contents: read\n", text)
            self.assertNotRegex(text, r":\s*write\b")
            for action in re.findall(r"uses: (\S+)", text):
                self.assertRegex(action, r"@[0-9a-f]{40}$")
            self.assertEqual(text.count("actions/checkout@"), text.count("persist-credentials: false"))
            self.assertNotIn("actions/cache", text)
            self.assertNotRegex(text, r"(?m)^\s+cache:")
            self.assertNotIn("pull_request_target", text)

    def test_pr_checks_keep_their_names_and_only_linux_checks_docs(self):
        ci = workflow("ci.yml")
        self.assertIn("  pull_request:", ci)
        self.assertIn("  schedule:", ci)
        self.assertNotIn("  push:", ci)
        self.assertNotIn("labeled", ci)
        self.assertNotIn("continue-on-error", ci)
        self.assertNotIn("size.py", ci)
        self.assertNotIn("allocations.py", ci)
        for os in ("ubuntu", "windows", "macos"):
            job = ci.split(f"name: check ({os}-latest)\n")[1].split("\n\n")[0]
            self.assertIn(f"runs-on: {os}-latest", job)
            self.assertIn("python -B .github/ci/verify.py", job)
            self.assertIn("!cancelled()", job)
            self.assertIn("needs.classify.outputs.docs != 'true'", job)
        self.assertEqual(ci.count("changes.py report"), 1)
        self.assertEqual(ci.count("privacy.py"), 1)

    def test_measurements_are_nightly_or_manual_only(self):
        timing = workflow("resume.yml")
        self.assertIn("  schedule:", timing)
        self.assertIn("  workflow_dispatch:", timing)
        self.assertNotIn("  push:", timing)
        self.assertNotIn("pull_request", timing)
        self.assertNotIn("check (", timing)
        self.assertIn("os: [ubuntu-latest, macos-latest, windows-latest]", timing)
        for item in ("session::tests::resuming_a_thousand_turns", "size.py", "allocations.py"):
            self.assertIn(item, timing)

    def test_rehearsal_requires_all_three_platforms_before_packaging(self):
        text = workflow("rehearse.yml")
        self.assertIn("if: github.ref == 'refs/heads/main'", text)
        self.assertNotIn("continue-on-error", text)
        for os in ("ubuntu", "macos", "windows"):
            self.assertIn(f"- os: {os}-latest", text)
        self.assertLess(text.index("python -B .github/ci/verify.py"), text.index("rehearse.py build"))

    def test_local_and_hosted_rust_checks_match(self):
        script = WORKFLOWS.parent / "ci" / "verify.py"
        local = (WORKFLOWS.parents[1] / "scripts/check.sh").read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as parent, \
                patch.dict(os.environ, RUNNER_TEMP=parent), \
                patch("sys.platform", "linux"), patch("subprocess.run") as run:
            run.return_value.returncode = 0
            runpy.run_path(str(script))
        commands = [call.args[0] for call in run.call_args_list]
        rust = [" ".join(args) for args in commands if args[0] == "cargo"]
        self.assertEqual(rust, re.findall(r"^step .*? (cargo .+)$", local, re.M))
        self.assertEqual([cmd.split()[1] for cmd in rust], ["fmt", "clippy", "test"])
        self.assertEqual(commands[-1][-3:], ["discover", "-s", "scripts"])
