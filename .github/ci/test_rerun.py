"""Re-run once the jobs of a failed run that no hosted runner acquired.

The runs, jobs and annotations are synthetic but shaped like the Actions
API's answers for real runner shortages, for a queued job that a newer
run cancelled, and for jobs that started and then failed or were
cancelled.
"""

import ast
import contextlib
import copy
import io
import json
import re
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest.mock import patch

import rerun

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "example/axio"
RUN = 4100
HEAD = "a" * 40
NEWER = "b" * 40
NOT_ACQUIRED = ("The job was not acquired by Runner of type hosted even after multiple "
                "attempts")
CAPACITY = ("Due to capacity constraints, jobs targeting macOS arm64 runners may experience "
            "longer queue times.")
CANCELLED_FOR_NEWER = ("Canceling since a higher priority waiting request for "
                       "ci-refs/pull/7/merge exists")
RERUN = f"actions/runs/{RUN}/rerun-failed-jobs"
CI = (".github/workflows/ci.yml", "CI", ("check (ubuntu-latest)", "check (macos-latest)",
                                          "check (windows-latest)"), "classify")
RESUME = (".github/workflows/resume.yml", "Resume timing",
          ("resume (ubuntu-latest)", "resume (macos-latest)", "resume (windows-latest)"),
          "decide")


def annotation(level, message):
    return dict(path=".github", start_line=1, end_line=1, start_column=None, end_column=None,
                annotation_level=level, title="", message=message, raw_details="")


def started(job_id, name, conclusion="success"):
    """A job that a hosted runner picked up, as the API lists it once it ends."""
    last = {"success": "success", "failure": "failure", "cancelled": "cancelled"}[conclusion]
    steps = [dict(number=1, name="Set up job", status="completed", conclusion="success"),
             dict(number=2, name="Run the check", status="completed", conclusion=last),
             dict(number=3, name="Complete job", status="completed", conclusion="success")]
    return dict(
        id=job_id, run_id=RUN, run_attempt=1, name=name, status="completed",
        conclusion=conclusion, runner_id=1_000_000 + job_id,
        runner_name=f"GitHub Actions {1_000_000 + job_id}", runner_group_id=0,
        runner_group_name="GitHub Actions", created_at="2026-12-14T17:31:51Z",
        started_at="2026-12-14T17:31:58Z", completed_at="2026-12-14T17:34:14Z", steps=steps,
    )


def unacquired(job_id, name):
    """A job no hosted runner acquired: no runner, no steps, cancelled after 15 minutes.

    GitHub reports the creation time as its start.
    """
    return dict(
        id=job_id, run_id=RUN, run_attempt=1, name=name, status="completed",
        conclusion="cancelled", runner_id=0, runner_name="", runner_group_id=0,
        runner_group_name="", created_at="2026-12-14T17:31:51Z",
        started_at="2026-12-14T17:31:51Z", completed_at="2026-12-14T17:46:52Z", steps=[],
    )


class FakeGitHub:
    """Answers the REST calls the decision makes from one in-memory run."""

    def __init__(self):
        self.run, self.jobs, self.total = {}, [], None
        self.annotations, self.pulls, self.search = {}, {}, []
        self.branches = {"main": HEAD}
        self.calls, self.posts = [], []
        self.broken, self.refuse = set(), False

    def get(self, path, **params):
        self.calls.append(path)
        if path in self.broken:
            raise rerun.Failure(f"GitHub answered 502 for {path}.")
        if path == f"actions/runs/{RUN}":
            return copy.deepcopy(self.run)
        if path == f"actions/runs/{RUN}/attempts/1/jobs":
            assert params.get("per_page") == 100, params
            total = len(self.jobs) if self.total is None else self.total
            return dict(total_count=total, jobs=copy.deepcopy(self.jobs))
        match = re.fullmatch(r"check-runs/(\d+)/annotations", path)
        if match:
            return copy.deepcopy(self.annotations.get(int(match[1]), []))
        match = re.fullmatch(r"pulls/(\d+)", path)
        if match and int(match[1]) in self.pulls:
            return copy.deepcopy(self.pulls[int(match[1])])
        if path == "pulls":
            assert params.get("state") == "open", params
            return [pull for pull in copy.deepcopy(self.search)
                    if params.get("head") == pull["label"]]
        match = re.fullmatch(r"branches/(.+)", path)
        if match and match[1] in self.branches:
            return dict(name=match[1], commit=dict(sha=self.branches[match[1]]))
        raise rerun.Failure(f"GitHub answered 404 for {path}.")

    def post(self, path):
        self.calls.append(path)
        self.posts.append(path)
        if self.refuse:
            raise rerun.Failure(f"GitHub answered 403 for {path}.")


class DecideTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.home = Path(directory.name)
        self.github = FakeGitHub()

    def failed_run(self, workflow=CI, event="push", attempt=1, conclusion="failure",
                   head=HEAD, branch="main", pulls=(), owner="example"):
        """A completed run, as the event and the API describe it, with every job passed."""
        path, name, matrix, first = workflow
        payload = dict(
            id=RUN, name=name, path=path, event=event, status="completed",
            conclusion=conclusion, run_attempt=attempt, head_sha=head, head_branch=branch,
            html_url=f"https://github.example/{REPOSITORY}/actions/runs/{RUN}",
            pull_requests=[dict(number=number, head=dict(ref=branch, sha=head))
                           for number in pulls],
            repository=dict(full_name=REPOSITORY),
            head_repository=dict(full_name=f"{owner}/axio", owner=dict(login=owner)),
        )
        self.github.run = copy.deepcopy(payload)
        self.github.jobs = [started(10 + index, job) for index, job in
                            enumerate((first, *matrix))]
        return payload

    def short_of(self, index, *notes):
        """Make a matrix job one that no runner acquired, with these annotations."""
        job = self.github.jobs[index]
        self.github.jobs[index] = unacquired(job["id"], job["name"])
        self.github.annotations[job["id"]] = list(notes or (
            annotation("failure", NOT_ACQUIRED), annotation("notice", CAPACITY)))

    def handle(self, payload):
        event = self.home / "event.json"
        event.write_text(json.dumps(dict(action="completed", workflow_run=payload)))
        summary = self.home / "summary"
        summary.unlink(missing_ok=True)
        env = dict(GITHUB_EVENT_NAME="workflow_run", GITHUB_EVENT_PATH=str(event),
                   GITHUB_REPOSITORY=REPOSITORY, GITHUB_STEP_SUMMARY=str(summary))
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            rerun.handle(env, self.github)
        text = summary.read_text(encoding="utf-8") if summary.exists() else ""
        self.assertIn(text.strip(), printed.getvalue())
        return text

    def assert_skipped(self, summary, *reasons):
        self.assertEqual(self.github.posts, [])
        self.assertIn("No re-run:", summary)
        for reason in reasons:
            self.assertIn(reason, summary)

    def test_a_single_job_no_runner_acquired_is_re_run_once(self):
        run = self.failed_run()
        self.short_of(2)
        summary = self.handle(run)
        self.assertEqual(self.github.posts, [RERUN])
        self.assertIn("Re-ran 1 job never acquired: `check (macos-latest)`.", summary)
        self.assertIn(f"/actions/runs/{RUN}", summary)

    def test_several_jobs_no_runner_acquired_are_re_run_together(self):
        run = self.failed_run()
        self.short_of(2)
        self.short_of(3)
        summary = self.handle(run)
        self.assertEqual(self.github.posts, [RERUN])
        self.assertIn("Re-ran 2 jobs never acquired: `check (macos-latest)`, "
                      "`check (windows-latest)`.", summary)

    def test_a_job_that_started_and_failed_stops_the_re_run(self):
        run = self.failed_run()
        self.short_of(2)
        self.github.jobs[1] = started(11, "check (ubuntu-latest)", "failure")
        self.assert_skipped(self.handle(run), "`check (ubuntu-latest)` started and failed.")

    def test_a_job_that_started_and_was_cancelled_stops_the_re_run(self):
        run = self.failed_run()
        self.short_of(2)
        self.github.jobs[3] = started(13, "check (windows-latest)", "cancelled")
        self.assert_skipped(self.handle(run),
                            "`check (windows-latest)` started and was cancelled.")

    def test_every_job_that_started_is_named(self):
        run = self.failed_run()
        self.github.jobs[1] = started(11, "check (ubuntu-latest)", "failure")
        self.github.jobs[3] = started(13, "check (windows-latest)", "cancelled")
        self.assert_skipped(self.handle(run), "`check (ubuntu-latest)` started and failed",
                            "`check (windows-latest)` started and was cancelled")

    def test_the_annotation_alone_never_re_runs_a_job_that_started(self):
        # A step can write any annotation, but only a job that ran has a
        # runner or steps.
        run = self.failed_run()
        self.github.annotations[12] = [annotation("failure", NOT_ACQUIRED)]
        for field, value in (("steps", []), ("runner_id", 0), ("runner_name", "")):
            with self.subTest(without=field):
                job = started(12, "check (macos-latest)", "failure")
                job[field] = value
                self.github.jobs[2] = job
                self.assert_skipped(self.handle(run), "`check (macos-latest)` started")

    def test_a_queued_job_that_a_newer_run_cancelled_is_not_re_run(self):
        # It has no runner or steps either. Only the annotation tells it apart.
        run = self.failed_run()
        for notes in (
            (annotation("failure", CANCELLED_FOR_NEWER), annotation("notice", CAPACITY)),
            (annotation("notice", CAPACITY),),
            (annotation("warning", NOT_ACQUIRED),),
            (annotation("failure", NOT_ACQUIRED + " (paraphrased)"),),
        ):
            with self.subTest(notes=notes):
                self.short_of(2, *notes)
                self.assert_skipped(
                    self.handle(run), "`check (macos-latest)` never started, but GitHub "
                    "does not report that no runner acquired it")

    def test_a_job_with_no_annotations_and_no_runner_is_not_re_run(self):
        # As the API lists a job cancelled before GitHub queued it.
        run = self.failed_run()
        self.short_of(2)
        self.github.jobs[2].update(runner_id=None, runner_name=None)
        self.github.annotations[12] = []
        self.assert_skipped(self.handle(run), "`check (macos-latest)` never started")

    def test_only_a_first_attempt_is_re_run(self):
        run = self.failed_run(attempt=2)
        self.short_of(2)
        summary = self.handle(run)
        self.assert_skipped(summary, "attempt 2", "only a first attempt is re-run")
        self.assertEqual(self.github.calls, [])

    def test_a_run_that_was_already_re_run_is_left_alone(self):
        run = self.failed_run()
        self.short_of(2)
        self.github.run["run_attempt"] = 2
        self.assert_skipped(self.handle(run), "attempt 2 now", "already re-run")

    def test_only_a_failed_run_is_re_run(self):
        for conclusion in ("cancelled", "success", "startup_failure", "timed_out", None):
            with self.subTest(conclusion=conclusion):
                run = self.failed_run(conclusion=conclusion)
                self.short_of(2)
                self.github.calls.clear()
                summary = self.handle(run)
                self.assert_skipped(summary, f"`{conclusion}`", "only a failed run")
                self.assertEqual(self.github.calls, [])

    def test_a_run_with_no_failed_job_is_not_re_run(self):
        run = self.failed_run()
        self.assert_skipped(self.handle(run), "no job of the first attempt failed")

    def test_an_incomplete_job_list_is_not_trusted(self):
        run = self.failed_run()
        self.short_of(2)
        self.github.total = 120
        self.assert_skipped(self.handle(run), "listed 4 of the run's 120 jobs")

    def test_a_run_started_by_hand_is_left_to_whoever_started_it(self):
        for workflow in (CI, RESUME):
            with self.subTest(workflow=workflow[1]):
                run = self.failed_run(workflow, event="workflow_dispatch")
                self.short_of(2)
                self.github.calls.clear()
                self.assert_skipped(self.handle(run), "started by hand")
                self.assertEqual(self.github.calls, [])

    def test_other_events_and_workflows_are_not_re_run(self):
        run = self.failed_run(event="pull_request_target")
        self.short_of(2)
        self.assert_skipped(self.handle(run), "`pull_request_target`")
        run = self.failed_run((".github/workflows/other.yml", "CI", CI[2], CI[3]))
        self.short_of(2)
        self.assert_skipped(self.handle(run), "`.github/workflows/other.yml`")

    def test_a_push_to_main_is_re_run_while_it_is_mains_head(self):
        run = self.failed_run(event="push")
        self.short_of(2)
        self.handle(run)
        self.assertEqual(self.github.posts, [RERUN])
        self.assertIn("branches/main", self.github.calls)

    def test_a_superseded_push_or_nightly_run_is_not_re_run(self):
        for event in ("push", "schedule"):
            with self.subTest(event=event):
                run = self.failed_run(event=event)
                self.short_of(2)
                self.github.branches["main"] = NEWER
                self.assert_skipped(self.handle(run), "`main`'s head is now `bbbbbbbbbbbb`",
                                    "not the run's `aaaaaaaaaaaa`")

    def test_a_pull_request_is_re_run_while_the_run_has_its_head(self):
        run = self.failed_run(event="pull_request", branch="feature", pulls=(7,))
        self.short_of(2)
        self.github.pulls[7] = dict(number=7, state="open", head=dict(sha=HEAD))
        self.handle(run)
        self.assertEqual(self.github.posts, [RERUN])
        self.assertIn("pulls/7", self.github.calls)

    def test_a_superseded_pull_request_head_is_not_re_run(self):
        run = self.failed_run(event="pull_request", branch="feature", pulls=(7,))
        self.short_of(2)
        self.github.pulls[7] = dict(number=7, state="open", head=dict(sha=NEWER))
        self.assert_skipped(self.handle(run), "pull request #7's head is now `bbbbbbbbbbbb`",
                            "not the run's `aaaaaaaaaaaa`")

    def test_a_closed_pull_request_is_not_re_run(self):
        run = self.failed_run(event="pull_request", branch="feature", pulls=(7,))
        self.short_of(2)
        self.github.pulls[7] = dict(number=7, state="closed", head=dict(sha=HEAD))
        self.assert_skipped(self.handle(run), "pull request #7 is closed")

    def test_a_pull_request_from_a_fork_is_found_by_its_head_branch(self):
        # The event lists no pull request for a fork's run.
        run = self.failed_run(event="pull_request", branch="feature", owner="contributor")
        self.short_of(2)
        self.github.pulls[8] = dict(number=8, state="open", head=dict(sha=HEAD))
        for found, posts in (([8], [RERUN]), ([], []), ([8, 9], [])):
            with self.subTest(found=found):
                self.github.posts.clear()
                self.github.search = [dict(number=number, label="contributor:feature")
                                      for number in found]
                summary = self.handle(run)
                self.assertEqual(self.github.posts, posts)
                if not posts:
                    self.assertIn(f"{len(found)} open pull requests", summary)

    def test_resume_timing_is_re_run_whatever_mains_head(self):
        # It has no concurrency group, so a re-run cancels nothing, and each
        # timing is the only one of its commit.
        for event in ("push", "schedule"):
            with self.subTest(event=event):
                run = self.failed_run(RESUME, event=event)
                self.short_of(2)
                self.github.branches["main"] = NEWER
                self.github.posts.clear()
                self.github.calls.clear()
                summary = self.handle(run)
                self.assertEqual(self.github.posts, [RERUN])
                self.assertIn("Re-ran 1 job never acquired: `resume (macos-latest)`.",
                              summary)
                self.assertNotIn("branches/main", self.github.calls)

    def test_resume_timing_follows_the_same_rules_otherwise(self):
        run = self.failed_run(RESUME)
        self.short_of(2)
        self.github.jobs[1] = started(11, "resume (ubuntu-latest)", "failure")
        self.assert_skipped(self.handle(run), "`resume (ubuntu-latest)` started and failed.")
        self.assert_skipped(self.handle(self.failed_run(RESUME, attempt=2)), "attempt 2")

    def test_an_api_error_re_runs_nothing_and_says_why(self):
        run = self.failed_run(event="pull_request", branch="feature", pulls=(7,))
        self.short_of(2)
        self.github.pulls[7] = dict(number=7, state="open", head=dict(sha=HEAD))
        for path in (f"actions/runs/{RUN}", f"actions/runs/{RUN}/attempts/1/jobs",
                     "check-runs/12/annotations", "pulls/7"):
            with self.subTest(path=path):
                self.github.broken = {path}
                self.assert_skipped(self.handle(run), f"GitHub answered 502 for {path}.")
        run = self.failed_run()
        self.short_of(2)
        self.github.broken = {"branches/main"}
        self.assert_skipped(self.handle(run), "GitHub answered 502 for branches/main.")

    def test_an_unreadable_answer_re_runs_nothing_and_says_why(self):
        run = self.failed_run()
        self.short_of(2)
        self.github.jobs[2]["name"] = None
        self.github.annotations[12] = [None]
        summary = self.handle(run)
        self.assert_skipped(summary, "could not be read")

    def test_names_from_a_workflow_file_stay_on_one_line(self):
        run = self.failed_run()
        run["name"] = "CI\n::warning::injected"
        self.short_of(2)
        self.github.jobs[1] = started(11, "check\n::error::`injected`", "failure")
        summary = self.handle(run)
        self.assert_skipped(summary, "`check ::error:: injected ` started and failed.")
        self.assertNotRegex(summary, r"(?m)^::")

    def test_a_refused_re_run_says_why(self):
        run = self.failed_run()
        self.short_of(2)
        self.github.refuse = True
        summary = self.handle(run)
        self.assertEqual(self.github.posts, [RERUN])
        self.assertIn("No re-run: GitHub refused to re-run `check (macos-latest)`.", summary)
        self.assertIn(f"GitHub answered 403 for {RERUN}.", summary)

    def test_an_unreadable_event_re_runs_nothing(self):
        event = self.home / "event.json"
        event.write_text("{}")
        summary = self.home / "summary"
        with contextlib.redirect_stdout(io.StringIO()):
            rerun.handle(dict(GITHUB_EVENT_PATH=str(event), GITHUB_STEP_SUMMARY=str(summary),
                              GITHUB_REPOSITORY=REPOSITORY), self.github)
        self.assertIn("No re-run:", summary.read_text(encoding="utf-8"))
        self.assertEqual(self.github.calls, [])


class ClientTests(unittest.TestCase):
    ENV = dict(GITHUB_REPOSITORY=REPOSITORY, GH_TOKEN="synthetic-token",
               GITHUB_API_URL="https://api.github.example")

    def error(self, code):
        error = urllib.error.HTTPError("https://api.github.example", code, "error", {}, None)
        self.addCleanup(error.close)
        return error

    def test_a_re_run_request_is_sent_once_even_when_github_fails(self):
        with patch("urllib.request.urlopen", side_effect=self.error(502)) as urlopen, \
                patch("time.sleep") as sleep:
            with self.assertRaisesRegex(rerun.Failure, f"GitHub answered 502 for {RERUN}"):
                rerun.GitHub(self.ENV).post(RERUN)
        self.assertEqual(urlopen.call_count, 1)
        sleep.assert_not_called()
        request = urlopen.call_args.args[0]
        self.assertEqual(request.get_method(), "POST")
        self.assertEqual(request.full_url, f"https://api.github.example/repos/{REPOSITORY}/"
                                           f"{RERUN}")

    def test_a_read_is_retried_on_a_server_error_only(self):
        with patch("urllib.request.urlopen", side_effect=self.error(502)) as urlopen, \
                patch("time.sleep"):
            with self.assertRaises(rerun.Failure):
                rerun.GitHub(self.ENV).get(f"actions/runs/{RUN}")
        self.assertEqual(urlopen.call_count, 3)
        with patch("urllib.request.urlopen", side_effect=self.error(404)) as urlopen, \
                patch("time.sleep"):
            with self.assertRaisesRegex(rerun.Failure, "GitHub answered 404"):
                rerun.GitHub(self.ENV).get(f"actions/runs/{RUN}")
        self.assertEqual(urlopen.call_count, 1)

    def test_the_script_runs_alone_from_a_sparse_checkout(self):
        tree = ast.parse((ROOT / ".github/ci/rerun.py").read_text(encoding="utf-8"))
        imported = {alias.name.split(".")[0] for node in ast.walk(tree)
                    if isinstance(node, ast.Import) for alias in node.names}
        imported |= {node.module.split(".")[0] for node in ast.walk(tree)
                     if isinstance(node, ast.ImportFrom) and node.module}
        siblings = {path.stem for path in (ROOT / ".github/ci").glob("*.py")}
        self.assertEqual(imported & siblings, set())


def workflow(name):
    return (ROOT / ".github/workflows" / name).read_text(encoding="utf-8")


def block(text, key, indent):
    """The lines under `key:` at `indent` spaces, up to the next key at that indent."""
    match = re.search(rf"^{' ' * indent}{re.escape(key)}:.*\n((?:(?:{' ' * indent} .*)?\n)*)",
                      text, re.M)
    return match.group(1) if match else None


def uncommented(text):
    return re.sub(r"(?m)\s*#.*$", "", text)


class WorkflowTests(unittest.TestCase):
    def setUp(self):
        self.text = workflow("rerun.yml")
        self.jobs = block(self.text, "jobs", 0)

    def test_it_follows_ci_and_resume_timing_by_name_only_when_they_complete(self):
        triggers = uncommented(block(self.text, "on", 0))
        self.assertEqual(triggers.split(), [
            "workflow_run:", "workflows:", "[CI,", "Resume", "timing]", "types:", "[completed]"])
        for name, title in (("ci.yml", "CI"), ("resume.yml", "Resume timing")):
            with self.subTest(workflow=name):
                self.assertRegex(workflow(name), rf"(?m)^name: {title}$")

    def test_it_acts_only_on_a_failed_first_attempt(self):
        self.assertEqual(re.findall(r"^  ([\w-]+):$", self.jobs, re.M), ["rerun"])
        job = block(self.jobs, "rerun", 2)
        self.assertIn("    if: github.event.workflow_run.conclusion == 'failure' "
                      "&& github.event.workflow_run.run_attempt == 1\n", job)
        self.assertNotRegex(self.jobs, r"(?m)^    name: ")

    def test_only_its_job_writes_and_only_to_actions(self):
        self.assertRegex(self.text, r"(?m)^permissions:\n  contents: read\n(?!  )")
        job = block(self.jobs, "rerun", 2)
        permissions = uncommented(block(job, "permissions", 4))
        self.assertEqual(sorted(permissions.split()), sorted(
            ["contents:", "read", "actions:", "write", "checks:", "read"]))
        self.assertEqual(re.findall(r"\w[\w-]*:\s*write\b", uncommented(self.text)),
                         ["actions: write"])

    def test_it_runs_the_default_branchs_script_and_never_the_runs_code(self):
        job = uncommented(block(self.jobs, "rerun", 2))
        steps = re.split(r"(?m)^      - ", block(job, "steps", 4))[1:]
        self.assertEqual(len(steps), 2)
        checkout, decide = steps
        self.assertRegex(checkout, r"^uses: actions/checkout@[0-9a-f]{40}\n")
        self.assertEqual(sorted(block(checkout, "with", 8).split()), sorted([
            "persist-credentials:", "false", "sparse-checkout:", ".github/ci/rerun.py",
            "sparse-checkout-cone-mode:", "false"]))
        self.assertIn("run: python3 -B .github/ci/rerun.py", decide)
        self.assertEqual(block(decide, "env", 8).split(), ["GH_TOKEN:", "${{", "github.token",
                                                           "}}"])
        # Event fields such as a branch name are read from the event file,
        # never expanded into a command.
        for line in re.findall(r"(?m)^.*\$\{\{.*$", self.text):
            with self.subTest(line=line):
                self.assertNotIn("github.event", line.split("if:")[0])

    def test_every_workflow_is_pinned_uncached_and_guarded(self):
        found = {path.name for path in (ROOT / ".github/workflows").iterdir()}
        # A new workflow must join a guard on its permissions.
        self.assertEqual(found, {"ci.yml", "resume.yml", "rerun.yml", "rehearse.yml"})
        for name in sorted(found):
            with self.subTest(workflow=name):
                text = workflow(name)
                for action in re.findall(r"uses: (\S+)", text):
                    self.assertRegex(action, r"@[0-9a-f]{40}$")
                self.assertNotIn("actions/cache", text)
                self.assertNotRegex(text, r"(?m)^\s+cache:")
                self.assertNotIn("pull_request_target", text)


if __name__ == "__main__":
    unittest.main()
