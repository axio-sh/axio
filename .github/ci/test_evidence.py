import contextlib
import copy
import io
import json
import os
import re
import subprocess
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import evidence
import gate

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "example/axio"
SERVER = "https://github.example"
WORKFLOW_ID = 77
OWN = 900
PLATFORMS = ("ubuntu-latest", "macos-latest", "windows-latest")
IMAGES = {
    "ubuntu-latest": dict(os="ubuntu26", version="20261129.15.1", arch="X64"),
    "macos-latest": dict(os="macos26", version="20261207.0551.1", arch="ARM64"),
    "windows-latest": dict(os="win25-vs2026", version="20261207.335.1", arch="X64"),
}
TOOLCHAIN = dict(release="1.98.1", commit="c" * 40, host="x86_64-unknown-linux-gnu")
CHECKOUT = "Run actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1"
FRAME = ("Set up job", CHECKOUT, f"Post {CHECKOUT}", "Complete job")


def check_steps():
    """The named steps of ci.yml's check job, with their conditions."""
    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    job = re.split(r"^  check:\n", workflow, flags=re.M)[1]
    job = re.split(r"^  \S", job, flags=re.M)[0]
    found = {}
    for block in re.split(r"^      - ", job, flags=re.M)[1:]:
        name = re.search(r"^name: (.+)$", block, re.M)
        if name:
            condition = re.search(r"^        if: (.+)$", block, re.M)
            found[name.group(1)] = condition.group(1) if condition else ""
    return found


def log(version, steps=()):
    """A job log as GitHub serves it: the runner's header, then the steps."""
    lines = [
        "Current runner version: '2.338.2'",
        "##[group]Runner Image Provisioner", "Hosted Compute Agent", "Version: 20261111.635",
        "##[endgroup]",
        "##[group]Operating System", "Example OS", "##[endgroup]",
        "##[group]Runner Image", "Image: example-image", f"Version: {version}", "##[endgroup]",
        "##[group]GITHUB_TOKEN Permissions", "Contents: read", "##[endgroup]",
        f"##[group]{CHECKOUT}", "##[endgroup]", *steps,
    ]
    return ("﻿" + "".join(f"2026-12-14T10:00:00.0000000Z {line}\n" for line in lines)).encode()


def outcome(name, platform, mode):
    """What a step of a check job concluded in each kind of run."""
    linux = platform == "ubuntu-latest"
    if name in FRAME:
        return "success"
    if mode in ("full", "failed"):
        skip = name in evidence.MAY_SKIP or (not linux and name in evidence.LINUX_REQUIRED)
        if mode == "failed" and name == "Test and check for leftover temporary files":
            return "failure"
    elif mode == "light":
        skip = not (name == evidence.REUSE_STEP or (linux and name == "Check repository privacy"))
    elif mode == "docs":
        skip = name not in ("Check repository privacy", "Report a documentation-only change")
    else:
        skip = name != "Judge size and allocations"
    return "skipped" if skip else "success"


def moment(seconds):
    return f"2026-12-14T{seconds // 3600 % 24:02d}:{seconds // 60 % 60:02d}:{seconds % 60:02d}Z"


def job(job_id, platform, mode="full"):
    names = [*FRAME[:2], *check_steps(), *FRAME[2:]]
    failed = mode == "failed" and platform == "macos-latest"
    return dict(
        id=job_id, name=f"check ({platform})", status="completed",
        conclusion="failure" if failed else "success",
        labels=[platform if mode in ("full", "failed", "light") else "ubuntu-latest"],
        runner_id=job_id, runner_name=f"GitHub Actions {job_id}",
        runner_group_name="GitHub Actions", run_attempt=1,
        started_at=moment(job_id), completed_at=moment(job_id + 180), steps=[
            dict(number=number, name=name, status="completed",
                 conclusion=outcome(name, platform, "failed" if failed else
                                    "full" if mode == "failed" else mode))
            for number, name in enumerate(names, 1)
        ],
    )


class FakeGitHub:
    """Answers the REST calls the search makes from in-memory runs."""

    def __init__(self):
        self.runs, self.jobs, self.attempts, self.artifacts = [], {}, {}, {}
        self.records, self.logs, self.commits, self.pulls = {}, {}, {}, {}
        self.calls = []
        self.broken = False

    def get(self, path, **params):
        self.calls.append(path)
        if self.broken:
            raise gate.Failure(f"GitHub answered 502 for {path}.")
        if path == f"actions/runs/{OWN}":
            return dict(id=OWN, workflow_id=WORKFLOW_ID)
        if path == f"actions/workflows/{WORKFLOW_ID}/runs":
            runs = [run for run in self.runs if run["head_sha"] == params["head_sha"]
                    and run["event"] == params.get("event", run["event"])
                    and run["head_branch"] == params.get("branch", run["head_branch"])]
            runs.sort(key=lambda run: run["created_at"], reverse=True)
            return dict(total_count=len(runs), workflow_runs=runs)
        match = re.fullmatch(r"actions/runs/(\d+)/(jobs|artifacts)", path)
        if match and int(match[1]) in self.jobs:
            if match[2] == "jobs":
                assert params.get("filter") == "latest", params
                return dict(jobs=self.jobs[int(match[1])])
            return dict(artifacts=self.artifacts[int(match[1])])
        match = re.fullmatch(r"actions/runs/(\d+)/attempts/(\d+)/jobs", path)
        if match and int(match[2]) in self.attempts.get(int(match[1]), {}):
            return dict(jobs=self.attempts[int(match[1])][int(match[2])])
        match = re.fullmatch(r"git/commits/(\w+)", path)
        if match and match[1] in self.commits:
            return self.commits[match[1]]
        match = re.fullmatch(r"commits/(\w+)/pulls", path)
        if match:
            return self.pulls.get(match[1], [])
        raise gate.Failure(f"GitHub answered 404 for {path}.")

    def download(self, path):
        self.calls.append(path)
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as output:
            output.writestr(gate.RECORD, json.dumps(self.records[int(path.split("/")[2])]))
        return data.getvalue()

    def head(self, path, size):
        self.calls.append(path)
        if self.broken:
            raise gate.Failure(f"GitHub answered 502 for {path}.")
        match = re.fullmatch(r"actions/jobs/(\d+)/logs", path)
        if not match or int(match[1]) not in self.logs:
            raise gate.Failure(f"GitHub answered 404 for {path}.")
        return self.logs[int(match[1])][:size]


class Repository:
    """A throwaway repository on main whose pull requests merge as single commits."""

    def __init__(self, test, channel="1.98.1"):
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
        self.write("src/lib.rs", "pub fn one() {}\n")
        self.write("rust-toolchain.toml", f'[toolchain]\nchannel = "{channel}"\n')
        self.write(".github/workflows/ci.yml", "name: CI\n")
        self.write("docs/guide.txt", "Guide\n")
        self.first = self.merge()

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, env=self.env, check=True,
                              capture_output=True, text=True).stdout.strip()

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)

    def merge(self, files=None):
        """Commit the files on main, as a squash merge does."""
        for path, text in (files or {}).items():
            self.write(path, text)
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def tree(self, commit):
        return self.git("rev-parse", f"{commit}^{{tree}}")

    def env_for(self, name, before=None, sha=None, event=True):
        path = self.home / "event.json"
        path.unlink(missing_ok=True)
        if event:
            path.write_text(json.dumps({} if before is None else dict(before=before)))
        return dict(
            GITHUB_EVENT_NAME=name, GITHUB_EVENT_PATH=str(path),
            GITHUB_SHA=sha or self.git("rev-parse", "HEAD"), GITHUB_REPOSITORY=REPOSITORY,
            GITHUB_RUN_ID=str(OWN), GITHUB_SERVER_URL=SERVER,
            GITHUB_OUTPUT=str(self.home / "output"),
            GITHUB_STEP_SUMMARY=str(self.home / "summary"),
        )


class Actions:
    """Runs of ci.yml, as the API reports them, for commits of a Repository."""

    def __init__(self, repo):
        self.repo = repo
        self.github = FakeGitHub()
        self.count = 0
        self.saved = {}

    def run(self, commit, mode="full", event="push", head=None, status="completed"):
        """Add a run that checked out `commit`'s tree. Returns the run."""
        self.count += 1
        run_id = 100 + self.count
        head = head or commit
        tree = self.repo.tree(commit)
        if event == "pull_request":
            # The merge commit of the pull request's head into main.
            tested = f"{run_id:040x}"
            parents = [self.repo.git("rev-parse", f"{commit}^"), head]
        else:
            tested, parents = commit, [self.repo.git("rev-parse", f"{commit}^")]
        self.github.commits[tested] = dict(
            sha=tested, tree=dict(sha=tree), parents=[dict(sha=sha) for sha in parents])
        failed = mode == "failed" or status != "completed"
        run = dict(
            id=run_id, run_number=run_id, run_attempt=1, event=event, head_sha=head,
            head_branch="feature" if event == "pull_request" else "main",
            status=status, conclusion=None if status != "completed" else
            "failure" if failed else "success",
            path=".github/workflows/ci.yml", workflow_id=WORKFLOW_ID,
            repository=dict(full_name=REPOSITORY),
            created_at=f"2026-12-14T{10 + self.count // 60:02d}:{self.count % 60:02d}:00Z",
        )
        self.github.runs.append(run)
        jobs = [dict(id=run_id * 10, name="classify", status="completed",
                     conclusion="success", labels=["ubuntu-latest"], run_attempt=1, steps=[])]
        self.github.jobs[run_id], self.github.attempts[run_id] = jobs, {1: jobs}
        self.github.artifacts[run_id] = []
        for index, platform in enumerate(PLATFORMS, 1):
            job_id = run_id * 10 + index
            jobs.append(job(job_id, platform, mode))
            self.github.logs[job_id] = log(IMAGES[platform]["version"])
            if mode not in ("full", "failed"):
                continue
            linux = "success" if platform == "ubuntu-latest" else "skipped"
            self.saved[run_id, platform] = dict(
                version=1, os=platform, event=event, pull_request=None, head=head,
                tested=tested, run_id=run_id, run_attempt=1,
                steps=dict(privacy=linux, formatting=linux, lint="success", tests="success",
                           size="success", allocations="success"),
                size=dict(platform=platform), allocations=dict(platform=platform),
                tree=tree, workflow=self.repo.git("rev-parse", f"{commit}:.github"),
                image=dict(IMAGES[platform]), toolchain=dict(TOOLCHAIN),
            )
            self.upload(run, platform, job_id)
        return run

    def upload(self, run, platform, job_id):
        """Save the job's `gate-<os>` artifact. A rerun of the job replaces the earlier one."""
        record = copy.deepcopy(self.saved[run["id"], platform])
        self.github.records[job_id] = dict(record, run_attempt=run["run_attempt"])
        artifacts = [artifact for artifact in self.github.artifacts[run["id"]]
                     if artifact["name"] != f"gate-{platform}"]
        artifacts.append(dict(
            id=job_id, name=f"gate-{platform}", expired=False, size_in_bytes=900,
            created_at=run["created_at"], workflow_run=dict(id=run["id"], head_sha=run["head_sha"]),
        ))
        self.github.artifacts[run["id"]] = artifacts

    def cancel(self, run, platform):
        """Cancel the platform's job in the latest attempt before it gets a runner."""
        found = self.job(run, platform)
        found.update(conclusion="cancelled", runner_id=0, runner_name="",
                     runner_group_name=None, steps=[])
        self.github.artifacts[run["id"]] = [
            artifact for artifact in self.github.artifacts[run["id"]]
            if artifact["name"] != f"gate-{platform}"]
        run["conclusion"] = "cancelled"

    def rerun(self, run, platform, conclusion="success"):
        """Re-run the platform's job in a new attempt, as re-running failed jobs does.

        As the API reports it, the new attempt lists every other job again
        under a new id and the new attempt's number, with the runner, start,
        end, steps and log of the execution it carries over.
        """
        attempt = run["run_attempt"] = run["run_attempt"] + 1
        jobs = []
        for old in self.github.jobs[run["id"]]:
            job_id = old["id"] + 100_000
            if old["name"] == f"check ({platform})":
                new = job(job_id, platform)
                self.github.logs[job_id] = log(IMAGES[platform]["version"])
                if conclusion == "success":
                    self.upload(run, platform, job_id)
                else:
                    new.update(conclusion=conclusion, runner_id=0, runner_name="",
                               runner_group_name=None, steps=[])
            else:
                new = dict(old, id=job_id)
                if old["id"] in self.github.logs:
                    self.github.logs[job_id] = self.github.logs[old["id"]]
            new["run_attempt"] = attempt
            jobs.append(new)
        self.github.jobs[run["id"]] = self.github.attempts[run["id"]][attempt] = jobs
        run["conclusion"] = conclusion

    def pull_request(self, commit, *modes, number=60, tree_of=None):
        """Merge pull request `number` as `commit`, after runs that checked out `tree_of`."""
        head = f"{number:x}".rjust(40, "d")
        self.github.pulls[commit] = [dict(
            number=number, merge_commit_sha=commit, merged_at="2026-12-14T12:00:00Z",
            base=dict(ref="main"), head=dict(sha=head),
        )]
        return [self.run(tree_of or commit, mode, "pull_request", head) for mode in modes]

    def record(self, run, platform):
        """The record in the run's `gate-<os>` artifact."""
        [artifact] = [artifact for artifact in self.github.artifacts[run["id"]]
                      if artifact["name"] == f"gate-{platform}"]
        return self.github.records[artifact["id"]]

    def job(self, run, platform, attempt=None):
        """The platform's job in the latest attempt, or in the given one."""
        jobs = self.github.attempts[run["id"]][attempt] if attempt else self.github.jobs[run["id"]]
        [found] = [found for found in jobs if found["name"] == f"check ({platform})"]
        return found


def read(path):
    return Path(path).read_text() if Path(path).exists() else ""


class LogTests(unittest.TestCase):
    def test_the_image_version_comes_from_the_runner_header(self):
        self.assertEqual(evidence.image_from_log(log("20261207.335.1")), "20261207.335.1")

    def test_a_header_written_after_a_step_starts_is_ignored(self):
        text = log("1").decode().replace("##[group]Runner Image\n", "##[group]Runner\n", 1)
        forged = ["##[group]Runner Image", "Version: 2", "##[endgroup]"]
        stamped = text + "".join(f"2026-12-14T10:00:01.0000000Z {line}\n" for line in forged)
        self.assertIsNone(evidence.image_from_log(stamped.encode()))

    def test_a_log_without_a_header_has_no_version(self):
        for text in (b"", b"\xef\xbb\xbfplain text\n", "﻿\n".encode()):
            with self.subTest(text=text):
                self.assertIsNone(evidence.image_from_log(text))


class JobTests(unittest.TestCase):
    def test_a_full_job_on_its_own_hosted_runner_passes(self):
        for platform in PLATFORMS:
            with self.subTest(platform=platform):
                self.assertEqual(evidence.job_problems(job(1, platform), platform), [])

    def test_a_job_on_another_platform_is_refused(self):
        found = job(1, "macos-latest")
        found["labels"] = ["ubuntu-latest"]
        self.assertTrue(evidence.job_problems(found, "macos-latest"))

    def test_a_self_hosted_runner_is_refused(self):
        found = job(1, "ubuntu-latest")
        found["runner_group_name"] = "Default"
        self.assertTrue(evidence.job_problems(found, "ubuntu-latest"))

    def test_a_job_whose_runner_was_never_acquired_is_refused(self):
        found = job(1, "macos-latest")
        found.update(conclusion="cancelled", runner_name=None, runner_group_name=None, steps=[])
        problems = evidence.job_problems(found, "macos-latest")
        self.assertTrue(problems)
        self.assertIn("runner", " ".join(problems))

    def test_every_required_step_must_succeed(self):
        for name in evidence.REQUIRED:
            for conclusion in ("skipped", "failure", "cancelled", None):
                with self.subTest(step=name, conclusion=conclusion):
                    found = job(1, "windows-latest")
                    for step in found["steps"]:
                        if step["name"] == name:
                            step["conclusion"] = conclusion
                    self.assertTrue(evidence.job_problems(found, "windows-latest"))

    def test_a_missing_or_unknown_step_is_refused(self):
        found = job(1, "macos-latest")
        found["steps"] = [step for step in found["steps"] if step["name"] != "Lint"]
        self.assertTrue(evidence.job_problems(found, "macos-latest"))
        found = job(1, "macos-latest")
        found["steps"].insert(3, dict(number=99, name="A new step", status="completed",
                                      conclusion="skipped"))
        self.assertTrue(evidence.job_problems(found, "macos-latest"))

    def test_linux_must_check_privacy_and_formatting(self):
        for name in evidence.LINUX_REQUIRED:
            with self.subTest(step=name):
                found = job(1, "ubuntu-latest")
                for step in found["steps"]:
                    if step["name"] == name:
                        step["conclusion"] = "skipped"
                self.assertTrue(evidence.job_problems(found, "ubuntu-latest"))

    def test_documentation_label_and_light_jobs_are_refused(self):
        for mode in ("docs", "label", "light"):
            for platform in PLATFORMS:
                with self.subTest(mode=mode, platform=platform):
                    self.assertTrue(evidence.job_problems(job(1, platform, mode), platform))


class SearchCase(unittest.TestCase):
    channel = "1.98.1"

    def setUp(self):
        self.repo = Repository(self, self.channel)
        self.actions = Actions(self.repo)
        self.github = self.actions.github

    def search(self):
        return evidence.Search(self.repo.env_for("push"), self.github, self.repo.root)

    def refused(self, run, commit):
        with self.assertRaises(evidence.NoEvidence) as caught:
            self.search().verify(run, commit)
        return str(caught.exception)


class VerifyTests(SearchCase):
    def test_a_full_run_is_evidence_for_its_tree(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        run = self.actions.run(commit)
        found = self.search().verify(run, commit)
        self.assertEqual((found.run, found.attempt, found.commit), (run["id"], 1, commit))
        self.assertEqual(found.tree, self.repo.tree(commit))
        self.assertEqual(found.images, IMAGES)
        self.assertEqual(found.url, f"{SERVER}/{REPOSITORY}/actions/runs/{run['id']}")

    def test_a_pull_request_run_is_evidence_for_its_merge_tree(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        [run] = self.actions.pull_request(commit, "full")
        self.assertEqual(self.search().verify(run, commit).run, run["id"])

    def test_documentation_label_light_and_failed_runs_are_never_evidence(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        for mode in ("docs", "label", "light", "failed"):
            with self.subTest(mode=mode):
                self.refused(self.actions.run(commit, mode), commit)

    def test_an_unfinished_run_is_not_evidence(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        self.refused(self.actions.run(commit, status="in_progress"), commit)

    def test_evidence_for_another_tree_is_refused(self):
        other = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        commit = self.repo.merge({"docs/guide.txt": "Changed\n"})
        self.refused(self.actions.run(other), commit)

    def test_the_recorded_tree_must_be_the_one_github_reports(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        run = self.actions.run(commit)
        self.github.commits[commit]["tree"]["sha"] = "0" * 40
        self.refused(run, commit)
        run = self.actions.run(commit)
        self.actions.record(run, "windows-latest")["tree"] = "0" * 40
        self.refused(run, commit)

    def test_a_merge_commit_must_belong_to_the_runs_head(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        [run] = self.actions.pull_request(commit, "full")
        tested = self.actions.record(run, "ubuntu-latest")["tested"]
        self.github.commits[tested]["parents"][1]["sha"] = "e" * 40
        self.refused(run, commit)

    def test_another_workflow_or_repository_is_refused(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        for key, value in (("path", ".github/workflows/other.yml"), ("workflow_id", 78),
                           ("repository", dict(full_name="example/fork"))):
            with self.subTest(key=key):
                run = self.actions.run(commit)
                run[key] = value
                self.refused(run, commit)

    def test_a_missing_expired_or_foreign_artifact_is_refused(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        changes = (
            lambda artifacts: artifacts.pop(),
            lambda artifacts: artifacts[0].update(expired=True),
            lambda artifacts: artifacts[1].update(workflow_run=dict(id=1, head_sha=commit)),
            lambda artifacts: artifacts.append(dict(artifacts[0], id=1)),
        )
        for index, change in enumerate(changes):
            with self.subTest(change=index):
                run = self.actions.run(commit)
                change(self.github.artifacts[run["id"]])
                self.refused(run, commit)

    def test_the_record_must_match_its_job_and_tree(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        changes = dict(
            run_attempt=2, os="ubuntu-latest", run_id=1, version=2, event="schedule",
            workflow="0" * 40, size=None, allocations=None,
            steps=dict(privacy="skipped", formatting="skipped", lint="success",
                       tests="failure", size="success", allocations="success"),
        )
        for key, value in changes.items():
            with self.subTest(key=key):
                run = self.actions.run(commit)
                self.actions.record(run, "macos-latest")[key] = value
                self.refused(run, commit)

    def test_the_image_must_be_recorded_and_match_the_runner_log(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        run = self.actions.run(commit)
        self.github.logs[self.actions.job(run, "macos-latest")["id"]] = log("20261214.1.1")
        self.assertIn("20261214.1.1", self.refused(run, commit))
        for image in (None, dict(os="macos26", version=None, arch="ARM64")):
            with self.subTest(image=image):
                run = self.actions.run(commit)
                self.actions.record(run, "macos-latest")["image"] = image
                self.refused(run, commit)

    def test_the_toolchain_must_be_the_pinned_one_on_every_platform(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        for toolchain in (None, dict(TOOLCHAIN, release="1.98.0"),
                          dict(TOOLCHAIN, commit="d" * 40)):
            with self.subTest(toolchain=toolchain):
                run = self.actions.run(commit)
                self.actions.record(run, "windows-latest")["toolchain"] = toolchain
                self.refused(run, commit)


class UnpinnedTests(SearchCase):
    channel = "stable"

    def test_a_toolchain_channel_that_moves_is_never_reused(self):
        commit = self.repo.merge({"src/lib.rs": "pub fn two() {}\n"})
        self.assertIn("stable", self.refused(self.actions.run(commit), commit))


class DecideCase(SearchCase):
    def decide(self, env):
        for name in ("GITHUB_OUTPUT", "GITHUB_STEP_SUMMARY"):
            Path(env[name]).unlink(missing_ok=True)
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            evidence.decide(env, self.repo.root, self.github)
        outputs = dict(line.split("=", 1) for line in read(env["GITHUB_OUTPUT"]).splitlines())
        found = json.loads(outputs["evidence"]) if outputs.get("evidence") else None
        return found, outputs.get("verified"), read(env["GITHUB_STEP_SUMMARY"]), printed.getvalue()

    def push(self, files=None):
        before = self.repo.git("rev-parse", "HEAD")
        commit = self.repo.merge(files)
        return commit, self.repo.env_for("push", before)

    def full_ci(self, env):
        found, verified, summary, printed = self.decide(env)
        self.assertIsNone(found)
        self.assertEqual(verified, "false")
        self.assertIn("### Full CI", summary)
        return summary, printed


class PushTests(DecideCase):
    def test_the_same_tree_as_the_pull_requests_last_full_run_is_reused(self):
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        _, run = self.actions.pull_request(commit, "full", "full")
        found, verified, summary, _ = self.decide(env)
        self.assertEqual((found["case"], found["run"], found["commit"]), ("A", run["id"], commit))
        self.assertEqual(found["tree"], self.repo.tree(commit))
        self.assertEqual(found["images"], IMAGES)
        self.assertEqual(verified, "false")
        self.assertIn(f"### Same tree as run {run['id']}", summary)
        self.assertIn(f"{SERVER}/{REPOSITORY}/actions/runs/{run['id']}", summary)
        self.assertIn("pull request #60", summary)

    def test_label_and_documentation_runs_of_the_pull_request_are_passed_over(self):
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        [run, *_] = self.actions.pull_request(commit, "full", "label", "docs")
        self.assertEqual(self.decide(env)[0]["run"], run["id"])

    def test_a_newer_failed_run_outweighs_an_older_success(self):
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.pull_request(commit, "full", "failed")
        self.full_ci(env)

    def test_a_run_of_a_tree_that_main_has_since_moved_past_is_not_reused(self):
        other = self.repo.merge({"src/other.rs": "pub fn other() {}\n"})
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.run(other)
        self.actions.pull_request(commit, "full", tree_of=other)
        summary, _ = self.full_ci(env)
        self.assertIn("src/lib.rs", summary)

    def test_a_push_that_changes_anything_under_github_runs_full_ci(self):
        for path in (".github/workflows/ci.yml", ".github/ci/evidence.py"):
            with self.subTest(path=path):
                commit, env = self.push({path: f"{path} changed\n"})
                self.actions.pull_request(commit, "full")
                summary, _ = self.full_ci(env)
                self.assertIn(f"`{path}`", summary)

    def test_a_commit_with_several_pull_requests_is_not_reused(self):
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.pull_request(commit, "full")
        self.github.pulls[commit].append(dict(self.github.pulls[commit][0], number=61))
        self.full_ci(env)

    def test_an_unchanged_tree_reuses_its_parents_own_run(self):
        parent, _ = self.push({"src/lib.rs": "pub fn two() {}\n"})
        run = self.actions.run(parent)
        commit, env = self.push()
        found, _, summary, _ = self.decide(env)
        self.assertEqual((found["case"], found["run"], found["commit"]), ("A", run["id"], parent))
        self.assertIn(f"### Same tree as run {run['id']}", summary)

    def test_any_doubt_runs_full_ci(self):
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.pull_request(commit, "full")
        cases = dict(
            manual=lambda: self.repo.env_for("workflow_dispatch"),
            no_earlier_commit=lambda: self.repo.env_for("push", "0" * 40),
            unknown_earlier_commit=lambda: self.repo.env_for("push", "f" * 40),
            no_event=lambda: self.repo.env_for("push", event=False),
        )
        for name, make in cases.items():
            with self.subTest(case=name):
                self.full_ci(make())

    def test_an_api_error_runs_full_ci_with_a_warning(self):
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.pull_request(commit, "full")
        self.github.broken = True
        summary, printed = self.full_ci(env)
        self.assertIn("502", summary)
        self.assertIn("::warning::", printed)


class NightlyTests(DecideCase):
    def test_a_head_with_its_own_full_run_skips_the_nightly_run(self):
        commit, _ = self.push({"src/lib.rs": "pub fn two() {}\n"})
        run = self.actions.run(commit)
        # The nightly run itself is still running.
        self.github.runs.append(dict(self.github.runs[-1], id=OWN, event="schedule",
                                     status="in_progress", conclusion=None,
                                     created_at="2026-12-15T03:17:00Z"))
        found, verified, summary, _ = self.decide(self.repo.env_for("schedule"))
        self.assertIsNone(found)
        self.assertEqual(verified, "true")
        self.assertIn("### Nightly full run skipped", summary)
        self.assertIn(f"run {run['id']}", summary)

    def test_a_head_whose_newest_run_reused_evidence_gets_a_full_run(self):
        commit, _ = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.pull_request(commit, "full")
        self.actions.run(commit)
        self.actions.run(commit, "light")
        found, verified, summary, _ = self.decide(self.repo.env_for("schedule"))
        self.assertIsNone(found)
        self.assertEqual(verified, "false")
        self.assertIn("### Nightly full run\n", summary)

    def test_pull_request_evidence_is_not_the_heads_own(self):
        commit, _ = self.push({"src/lib.rs": "pub fn two() {}\n"})
        self.actions.pull_request(commit, "full")
        self.assertEqual(self.decide(self.repo.env_for("schedule"))[1], "false")


class DocumentationTests(DecideCase):
    """Case B: documentation-only changes on top of a fully verified commit."""

    DOCS = {"docs/guide.md": "A guide\n"}

    def verified_parent(self):
        parent, _ = self.push({"src/lib.rs": "pub fn two() {}\n"})
        return parent, self.actions.run(parent)

    def test_documentation_on_a_fully_verified_commit_reuses_its_run(self):
        parent, run = self.verified_parent()
        commit, env = self.push(self.DOCS)
        self.actions.pull_request(commit, "docs", "label")
        found, verified, summary, _ = self.decide(env)
        self.assertEqual((found["case"], found["run"], found["commit"]), ("B", run["id"], parent))
        self.assertEqual(found["tree"], self.repo.tree(parent))
        self.assertEqual(verified, "false")
        self.assertIn(f"### Documentation-only change on top of `{parent[:12]}`", summary)
        self.assertIn("not full platform evidence", summary)
        self.assertIn("| Added | `docs/guide.md` |", summary)

    def test_a_commit_that_reused_evidence_is_never_the_base(self):
        parent, run = self.verified_parent()
        middle, _ = self.push(self.DOCS)
        self.actions.run(middle, "light")
        commit, env = self.push({"README.md": "Read me\n"})
        found, _, summary, _ = self.decide(env)
        self.assertEqual((found["case"], found["run"], found["commit"]), ("B", run["id"], parent))
        self.assertIn("`docs/guide.md`", summary)
        self.assertIn("`README.md`", summary)

    def test_a_commit_verified_by_its_pull_request_can_be_the_base(self):
        parent, _ = self.push({"src/lib.rs": "pub fn two() {}\n"})
        [run] = self.actions.pull_request(parent, "full")
        self.actions.run(parent, "light")
        commit, env = self.push(self.DOCS)
        found, _, summary, _ = self.decide(env)
        self.assertEqual((found["case"], found["run"], found["commit"]), ("B", run["id"], parent))
        self.assertIn("pull request #60", summary)

    def test_an_unverified_change_in_between_runs_full_ci(self):
        self.verified_parent()
        middle, _ = self.push({"src/lib.rs": "pub fn three() {}\n"})
        self.actions.run(middle, "failed")
        commit, env = self.push(self.DOCS)
        summary, _ = self.full_ci(env)
        self.assertIn("`src/lib.rs`", summary)

    def test_only_what_the_classifier_calls_documentation_counts(self):
        for path in ("AGENTS.md", "tests/notes.md", ".github/notes.md", "docs/guide.txt"):
            with self.subTest(path=path):
                self.verified_parent()
                commit, env = self.push({path: f"{path} changed\n"})
                summary, _ = self.full_ci(env)
                self.assertIn(f"`{path}`", summary)

    def test_the_search_stops_after_a_bounded_number_of_commits(self):
        self.verified_parent()
        for index in range(3):
            middle, _ = self.push({f"docs/{index}.md": "Notes\n"})
            self.actions.run(middle, "light")
        commit, env = self.push(self.DOCS)
        with patch.object(evidence, "DEPTH", 3):
            summary, _ = self.full_ci(env)
        self.assertIn("None of the 3 commits", summary)

    def test_documentation_only_reuse_can_be_switched_off(self):
        self.verified_parent()
        commit, env = self.push(self.DOCS)
        with patch.object(evidence, "DOCUMENTATION_ONLY", False):
            summary, _ = self.full_ci(env)
        self.assertIn("switched off", summary)


class RerunTests(DecideCase):
    """Re-running failed jobs starts an attempt that carries the passed jobs over."""

    def shortage(self):
        """macOS cancelled twice for want of a runner, then re-run alone and passed."""
        commit, env = self.push({"src/lib.rs": "pub fn two() {}\n"})
        [run] = self.actions.pull_request(commit, "full")
        self.actions.cancel(run, "macos-latest")
        self.actions.rerun(run, "macos-latest", "cancelled")
        self.actions.rerun(run, "macos-latest")
        return commit, env, run

    def test_jobs_carried_over_from_an_earlier_attempt_are_evidence(self):
        commit, env, run = self.shortage()
        latest = {platform: self.actions.job(run, platform) for platform in PLATFORMS}
        first = self.actions.job(run, "ubuntu-latest", 1)
        # As the API reports it: every latest job is in attempt 3, and the
        # carried-over ones have new ids but their first execution's runner.
        self.assertEqual({found["run_attempt"] for found in latest.values()}, {3})
        self.assertNotEqual(latest["ubuntu-latest"]["id"], first["id"])
        self.assertEqual(latest["ubuntu-latest"]["runner_id"], first["runner_id"])
        self.assertEqual([self.actions.record(run, platform)["run_attempt"]
                          for platform in PLATFORMS], [1, 3, 1])
        found, _, summary, _ = self.decide(env)
        self.assertEqual((found["case"], found["run"], found["attempt"], found["commit"]),
                         ("A", run["id"], 3, commit))
        self.assertEqual(found["images"], IMAGES)
        self.assertIn(f"### Same tree as run {run['id']}", summary)

    def test_a_job_that_ran_again_must_record_the_attempt_it_ran_in(self):
        commit, _, run = self.shortage()
        self.actions.rerun(run, "ubuntu-latest")
        self.assertEqual(self.search().verify(run, commit).attempt, 4)
        self.actions.record(run, "ubuntu-latest")["run_attempt"] = 1
        reason = self.refused(run, commit)
        self.assertIn("`check (ubuntu-latest)`", reason)
        self.assertIn("attempt 1 ran it on `GitHub Actions", reason)

    def test_the_earlier_attempt_must_show_the_same_execution(self):
        changes = dict(runner_id=7, runner_name="GitHub Actions 7",
                       started_at="2026-12-14T09:00:00Z", completed_at="2026-12-14T09:03:00Z",
                       conclusion="failure", status="in_progress")
        for key, value in changes.items():
            with self.subTest(key=key):
                commit, _, run = self.shortage()
                self.actions.job(run, "windows-latest", 1)[key] = value
                self.assertIn("`check (windows-latest)`: ", self.refused(run, commit))

    def test_an_execution_without_a_runner_or_times_never_matches(self):
        for key in ("runner_id", "runner_name", "started_at", "completed_at"):
            with self.subTest(key=key):
                commit, _, run = self.shortage()
                for attempt in (1, 2, 3):
                    self.actions.job(run, "windows-latest", attempt)[key] = None
                self.refused(run, commit)

    def test_the_earlier_attempt_must_list_one_job_of_that_name(self):
        for change in ("missing", "renamed", "twice"):
            with self.subTest(change=change):
                commit, _, run = self.shortage()
                jobs = self.github.attempts[run["id"]][1]
                earlier = self.actions.job(run, "ubuntu-latest", 1)
                if change == "missing":
                    jobs.remove(earlier)
                elif change == "renamed":
                    earlier["name"] = "check (ubuntu-24.04)"
                else:
                    jobs.append(dict(earlier))
                self.assertIn("attempt 1 lists", self.refused(run, commit))

    def test_a_record_attempt_that_is_not_one_the_job_went_through_is_refused(self):
        for attempt in (4, 0, -1, None, "1", True, 1.0):
            with self.subTest(attempt=attempt):
                commit, _, run = self.shortage()
                self.actions.record(run, "ubuntu-latest")["run_attempt"] = attempt
                reason = self.refused(run, commit)
                self.assertIn(f"run_attempt `{attempt}`", reason)

    def test_an_attempt_the_api_cannot_list_runs_full_ci(self):
        _, env, run = self.shortage()
        del self.github.attempts[run["id"]][1]
        summary, printed = self.full_ci(env)
        self.assertIn(f"actions/runs/{run['id']}/attempts/1/jobs", summary)
        self.assertIn("::warning::", printed)


class CompareTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.evidence = dict(
            case="A", run=123, attempt=1, url=f"{SERVER}/{REPOSITORY}/actions/runs/123",
            commit="a" * 40, tree="b" * 40, source="pull request #60", images=IMAGES,
        )

    def compare(self, platform="macos-latest", evidence_text=None, **image):
        env = dict(
            MATRIX_OS=platform, GITHUB_OUTPUT=str(self.root / "output"),
            GITHUB_STEP_SUMMARY=str(self.root / "summary"),
            EVIDENCE=json.dumps(self.evidence) if evidence_text is None else evidence_text,
            ImageOS=IMAGES[platform]["os"], ImageVersion=IMAGES[platform]["version"],
            RUNNER_ARCH=IMAGES[platform]["arch"],
        )
        for key, value in image.items():
            if value is None:
                env.pop(key)
            else:
                env[key] = value
        for name in ("GITHUB_OUTPUT", "GITHUB_STEP_SUMMARY"):
            Path(env[name]).unlink(missing_ok=True)
        printed = io.StringIO()
        with contextlib.redirect_stdout(printed):
            evidence.compare(env)
        return read(env["GITHUB_OUTPUT"]), read(env["GITHUB_STEP_SUMMARY"]), printed.getvalue()

    def test_a_matching_image_reuses_the_evidence(self):
        for platform in PLATFORMS:
            with self.subTest(platform=platform):
                output, summary, printed = self.compare(platform)
                self.assertEqual(output, "reused=true\n")
                self.assertIn(f"check ({platform})", summary)
                self.assertIn(self.evidence["url"], summary)
                self.assertIn(IMAGES[platform]["version"], summary)
                self.assertIn("built and tested nothing", summary)
                self.assertIn("::notice title=Reused platform evidence::", printed)

    def test_any_difference_in_the_image_runs_in_full(self):
        for change in (dict(ImageVersion="20261214.1.1"), dict(ImageOS="macos15"),
                       dict(RUNNER_ARCH="X64"), dict(ImageVersion=None), dict(ImageOS="")):
            with self.subTest(change=change):
                output, summary, printed = self.compare(**change)
                self.assertEqual(output, "reused=false\n")
                self.assertIn("runs in full", summary)
                self.assertIn(IMAGES["macos-latest"]["version"], summary)
                self.assertNotIn("::notice", printed)

    def test_documentation_on_top_is_never_called_evidence_for_this_tree(self):
        self.evidence.update(case="B")
        output, summary, printed = self.compare("windows-latest")
        self.assertEqual(output, "reused=true\n")
        self.assertIn("documentation", summary)
        self.assertIn("not full platform evidence for this commit's own tree", summary)
        self.assertIn("documentation", printed)

    def test_unreadable_evidence_runs_in_full(self):
        for text in ("", "{", json.dumps(dict(images={}))):
            with self.subTest(text=text):
                output, summary, _ = self.compare(evidence_text=text)
                self.assertEqual(output, "reused=false\n")
                self.assertIn("runs in full", summary)


class RecordTests(unittest.TestCase):
    VERSION = (
        "rustc 1.98.1 (cccccccc 2026-11-26)\nbinary: rustc\ncommit-hash: " + "c" * 40
        + "\ncommit-date: 2026-11-26\nhost: x86_64-unknown-linux-gnu\nrelease: 1.98.1\n"
        "LLVM version: 21.1.0\n"
    )

    def setUp(self):
        self.repo = Repository(self)
        self.env = dict(
            RUNNER_TEMP=str(self.repo.home), GITHUB_EVENT_NAME="push",
            GITHUB_EVENT_PATH=str(self.repo.home / "event.json"),
            GITHUB_SHA=self.repo.first, GITHUB_RUN_ID=str(OWN), GITHUB_RUN_ATTEMPT="1",
            MATRIX_OS="ubuntu-latest", STEPS="{}", ImageOS="ubuntu26",
            ImageVersion="20261129.15.1", RUNNER_ARCH="X64",
        )
        (self.repo.home / "event.json").write_text("{}")

    def record(self, run):
        with contextlib.redirect_stdout(io.StringIO()):
            gate.record(self.env, cwd=self.repo.root, run=run)
        return json.loads((self.repo.home / "measurements" / gate.RECORD).read_text())

    def test_a_full_run_records_its_tree_image_and_toolchain(self):
        calls = []

        def run(arguments, **options):
            calls.append((arguments, options.get("cwd")))
            return subprocess.CompletedProcess(arguments, 0, stdout=self.VERSION, stderr="")

        record = self.record(run)
        self.assertEqual(record["tree"], self.repo.tree("HEAD"))
        self.assertEqual(record["workflow"], self.repo.git("rev-parse", "HEAD:.github"))
        self.assertEqual(record["image"], IMAGES["ubuntu-latest"])
        self.assertEqual(record["toolchain"], TOOLCHAIN)
        self.assertEqual(calls, [(["rustc", "-vV"], self.repo.root)])

    def test_an_unknown_toolchain_or_image_is_recorded_as_unknown(self):
        def run(arguments, **options):
            raise subprocess.CalledProcessError(1, arguments)

        del self.env["ImageVersion"]
        record = self.record(run)
        self.assertIsNone(record["toolchain"])
        self.assertEqual(record["image"], dict(os="ubuntu26", version=None, arch="X64"))


class ClientTests(unittest.TestCase):
    def test_a_log_is_read_only_as_far_as_its_header(self):
        requests = []

        class Response(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

        def urlopen(request, timeout):
            requests.append(request)
            return Response(b"x" * (gate.LIMIT * 2))

        github = gate.GitHub(dict(GITHUB_REPOSITORY="example/axio", GH_TOKEN="synthetic"))
        with patch("gate.urllib.request.urlopen", urlopen):
            self.assertEqual(github.head("actions/jobs/1/logs", 100), b"x" * 100)
        self.assertEqual(requests[0].unredirected_hdrs, {"Authorization": "Bearer synthetic"})
        self.assertNotIn("Authorization", requests[0].headers)


def block(text, key, indent):
    """The lines under `key:` at `indent` spaces, up to the next key at that indent."""
    match = re.search(rf"^{' ' * indent}{re.escape(key)}:.*\n((?:(?:{' ' * indent} .*)?\n)*)",
                      text, re.M)
    return match.group(1) if match else None


class WorkflowTests(unittest.TestCase):
    REUSED = "steps.reuse.outputs.reused != 'true'"

    def setUp(self):
        self.workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        self.jobs = block(self.workflow, "jobs", 0)

    def test_every_check_step_is_required_or_may_be_skipped(self):
        self.assertEqual(set(check_steps()), {
            *evidence.REQUIRED, *evidence.LINUX_REQUIRED, *evidence.MAY_SKIP})

    def test_reused_evidence_skips_every_build_step(self):
        steps = check_steps()
        for name in (*evidence.REQUIRED, "Check formatting"):
            with self.subTest(step=name):
                self.assertTrue(self.REUSED in steps[name]
                                or "steps.tests.outcome == 'success'" in steps[name], steps[name])
        # Privacy and the CI scripts' tests still run on Linux.
        self.assertNotIn("reuse", steps["Check repository privacy"])
        self.assertEqual(steps[evidence.REUSE_STEP], "env.EVIDENCE != ''")
        check = block(self.jobs, "check", 2)
        self.assertIn("EVIDENCE: ${{ needs.classify.outputs.evidence }}", check)
        step = check.split(f"name: {evidence.REUSE_STEP}")[1].split("\n      - ")[0]
        self.assertIn("run: python -B .github/ci/evidence.py compare", step)
        self.assertIn("MATRIX_OS: ${{ matrix.os }}", step)
        self.assertRegex(check, rf"id: reuse\n\s+if: env.EVIDENCE != ''")

    def test_pushes_and_nightly_runs_look_for_evidence_with_read_only_access(self):
        classify = block(self.jobs, "classify", 2)
        condition = re.search(r"if: >-\n((?:      .*\n)+)", classify).group(1)
        self.assertIn("github.event_name == 'push'", condition)
        self.assertIn("github.event_name == 'schedule'", condition)
        permissions = re.sub(r"#.*", "", block(classify, "permissions", 4))
        self.assertEqual(sorted(permissions.split()), sorted(
            ["contents:", "read", "actions:", "read", "pull-requests:", "read"]))
        self.assertIn("fetch-depth: ${{ github.event_name == 'pull_request' && 2 || 0 }}",
                      classify)
        step = classify.split("name: Look for full platform evidence")[1]
        self.assertIn("if: github.event_name != 'pull_request'", step)
        self.assertIn("GH_TOKEN: ${{ github.token }}", step)
        self.assertIn("run: python3 -B .github/ci/evidence.py decide", step)
        outputs = block(classify, "outputs", 4)
        self.assertIn("evidence: ${{ steps.evidence.outputs.evidence }}", outputs)
        self.assertIn("verified: ${{ steps.evidence.outputs.verified }}", outputs)
        changes_step = classify.split("name: Classify changed files")[1].split("- name:")[0]
        self.assertIn("if: github.event_name == 'pull_request'", changes_step)

    def test_a_nightly_run_verifies_mains_head_in_its_own_group(self):
        triggers = block(self.workflow, "on", 0)
        self.assertRegex(block(triggers, "schedule", 2), r"- cron: '\d+ \d+ \* \* \*'")
        concurrency = block(self.workflow, "concurrency", 0)
        self.assertIn("|| github.event_name == 'schedule' && 'nightly'", concurrency)
        check = block(self.jobs, "check", 2)
        condition = re.search(r"if: >-\n((?:      .*\n)+)", check).group(1)
        self.assertIn("needs.classify.outputs.verified != 'true'", condition)


if __name__ == "__main__":
    unittest.main()
