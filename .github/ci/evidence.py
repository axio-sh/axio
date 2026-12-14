"""Decide when a run on main can reuse full platform evidence.

Full platform evidence is a run of this repository's `ci.yml` whose three
`check (…)` jobs ran in full, each on its own platform's standard
GitHub-hosted runner, and passed every step. It holds only for the Git
tree those jobs checked out, which for a pull request is its merge
commit's, on the runner images and Rust toolchain they recorded.
Documentation-only checks, approval-label rejudgements and runs that
reused evidence never count.

`decide` runs in the classify job. On a push to main it looks for full
platform evidence of the pushed tree, or of the nearest earlier commit
on main when every file changed since is documentation. On a nightly run
it checks whether main's head has a full run of its own. `compare` runs first in
each check job and reuses the evidence only when that job's runner image
is the one the evidence recorded. Any doubt or error runs full CI.

Job and step conclusions come from the Actions API, and image versions
from the header that each runner writes to its log before any step
runs. The `gate-<os>` record that each full job saves supplies the tree,
image and toolchain, and each is checked against those sources.

Re-running failed jobs starts a new attempt that lists each job that
passed again, under a new id and the new attempt's number. A record
saved in an earlier attempt counts only when that attempt lists the same
execution: the same runner, start and end, and a pass.
"""

import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from typing import NamedTuple

import gate
from changes import LISTED, ROOT, STATUS, append, cell, git, needs_full_ci, parse

WORKFLOW = ".github/workflows/ci.yml"
PLATFORMS = ("ubuntu-latest", "macos-latest", "windows-latest")
HOSTED = "GitHub Actions"
REUSE_STEP = "Compare with platform evidence"
# Steps that every full check job must pass, and the ones only Linux runs.
REQUIRED = (
    "Lint", "Test and check for leftover temporary files", "Record executable sizes",
    "Count allocations", "Judge size and allocations", "Record results for approval labels",
    "Upload results for approval labels",
)
LINUX_REQUIRED = ("Check repository privacy", "Check formatting")
# Steps that a full check job skips.
MAY_SKIP = (REUSE_STEP, "Report a documentation-only change", "Measure offline baselines")
# Lets a push whose changes since a fully verified commit are all
# documentation reuse that commit's evidence. False rebuilds such pushes.
DOCUMENTATION_ONLY = True
# Events whose runs check out a commit on main itself.
MAIN_EVENTS = ("push", "schedule", "workflow_dispatch")
# How far back on main to look for an equivalent tree, and how many runs
# of one commit to look through for the newest full one.
DEPTH = 10
RUNS = 20
# The runner writes its image into the first lines of a job's log.
LOG_BYTES = 64 * 1024
HEADER_LINES = 100
STAMP = re.compile(r"^\d{4}-\d\d-\d\dT[\d:.]+Z ")
RELEASE = re.compile(r"\d+\.\d+\.\d+")
IMAGE = ("os", "version", "arch")
# What ties a job that a later attempt carried over to the execution it
# copies. A hosted runner runs one job, and a carried-over job keeps these
# but gets a new id.
EXECUTION = ("runner_id", "runner_name", "started_at", "completed_at")


class NoEvidence(Exception):
    """Why a commit's tree has no usable full platform evidence."""


class Evidence(NamedTuple):
    run: int
    attempt: int
    url: str
    commit: str
    tree: str
    source: str
    images: dict


def image_from_log(data):
    """The runner image version from a job log's header, written before any step runs."""
    text = data.decode("utf-8", "replace").lstrip("﻿")
    inside = False
    for line in text.splitlines()[:HEADER_LINES]:
        line = STAMP.sub("", line, count=1)
        if line.startswith("##[group]Run "):
            return None
        if line == "##[group]Runner Image":
            inside = True
        elif inside and line == "##[endgroup]":
            return None
        elif inside and line.startswith("Version: "):
            return line.removeprefix("Version: ").strip() or None
    return None


def job_problems(job, platform):
    """Why a check job is not full platform evidence for its platform."""
    name = f"`{job.get('name')}`"
    found = []
    if (job.get("status"), job.get("conclusion")) != ("completed", "success"):
        found.append(f"{name} ended {job.get('conclusion') or job.get('status')}.")
    if job.get("labels") != [platform]:
        found.append(f"{name} ran on {job.get('labels')}, not on its own platform.")
    if not job.get("runner_name"):
        found.append(f"{name} never got a runner.")
    elif job.get("runner_group_name") != HOSTED:
        found.append(f"{name} ran outside the standard GitHub-hosted runners.")
    linux = platform == "ubuntu-latest"
    required = (*REQUIRED, *(LINUX_REQUIRED if linux else ()))
    optional = (*MAY_SKIP, *(() if linux else LINUX_REQUIRED))
    steps = {step.get("name"): step.get("conclusion") for step in job.get("steps") or []}
    for step in required:
        if steps.get(step) != "success":
            found.append(f"{name} did not pass {step}: {steps.get(step) or 'missing'}.")
    for step, conclusion in steps.items():
        if step in required or conclusion == "success":
            continue
        if not (step in optional and conclusion == "skipped"):
            found.append(f"{name} has the step {step}: {conclusion}.")
    return found


def record_problems(record, run, platform, tree, workflow, release):
    """Why a saved `gate-<os>` record cannot stand behind full platform evidence."""
    expected = dict(
        version=gate.VERSION, os=platform, event=run["event"], run_id=run["id"],
        tree=tree, workflow=workflow,
    )
    found = [
        f"the record has {key} `{record.get(key)}`, not `{value}`"
        for key, value in expected.items() if record.get(key) != value
    ]
    steps = record.get("steps") or {}
    for step, title in gate.CORRECTNESS.items():
        if step in gate.LINUX_ONLY and platform != "ubuntu-latest":
            continue
        if steps.get(step) != "success":
            found.append(f"it records {title} as {steps.get(step)}")
    for name in gate.GATES:
        if steps.get(name) != "success" or record.get(name) is None:
            found.append(f"its {name} measurement did not complete")
    image = record.get("image")
    if not isinstance(image, dict) or not all(
            isinstance(image.get(key), str) and image.get(key) for key in IMAGE):
        found.append("it does not record the runner image")
    toolchain = record.get("toolchain")
    if not isinstance(toolchain, dict) or toolchain.get("release") != release \
            or not toolchain.get("commit"):
        found.append(f"it does not record Rust {release}, which the tree pins")
    return found


def under_github(path):
    return path.lower().startswith(".github/")


class Search:
    """Finds full platform evidence for commits on main, through the API."""

    def __init__(self, env, github, cwd=ROOT):
        self.github, self.cwd = github, cwd
        self.repository = env["GITHUB_REPOSITORY"]
        self.server = env.get("GITHUB_SERVER_URL", "https://github.com")
        self.own_run = int(env["GITHUB_RUN_ID"])
        self.workflow = github.get(f"actions/runs/{self.own_run}")["workflow_id"]
        self.cached = {}

    def git(self, *args):
        return git(self.cwd, *args).decode().strip()

    def tree(self, commit):
        return self.git("rev-parse", "--verify", f"{commit}^{{tree}}")

    def diff(self, old, new):
        """Every file that differs between two commits. A rename is a deletion and an addition."""
        return parse(git(self.cwd, "diff-tree", "-r", "-z", "--no-renames", old, new))

    def url(self, run_id):
        return f"{self.server}/{self.repository}/actions/runs/{run_id}"

    def pin(self, commit):
        """The exact Rust release the tree pins. A moving channel has no fixed toolchain."""
        try:
            text = self.git("show", f"{commit}:rust-toolchain.toml")
        except subprocess.CalledProcessError:
            raise NoEvidence(f"`{commit[:12]}` has no `rust-toolchain.toml`.") from None
        channel = tomllib.loads(text).get("toolchain", {}).get("channel")
        if not isinstance(channel, str) or not RELEASE.fullmatch(channel):
            raise NoEvidence(
                f"`rust-toolchain.toml` pins the channel `{channel}`, not an exact release, so "
                "the toolchain can change between runs."
            )
        return channel

    def jobs(self, run, attempt=None):
        """The latest job of each name, or every job that one attempt lists."""
        key = run["id"], attempt
        if key not in self.cached:
            path = f"actions/runs/{run['id']}"
            if attempt is None:
                found = self.github.get(f"{path}/jobs", filter="latest", per_page=100)
            else:
                found = self.github.get(f"{path}/attempts/{attempt}/jobs", per_page=100)
            self.cached[key] = found["jobs"]
        return self.cached[key]

    def attempt_problems(self, run, job, record):
        """Why the record is not from the execution that the latest attempt lists as `job`."""
        attempt, latest = record.get("run_attempt"), job.get("run_attempt")
        if type(attempt) is not int or type(latest) is not int or not 1 <= attempt <= latest:
            return [f"the record has run_attempt `{attempt}`, not an attempt from 1 to the "
                    f"job's `{latest}`"]
        if attempt == latest:
            return []
        name = job.get("name")
        earlier = [found for found in self.jobs(run, attempt) if found.get("name") == name]
        if len(earlier) != 1:
            return [f"attempt {attempt} lists {len(earlier)} jobs named `{name}`, not one"]
        [earlier] = earlier
        if (earlier.get("status"), earlier.get("conclusion")) != ("completed", "success"):
            return [f"in attempt {attempt}, which the record names, it ended "
                    f"{earlier.get('conclusion') or earlier.get('status')}"]
        if not all(job.get(key) for key in EXECUTION) \
                or any(earlier.get(key) != job.get(key) for key in EXECUTION):
            return [f"attempt {attempt} ran it on `{earlier.get('runner_name')}` from "
                    f"{earlier.get('started_at')}, but attempt {latest} lists a run on "
                    f"`{job.get('runner_name')}` from {job.get('started_at')}, so it did not "
                    "carry that run over"]
        return []

    def native(self, run):
        """Whether each check job of the run was meant for its own platform."""
        checks = {job.get("name"): job for job in self.jobs(run)}
        return all(checks.get(f"check ({platform})", {}).get("labels") == [platform]
                   for platform in PLATFORMS)

    def newest(self, runs, what):
        """The newest run whose check jobs were meant for their own platforms."""
        runs = sorted(runs, key=lambda run: (run["created_at"], run["id"]), reverse=True)
        for run in runs[:RUNS]:
            if self.native(run):
                return run
        raise NoEvidence(f"{what} has no run whose check jobs ran on their own platforms.")

    def record(self, run, platform, artifacts):
        found = [artifact for artifact in artifacts
                 if artifact.get("name") == f"gate-{platform}" and not artifact.get("expired")]
        if len(found) != 1 or (found[0].get("workflow_run") or {}).get("id") != run["id"]:
            raise NoEvidence(f"Run {run['id']} has no single unexpired `gate-{platform}` "
                             "artifact of its own.")
        return gate.read_artifact(self.github, found[0])

    def verify(self, run, commit, source=""):
        """Full platform evidence from `run` for `commit`'s tree, or NoEvidence."""
        label = f"Run {run['id']}"
        tree = self.tree(commit)
        if (run.get("path") != WORKFLOW or run.get("workflow_id") != self.workflow
                or (run.get("repository") or {}).get("full_name") != self.repository):
            raise NoEvidence(f"{label} is not a run of this repository's `{WORKFLOW}`.")
        if (run.get("status"), run.get("conclusion")) != ("completed", "success"):
            raise NoEvidence(f"{label} ended {run.get('conclusion') or run.get('status')}.")
        checks = {job.get("name"): job for job in self.jobs(run)
                  if str(job.get("name")).startswith("check")}
        if sorted(checks) != sorted(f"check ({platform})" for platform in PLATFORMS):
            raise NoEvidence(f"{label} has the check jobs {sorted(checks)}, not one per platform.")
        problems = [problem for platform in PLATFORMS
                    for problem in job_problems(checks[f"check ({platform})"], platform)]
        if problems:
            raise NoEvidence(f"{label} is not full platform evidence. " + " ".join(problems[:3]))
        release, workflow = self.pin(commit), self.git("rev-parse", f"{commit}:.github")
        artifacts = self.github.get(f"actions/runs/{run['id']}/artifacts", per_page=100)
        records = {}
        for platform in PLATFORMS:
            job = checks[f"check ({platform})"]
            record = self.record(run, platform, artifacts["artifacts"])
            found = record_problems(record, run, platform, tree, workflow, release)
            found += self.attempt_problems(run, job, record)
            logged = image_from_log(self.github.head(f"actions/jobs/{job['id']}/logs", LOG_BYTES))
            recorded = (record.get("image") or {}).get("version")
            if logged is None or logged != recorded:
                found.append(f"its runner's log shows the image version `{logged}`, but the "
                             f"record says `{recorded}`")
            if found:
                raise NoEvidence(f"{label}, `check ({platform})`: " + "; ".join(found) + ".")
            records[platform] = record
        if len({record["toolchain"]["commit"] for record in records.values()}) != 1:
            raise NoEvidence(f"{label} built with a different Rust compiler on each platform.")
        tested = {record.get("tested") for record in records.values()}
        if len(tested) != 1:
            raise NoEvidence(f"{label} tested a different commit on each platform.")
        [tested] = tested
        reported = self.github.get(f"git/commits/{tested}")
        if reported["tree"]["sha"] != tree:
            raise NoEvidence(f"GitHub reports the tree `{reported['tree']['sha'][:12]}` for the "
                             f"commit {label.lower()} tested, not `{tree[:12]}`.")
        parents = [parent["sha"] for parent in reported.get("parents", [])]
        if run["event"] == "pull_request":
            belongs = len(parents) == 2 and parents[1] == run["head_sha"]
        else:
            belongs = tested == run["head_sha"]
        if not belongs:
            raise NoEvidence(f"{label} tested `{tested[:12]}`, which is not the commit it ran for.")
        return Evidence(run["id"], run.get("run_attempt", 1), self.url(run["id"]), commit, tree,
                        source, {platform: records[platform]["image"] for platform in PLATFORMS})

    def own(self, commit):
        """Evidence from the newest run on main that checked out `commit` itself."""
        runs = self.github.get(f"actions/workflows/{self.workflow}/runs", head_sha=commit,
                               branch="main", per_page=100)["workflow_runs"]
        runs = [run for run in runs if run["event"] in MAIN_EVENTS and run["id"] != self.own_run]
        run = self.newest(runs, f"`{commit[:12]}` on `main`")
        return self.verify(run, commit, f"`{commit[:12]}` on `main`")

    def pull(self, commit, change):
        """Evidence from the last full run of the one pull request that merged as `commit`."""
        pulls = [pull for pull in self.github.get(f"commits/{commit}/pulls", per_page=100)
                 if pull.get("merge_commit_sha") == commit and pull.get("merged_at")
                 and (pull.get("base") or {}).get("ref") == "main"]
        if len(pulls) != 1:
            raise NoEvidence(f"`{commit[:12]}` is the merge commit of {len(pulls)} pull requests, "
                             "not exactly one.")
        number = pulls[0]["number"]
        workflow = [item.path for item in change if under_github(item.path)]
        if workflow:
            raise NoEvidence(f"Pull request #{number} changes `{workflow[0]}`, so its own runs "
                             "cannot vouch for it.")
        runs = self.github.get(f"actions/workflows/{self.workflow}/runs",
                               head_sha=pulls[0]["head"]["sha"], event="pull_request",
                               per_page=100)["workflow_runs"]
        run = self.newest(runs, f"Pull request #{number}")
        return self.verify(run, commit, f"pull request #{number}")

    def evidence_for(self, commit):
        """Evidence for `commit`'s tree from its own run on main or from its pull request."""
        try:
            return self.own(commit)
        except NoEvidence as error:
            reason = str(error)
        try:
            return self.pull(commit, self.diff(f"{commit}^", commit))
        except NoEvidence as error:
            raise NoEvidence(f"{reason} {error}") from None


def push_case(search, before, head):
    """The case, the evidence and the files it does not cover, or NoEvidence with every reason."""
    pushed = search.diff(before, head)
    workflow = [change.path for change in pushed if under_github(change.path)]
    if workflow:
        raise NoEvidence(
            f"The push changes `{workflow[0]}`, under `.github/`. Runs from before it cannot "
            "vouch for the workflow or the scripts that judge evidence."
        )
    reasons = []
    try:
        return "A", search.pull(head, pushed), []
    except NoEvidence as error:
        reasons.append(f"Its pull request: {error}")
    ancestors = search.git("rev-list", "--first-parent", f"--max-count={DEPTH + 1}", head)
    ancestors = ancestors.split()[1:]
    for commit in ancestors:
        changes = search.diff(commit, head)
        refused = needs_full_ci(changes) if changes else None
        if changes and not DOCUMENTATION_ONLY:
            reasons.append(f"Since `{commit[:12]}` on `main`, `{changes[0].path}` changed, and "
                           "reuse for documentation-only changes is switched off.")
            break
        if refused:
            reasons.append(f"Since `{commit[:12]}` on `main`: {refused}")
            break
        try:
            return ("B" if changes else "A"), search.evidence_for(commit), changes
        except NoEvidence as error:
            reasons.append(f"`{commit[:12]}`: {error}")
    else:
        reasons.append(f"None of the {len(ancestors)} commits before it on `main` has "
                       "evidence for an equivalent tree.")
    raise NoEvidence("\n".join(f"- {reason}" for reason in reasons))


def images(found):
    lines = ["| Platform | Image | Version | Architecture |", "| --- | --- | --- | --- |"]
    lines += [f"| `{platform}` | `{image['os']}` | `{image['version']}` | `{image['arch']}` |"
              for platform, image in found.images.items()]
    return "\n".join(lines)


def reuse_summary(case, found, head, changes):
    linked = f"[run {found.run}, attempt {found.attempt}]({found.url})"
    if case == "B":
        base = f"`{found.commit[:12]}`"
        lines = [f"| {STATUS[change.status]} | {cell(change.path)} |"
                 for change in changes[:LISTED]]
        if len(changes) > LISTED:
            lines.append(f"| … | {len(changes) - LISTED} more |")
        return (
            f"### Documentation-only change on top of {base}\n\n"
            f"Every file that changed from {base} to `{head[:12]}` is documentation, so both "
            f"build and run the same code. {linked} passed every step of all three "
            f"`check (…)` jobs for {base}'s tree, each on its own platform's GitHub-hosted "
            f"runner, for {found.source}. The push changed nothing under `.github/`.\n\n"
            f"This run reuses that evidence. It is not full platform evidence for "
            f"`{head[:12]}`'s own tree, and a later push compares with {base}, not with this "
            "commit. Each `check (…)` job compares its runner image with the one that run "
            "recorded. Where they match, it builds and tests nothing, and Linux still checks "
            "privacy and the CI scripts. Where they differ, it runs in full. A nightly run "
            "verifies `main`'s head in full unless the head has a full run of its own.\n\n"
            f"Changed files since {base}:\n\n| Change | File |\n| --- | --- |\n"
            + "\n".join(lines) + f"\n\n{images(found)}\n"
        )
    return (
        f"### Same tree as run {found.run}\n\n"
        f"`{head[:12]}` has the tree `{found.tree[:12]}`, byte for byte the tree that {linked} "
        f"checked out for {found.source}. That run passed every step of all three `check (…)` "
        "jobs, each on its own platform's GitHub-hosted runner. The push changed nothing "
        "under `.github/`.\n\n"
        "Each `check (…)` job compares its runner image with the one that run recorded. Where "
        "they match, it builds and tests nothing, and Linux still checks privacy and the CI "
        "scripts. Where they differ, it runs in full. A nightly run verifies `main`'s head in "
        "full unless the head has a full run of its own.\n\n"
        f"{images(found)}\n"
    )


def decide(env, cwd=ROOT, github=None):
    """Tell the check jobs whether they may reuse evidence. Never fails."""
    event, head = env.get("GITHUB_EVENT_NAME"), env.get("GITHUB_SHA", "")
    found, verified = None, False
    try:
        if event not in ("push", "schedule"):
            raise NoEvidence("Only a push to `main` or a nightly run looks for evidence.")
        search = Search(env, github or gate.GitHub(env), cwd)
        if event == "schedule":
            try:
                own = search.own(head)
            except NoEvidence as error:
                summary = (
                    f"### Nightly full run\n\n`main`'s head `{head[:12]}` has no full run of "
                    f"its own. {error} Every `check (…)` job runs in full, so `main` is "
                    "verified at least once a day.\n"
                )
            else:
                verified = True
                summary = (
                    f"### Nightly full run skipped\n\n`main`'s head `{head[:12]}` already has "
                    f"full platform evidence of its own from [run {own.run}]({own.url}), so "
                    "nothing was built.\n"
                )
        else:
            payload = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
            before = payload.get("before") or ""
            if not before.strip("0"):
                raise NoEvidence("The push has no earlier commit to compare with.")
            case, evidence, changes = push_case(search, before, head)
            found = dict(case=case, head=head, **evidence._asdict())
            summary = reuse_summary(case, evidence, head, changes)
    except NoEvidence as error:
        summary = f"### Full CI\n\n{error}\n\nEvery `check (…)` job runs in full.\n"
    except Exception as error:
        reason = f"Could not look for full platform evidence: {error}"
        print(f"::warning::{reason}")
        summary = f"### Full CI\n\n{reason}\n\nEvery `check (…)` job runs in full.\n"
    print(summary)
    append(env, "GITHUB_STEP_SUMMARY", summary)
    append(env, "GITHUB_OUTPUT", f"evidence={json.dumps(found) if found else ''}\n"
                                 f"verified={'true' if verified else 'false'}\n")


def describe(image):
    return f"`{image.get('os')}` `{image.get('version')}` on `{image.get('arch')}`"


def compare(env):
    """Reuse the evidence only on the runner image it recorded. Never fails."""
    platform = env.get("MATRIX_OS", "")
    here = {key: env.get(name) for key, name in zip(IMAGE, ("ImageOS", "ImageVersion",
                                                             "RUNNER_ARCH"))}
    heading = f"check ({platform})"
    try:
        found = json.loads(env.get("EVIDENCE", ""))
        recorded = found["images"][platform]
        linked = f"[run {found['run']}]({found['url']})"
        same = all(here[key] and here[key] == recorded.get(key) for key in IMAGE)
    except (ValueError, KeyError, TypeError, AttributeError) as error:
        same = False
        summary = (f"### Full check · {heading}\n\nThe classify job's evidence could not be "
                   f"read ({error!r}), so this job runs in full.\n")
    else:
        if same:
            linux = (" Linux still checks repository privacy and runs the CI scripts' tests."
                     if platform == "ubuntu-latest" else "")
            if found.get("case") == "B":
                why = (f"for `{found['commit'][:12]}`, and every file changed since is "
                       "documentation. This is not full platform evidence for this commit's "
                       "own tree.")
            else:
                why = f"for the tree `{found['tree'][:12]}`, which this commit has too."
            summary = (
                f"### Reused platform evidence · {heading}\n\n"
                f"This runner's image is {describe(here)}, the image {linked} recorded for "
                f"this platform, so this job built and tested nothing.{linux} That run passed "
                f"every step of `{heading}` {why} The classify job's summary says why the "
                "evidence applies.\n"
            )
        else:
            summary = (
                f"### Full check · {heading}\n\nThis runner's image is {describe(here)}, but "
                f"{linked} recorded {describe(recorded)}, so this job runs in full.\n"
            )
    print(summary)
    append(env, "GITHUB_STEP_SUMMARY", summary)
    append(env, "GITHUB_OUTPUT", f"reused={'true' if same else 'false'}\n")
    if same:
        what = (f"`{found['commit'][:12]}`, and this commit adds only documentation to it,"
                if found.get("case") == "B" else "this tree")
        print(
            f"::notice title=Reused platform evidence::Built and tested nothing: run "
            f"{found['run']} passed every step for {what} on the same {platform} runner "
            "image. The job summary has the details."
        )


def main(argv=None):
    # The Windows console code page would mangle the summary in the job log.
    sys.stdout.reconfigure(encoding="utf-8")
    command = (argv if argv is not None else sys.argv[1:]) or [""]
    if command[0] == "decide":
        decide(os.environ)
    elif command[0] == "compare":
        compare(os.environ)
    else:
        raise SystemExit("Usage: evidence.py decide|compare")


if __name__ == "__main__":
    main()
