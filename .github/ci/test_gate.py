import contextlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import gate

HEAD = "a" * 40
OWN = 900
NUMBER = 46
JOB = "check (macos-latest)"


def sizes(head):
    return dict(platform="macOS ARM64", details=["Head `aaaaaaaaaaaa`."],
                head_sizes={"axio": head}, base_sizes={"axio": 1_000_000})


def counts(head):
    return dict(platform="macOS ARM64", details=[], head_counts={"w": dict(
        allocations=head, bytes=1000)}, base_counts={"w": dict(allocations=100, bytes=1000)})


def saved(run_id=800, **changes):
    data = dict(
        version=1, os="macos-latest", event="pull_request", pull_request=NUMBER, head=HEAD,
        tested="b" * 40, run_id=run_id, run_attempt=1,
        steps=dict(privacy="skipped", formatting="skipped", lint="success", tests="success",
                   size="failure", allocations="success"),
        size=sizes(1_060_000), allocations=counts(100),
    )
    return dict(data, **changes)


def archive(record):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as output:
        output.writestr(gate.RECORD, json.dumps(record))
    return data.getvalue()


class FakeGitHub:
    """Answers the REST calls the gate makes from in-memory runs."""

    def __init__(self, labels=(), runs=()):
        self.labels = set(labels)
        self.runs, self.jobs, self.artifacts, self.files = [], {}, {}, {}
        self.calls = []
        for run_id, record in runs:
            self.add(run_id, record)

    def add(self, run_id, record=None, status="completed", created="2026-12-14T10:00:00Z"):
        self.runs.append(dict(id=run_id, head_sha=HEAD, status=status))
        self.jobs[run_id] = [dict(name=JOB, status=status)]
        self.artifacts[run_id] = []
        if record is not None:
            self.upload(run_id, record, created)

    def upload(self, run_id, record, created="2026-12-14T10:00:00Z"):
        artifact_id = 5000 + len(self.files)
        self.files[artifact_id] = archive(record)
        self.artifacts[run_id].append(dict(
            id=artifact_id, name="gate-macos-latest", expired=False, size_in_bytes=900,
            created_at=created, workflow_run=dict(id=run_id, head_sha=HEAD),
        ))

    def finish(self, run_id):
        for run in self.runs:
            if run["id"] == run_id:
                run["status"] = "completed"
        for job in self.jobs[run_id]:
            job["status"] = "completed"

    def get(self, path, **params):
        self.calls.append(path)
        if path == f"actions/runs/{OWN}":
            return dict(workflow_id=7)
        if path == "actions/workflows/7/runs":
            assert params["event"] == "pull_request"
            return dict(workflow_runs=[r for r in self.runs if r["head_sha"] == params["head_sha"]])
        if path == f"pulls/{NUMBER}":
            return dict(labels=[dict(name=name) for name in sorted(self.labels)])
        kind, run_id = path.rsplit("/", 1)[1], int(path.split("/")[2])
        if kind == "jobs":
            return dict(jobs=self.jobs[run_id])
        if kind == "artifacts":
            return dict(artifacts=[a for a in self.artifacts[run_id] if a["name"] == params["name"]])
        raise AssertionError(f"Unexpected call {path}")

    def download(self, path):
        self.calls.append(path)
        return self.files[int(path.split("/")[2])]


class GateTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.env = dict(
            GITHUB_EVENT_PATH=str(self.root / "event.json"), GITHUB_RUN_ID=str(OWN),
            GITHUB_REPOSITORY="example/axio", MATRIX_OS="macos-latest",
        )
        self.label_event("labeled", "size-approved", ["size-approved"])

    def label_event(self, action, label, labels):
        payload = dict(action=action, label=dict(name=label), pull_request=dict(
            number=NUMBER, head=dict(sha=HEAD), labels=[dict(name=name) for name in labels],
        ))
        Path(self.env["GITHUB_EVENT_PATH"]).write_text(json.dumps(payload))

    def judge(self, github, **clock):
        with contextlib.redirect_stdout(io.StringIO()):
            return gate.judge_saved(self.env, github, **clock)

    def test_an_approval_label_passes_a_large_increase(self):
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, saved())])
        summary, failures = self.judge(github)
        self.assertEqual(failures, [])
        self.assertIn("Approved by the `size-approved` label", summary)
        self.assertIn("### Size ledger · macOS ARM64", summary)
        self.assertIn("### Allocation counts · macOS ARM64", summary)
        self.assertIn("[run 800, attempt 1](https://github.com/example/axio/actions/runs/800)",
                      summary)

    def test_without_the_label_the_increase_still_fails(self):
        github = FakeGitHub(labels={"allocations-approved", "docs"}, runs=[(800, saved())])
        summary, failures = self.judge(github)
        self.assertEqual(len(failures), 1)
        self.assertIn("size-approved", failures[0])
        self.assertIn("**Failed:**", summary)

    def test_a_removed_label_is_read_live_not_from_the_event(self):
        # The event payload can list labels that are gone by judgement time.
        self.label_event("unlabeled", "size-approved", ["size-approved"])
        github = FakeGitHub(labels=set(), runs=[(800, saved())])
        _, failures = self.judge(github)
        self.assertEqual(len(failures), 1)
        self.assertIn(f"pulls/{NUMBER}", github.calls)

    def test_each_label_approves_only_its_own_gate(self):
        record = saved(allocations=counts(200))
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, record)])
        _, failures = self.judge(github)
        self.assertEqual(len(failures), 1)
        self.assertIn("allocations-approved", failures[0])
        github.labels.add("allocations-approved")
        self.assertEqual(self.judge(github)[1], [])

    def test_labels_are_not_read_when_nothing_needs_approval(self):
        github = FakeGitHub(runs=[(800, saved(size=sizes(1_001_000)))])
        self.assertEqual(self.judge(github)[1], [])
        self.assertNotIn(f"pulls/{NUMBER}", github.calls)

    def test_a_failed_correctness_step_cannot_be_approved(self):
        record = saved()
        record["steps"]["tests"] = "failure"
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, record)])
        with self.assertRaisesRegex(gate.Failure, "Test and check for leftover temporary "
                                    "files failure"):
            self.judge(github)
        self.assertNotIn(f"pulls/{NUMBER}", github.calls)

    def test_linux_runs_privacy_and_formatting_too(self):
        self.env["MATRIX_OS"] = "ubuntu-latest"
        record = saved(os="ubuntu-latest")
        github = FakeGitHub(labels={"size-approved"})
        github.add(800)
        github.jobs[800][0]["name"] = "check (ubuntu-latest)"
        github.upload(800, record)
        github.artifacts[800][0]["name"] = "gate-ubuntu-latest"
        with self.assertRaisesRegex(gate.Failure, "Check repository privacy skipped. "
                                    "Check formatting skipped."):
            self.judge(github)
        record["steps"].update(privacy="success", formatting="success")
        github.files[5000] = archive(record)
        self.assertEqual(self.judge(github)[1], [])

    def test_a_missing_step_or_measurement_cannot_be_approved(self):
        record = saved(allocations=None)
        del record["steps"]["lint"]
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, record)])
        with self.assertRaises(gate.Failure) as raised:
            self.judge(github)
        self.assertIn("Lint did not run.", str(raised.exception))
        self.assertIn("The allocations measurement did not complete.", str(raised.exception))

    def test_a_missing_artifact_asks_for_a_full_rerun(self):
        github = FakeGitHub(labels={"size-approved"})
        github.add(800)
        with self.assertRaisesRegex(gate.Failure, "Re-run the full CI workflow"):
            self.judge(github)
        github.upload(800, saved())
        github.artifacts[800][0]["expired"] = True
        with self.assertRaisesRegex(gate.Failure, "Re-run the full CI workflow"):
            self.judge(github)

    def test_results_for_another_head_or_pull_request_are_refused(self):
        for changes, text in (
            (dict(head="c" * 40), "head"), (dict(pull_request=7), "pull_request 7"),
            (dict(event="push"), "event 'push'"), (dict(os="windows-latest"), "os"),
            (dict(run_id=1), "run_id 1"),
        ):
            with self.subTest(changes=changes):
                github = FakeGitHub(labels={"size-approved"}, runs=[(800, saved(**changes))])
                with self.assertRaisesRegex(gate.Failure, text):
                    self.judge(github)

    def test_the_newest_measurement_wins(self):
        failed = saved(run_id=801)
        failed["steps"]["tests"] = "failure"
        github = FakeGitHub(labels={"size-approved"})
        github.add(800, saved(), created="2026-12-14T10:00:00Z")
        github.add(801, failed, created="2026-12-14T11:00:00Z")
        github.add(OWN)
        with self.assertRaisesRegex(gate.Failure, "Run 801"):
            self.judge(github)

    def test_a_running_full_run_is_awaited_before_judging(self):
        github = FakeGitHub(labels={"size-approved"})
        github.add(800, saved())
        github.add(801, status="in_progress")
        github.add(OWN, status="in_progress")
        failed = saved(run_id=801)
        failed["steps"]["lint"] = "failure"
        naps = []

        def sleep(seconds):
            naps.append(seconds)
            github.upload(801, failed, created="2026-12-14T11:00:00Z")
            github.finish(801)

        with self.assertRaisesRegex(gate.Failure, "Run 801 cannot be approved"):
            self.judge(github, sleep=sleep, clock=lambda: 0)
        self.assertEqual(naps, [gate.POLL_SECONDS])

    def test_other_platforms_and_label_runs_are_not_awaited(self):
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, saved())])
        github.add(801, status="in_progress")
        github.jobs[801] = [dict(name="check (ubuntu-latest)", status="in_progress"),
                            dict(name=JOB, status="completed")]
        github.add(802, status="in_progress")
        github.jobs[802] = [dict(name="classify", status="completed"),
                            dict(name="check", status="completed")]

        def sleep(_):
            raise AssertionError("waited without need")

        self.assertEqual(self.judge(github, sleep=sleep)[1], [])

    def test_a_job_carried_into_a_rerun_is_judged_from_the_attempt_that_ran_it(self):
        # Re-running only another platform's failed job lists this one again
        # in the new attempt. Its record keeps the attempt it ran in, and
        # nothing waits for the other platform.
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, saved())])
        github.runs[0]["status"] = "in_progress"
        github.jobs[800] = [dict(name="classify", status="completed", run_attempt=2),
                            dict(name=JOB, status="completed", run_attempt=2),
                            dict(name="check (windows-latest)", status="queued", run_attempt=2)]

        def sleep(_):
            raise AssertionError("waited without need")

        summary, failures = self.judge(github, sleep=sleep)
        self.assertEqual(failures, [])
        self.assertIn("[run 800, attempt 1]", summary)

    def test_a_run_still_classifying_its_changes_is_awaited(self):
        # A run creates its check jobs only once the classify job finishes.
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, saved())])
        github.add(801, status="in_progress")
        github.jobs[801] = [dict(name="classify", status="in_progress")]
        failed = saved(run_id=801)
        failed["steps"]["lint"] = "failure"
        naps = []

        def sleep(seconds):
            naps.append(seconds)
            github.jobs[801].append(dict(name=JOB, status="completed"))
            github.upload(801, failed, created="2026-12-14T11:00:00Z")
            github.finish(801)

        with self.assertRaisesRegex(gate.Failure, "Run 801 cannot be approved"):
            self.judge(github, sleep=sleep, clock=lambda: 0)
        self.assertEqual(naps, [gate.POLL_SECONDS])

    def test_the_wait_is_bounded(self):
        github = FakeGitHub(labels={"size-approved"}, runs=[(800, saved())])
        github.add(801, status="queued")
        github.jobs[801] = []
        now = [0]

        def sleep(seconds):
            now[0] += seconds

        with self.assertRaisesRegex(gate.Failure, "Run 801 was still running"):
            self.judge(github, sleep=sleep, clock=lambda: now[0])
        self.assertGreaterEqual(now[0], gate.WAIT_SECONDS)
        self.assertLess(now[0], gate.WAIT_SECONDS + gate.POLL_SECONDS)

    def test_a_full_run_reads_labels_only_when_a_gate_needs_them(self):
        folder = self.root / "measurements"
        self.env.update(RUNNER_TEMP=str(self.root), GITHUB_EVENT_NAME="pull_request")
        folder.mkdir()
        (folder / "size.json").write_text(json.dumps(sizes(1_060_000)))
        github = FakeGitHub(labels={"size-approved"})
        summary, failures = gate.judge_here(self.env, github)
        self.assertEqual(failures, [])
        self.assertIn("Approved by the `size-approved` label", summary)
        self.assertNotIn("Allocation counts", summary)
        self.assertEqual(github.calls, [f"pulls/{NUMBER}"])
        github = FakeGitHub()
        self.env["GITHUB_EVENT_NAME"] = "push"
        self.assertEqual(gate.judge_here(self.env, github)[1], [])
        self.assertEqual(github.calls, [])

    def test_a_full_run_records_steps_and_measurements(self):
        folder = self.root / "measurements"
        self.env.update(
            RUNNER_TEMP=str(self.root), GITHUB_EVENT_NAME="pull_request", GITHUB_SHA="b" * 40,
            GITHUB_RUN_ATTEMPT="2", STEPS=json.dumps(dict(
                privacy=dict(outcome="success", conclusion="success"),
                lint=dict(outcome="success", conclusion="success"),
                tests=dict(outcome="failure", conclusion="failure"),
                size=dict(outcome="success", conclusion="success"),
            )),
        )
        folder.mkdir()
        (folder / "size.json").write_text(json.dumps(sizes(1_000_000)))
        def run(arguments, **options):
            raise FileNotFoundError(arguments[0])

        with contextlib.redirect_stdout(io.StringIO()):
            gate.record(self.env, run=run)
        record = json.loads((folder / gate.RECORD).read_text())
        self.assertEqual(record["head"], HEAD)
        self.assertEqual(record["tested"], "b" * 40)
        self.assertEqual((record["run_id"], record["run_attempt"]), (OWN, 2))
        self.assertEqual(record["steps"], dict(
            privacy="success", formatting=None, lint="success", tests="failure",
            size="success", allocations=None,
        ))
        self.assertEqual(record["size"], sizes(1_000_000))
        self.assertIsNone(record["allocations"])
        self.assertEqual(gate.problems(record, HEAD, NUMBER, "macos-latest", OWN), [
            "Test and check for leftover temporary files failure.",
            "The allocations measurement did not complete.",
        ])

    def test_the_token_is_not_forwarded_to_artifact_storage(self):
        requests = []

        class Response(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

        def urlopen(request, timeout):
            requests.append(request)
            return Response(b'{"labels": []}')

        github = gate.GitHub(dict(GITHUB_REPOSITORY="example/axio", GH_TOKEN="synthetic"))
        with patch("gate.urllib.request.urlopen", urlopen):
            self.assertEqual(gate.labels(github, NUMBER), set())
        request = requests[0]
        self.assertEqual(request.full_url, f"https://api.github.com/repos/example/axio/pulls/{NUMBER}")
        self.assertEqual(request.unredirected_hdrs, {"Authorization": "Bearer synthetic"})
        self.assertNotIn("Authorization", request.headers)
