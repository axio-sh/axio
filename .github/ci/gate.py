"""Judge the size and allocation gates, and save what a later judgement needs.

A full run measures on each platform, then `judge` compares the
measurements with the pull request's labels as they are at that moment.
`record` saves the measurements and the outcome of every correctness step
in a small artifact per platform. When an owner adds or removes an
approval label, the label-only run judges that artifact again on Linux,
so no platform rebuilds.
"""

import functools
import io
import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path

import allocations
import size
from changes import ROOT, git

GATES = {"size": size, "allocations": allocations}
# Step ids in ci.yml. Each must succeed before an approval label can pass.
CORRECTNESS = {
    "privacy": "Check repository privacy",
    "formatting": "Check formatting",
    "lint": "Lint",
    "tests": "Test and check for leftover temporary files",
}
LINUX_ONLY = {"privacy", "formatting"}
RECORD = "gate.json"
VERSION = 1
# Inside the job's 10-minute timeout. A full run still measuring after this
# judges the labels itself when it finishes.
WAIT_SECONDS = 8 * 60
POLL_SECONDS = 15
# The record is a few kilobytes. Refuse anything far larger.
LIMIT = 1_000_000


class Failure(Exception):
    """A reason the label-only run cannot judge, shown as the job's failure."""


class GitHub:
    """The few REST calls the gates need, with the job's token."""

    def __init__(self, env):
        self.root = f"{env.get('GITHUB_API_URL', 'https://api.github.com')}/repos/"
        self.root += env["GITHUB_REPOSITORY"]
        self.token = env["GH_TOKEN"]

    def fetch(self, path, params, limit=LIMIT, truncate=False):
        url = f"{self.root}/{path}"
        if params:
            url += "?" + urllib.parse.urlencode(params)
        request = urllib.request.Request(url, headers={
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "ci-gates",
        })
        # Artifact downloads redirect to storage, which must not get the token.
        request.add_unredirected_header("Authorization", f"Bearer {self.token}")
        for attempt in range(3):
            try:
                with urllib.request.urlopen(request, timeout=60) as response:
                    data = response.read(limit + 1)
                if len(data) > limit:
                    if truncate:
                        return data[:limit]
                    raise Failure(f"GitHub returned more than {limit:,} bytes for {path}.")
                return data
            except urllib.error.HTTPError as error:
                if error.code < 500 or attempt == 2:
                    raise Failure(f"GitHub answered {error.code} for {path}.") from None
            except urllib.error.URLError as error:
                if attempt == 2:
                    raise Failure(f"Could not reach GitHub for {path}: {error.reason}.") from None
            time.sleep(5 * (attempt + 1))

    def get(self, path, **params):
        return json.loads(self.fetch(path, params))

    def download(self, path):
        return self.fetch(path, {})

    def head(self, path, size):
        """The first `size` bytes, such as the runner's header at the start of a job log."""
        return self.fetch(path, {}, size, truncate=True)


def labels(github, number):
    """Read the labels now, not from the event that started the run."""
    return {label["name"] for label in github.get(f"pulls/{number}")["labels"]}


def load(path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return None


def event(env):
    return json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))


def judge(records, gated, current_labels):
    """Judge each saved measurement. Labels are read once, on first need."""
    current_labels = functools.cache(current_labels)
    summaries, failures = [], []
    for name, gate in GATES.items():
        if records.get(name) is None:
            continue
        summary, failed = gate.judge(
            records[name], gated, lambda: gate.APPROVAL_LABEL in current_labels(),
        )
        summaries.append(summary)
        failures += failed
    return "\n".join(summaries), failures


def judge_here(env, github):
    """Judge this run's measurements. A step that failed to measure has reported already."""
    gated = env["GITHUB_EVENT_NAME"] == "pull_request"
    number = event(env).get("pull_request", {}).get("number")
    folder = size.measurements(env)
    records = {name: load(folder / f"{name}.json") for name in GATES}
    return judge(records, gated, lambda: labels(github, number))


def revision(cwd, name):
    try:
        return git(cwd, "rev-parse", "--verify", name).decode().strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def toolchain(cwd, run=subprocess.run):
    """The Rust compiler that built and tested the tree, from `rustc -vV`."""
    try:
        output = run(["rustc", "-vV"], cwd=cwd, capture_output=True, text=True, check=True,
                     timeout=300).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    fields = dict(line.split(": ", 1) for line in output.splitlines() if ": " in line)
    if not fields.get("release") or not fields.get("commit-hash"):
        return None
    return dict(release=fields["release"], commit=fields["commit-hash"], host=fields.get("host"))


def record(env, cwd=ROOT, run=subprocess.run):
    """Save this platform's results for a later label-only judgement.

    The tree, runner image and toolchain let a later run on main check
    whether this run is full platform evidence for its tree.
    """
    pull = event(env).get("pull_request") or {}
    steps = json.loads(env["STEPS"])
    folder = size.measurements(env)
    data = dict(
        version=VERSION,
        os=env["MATRIX_OS"],
        event=env["GITHUB_EVENT_NAME"],
        pull_request=pull.get("number"),
        head=pull.get("head", {}).get("sha") or env["GITHUB_SHA"],
        tested=env["GITHUB_SHA"],
        run_id=int(env["GITHUB_RUN_ID"]),
        run_attempt=int(env["GITHUB_RUN_ATTEMPT"]),
        steps={name: steps.get(name, {}).get("outcome") for name in [*CORRECTNESS, *GATES]},
        **{name: load(folder / f"{name}.json") for name in GATES},
        tree=revision(cwd, "HEAD^{tree}"),
        workflow=revision(cwd, "HEAD:.github"),
        image=dict(os=env.get("ImageOS"), version=env.get("ImageVersion"),
                   arch=env.get("RUNNER_ARCH")),
        toolchain=toolchain(cwd, run),
    )
    folder.mkdir(parents=True, exist_ok=True)
    (folder / RECORD).write_text(json.dumps(data, indent=1), encoding="utf-8")
    measured = ", ".join(name for name in GATES if data[name] is not None) or "nothing"
    print(f"Recorded the step outcomes and measured {measured}.")


def busy(github, run, job):
    """Whether another run may still measure this platform."""
    if run["status"] == "completed":
        return False
    jobs = github.get(f"actions/runs/{run['id']}/jobs", per_page=100)["jobs"]
    # A queued run may not have created its jobs yet, and a run creates its
    # check jobs only once the classify job finishes.
    return not jobs or any(
        j["name"] in (job, "classify") and j["status"] != "completed" for j in jobs
    )


def settled_runs(github, head, own, job, sleep, clock):
    """Wait until no other pull request run for the head still measures this platform."""
    workflow = github.get(f"actions/runs/{own}")["workflow_id"]
    deadline = clock() + WAIT_SECONDS
    while True:
        runs = github.get(
            f"actions/workflows/{workflow}/runs",
            head_sha=head, event="pull_request", per_page=100,
        )["workflow_runs"]
        runs = [run for run in runs if run["id"] != own]
        waiting = [run["id"] for run in runs if busy(github, run, job)]
        if not waiting:
            return runs
        ids = ", ".join(map(str, waiting))
        if clock() >= deadline:
            raise Failure(
                f"Run {ids} was still running `{job}` for `{head[:12]}` after "
                f"{WAIT_SECONDS // 60} minutes. It judges the labels itself when it "
                "finishes. If it fails only for want of a label, re-run this job then."
            )
        print(f"Waiting for run {ids} to finish `{job}`.", flush=True)
        sleep(POLL_SECONDS)


def newest_artifact(github, runs, name):
    """The latest measurement of this platform. Every full job uploads one, even on failure."""
    found = []
    for run in runs:
        artifacts = github.get(
            f"actions/runs/{run['id']}/artifacts", name=name, per_page=100,
        )["artifacts"]
        found += [artifact for artifact in artifacts if not artifact["expired"]]
    return max(found, key=lambda artifact: artifact["created_at"], default=None)


def read_artifact(github, artifact):
    if artifact["size_in_bytes"] > LIMIT:
        raise Failure(f"Artifact `{artifact['name']}` is larger than expected.")
    data = github.download(f"actions/artifacts/{artifact['id']}/zip")
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            return json.loads(archive.read(RECORD))
    except (zipfile.BadZipFile, KeyError, ValueError) as error:
        raise Failure(f"Artifact `{artifact['name']}` has no readable {RECORD}: {error}.")


def problems(record, head, number, matrix_os, run_id):
    """Reasons the saved results cannot stand behind an approval."""
    expected = dict(
        version=VERSION, event="pull_request", os=matrix_os, pull_request=number,
        head=head, run_id=run_id,
    )
    found = [
        f"The artifact records {key} {record.get(key)!r}, not {value!r}."
        for key, value in expected.items() if record.get(key) != value
    ]
    if found:
        return found
    for step, title in CORRECTNESS.items():
        if step in LINUX_ONLY and matrix_os != "ubuntu-latest":
            continue
        outcome = record["steps"].get(step)
        if outcome != "success":
            found.append(f"{title} {'did not run' if outcome is None else outcome}.")
    for name in GATES:
        if record.get(name) is None:
            found.append(f"The {name} measurement did not complete.")
    return found


def judge_saved(env, github, sleep=time.sleep, clock=time.monotonic):
    """Judge the latest full run's measurements for the head the label was applied to."""
    pull = event(env)["pull_request"]
    head, number, matrix_os = pull["head"]["sha"], pull["number"], env["MATRIX_OS"]
    own = int(env["GITHUB_RUN_ID"])
    job = f"check ({matrix_os})"
    runs = settled_runs(github, head, own, job, sleep, clock)
    artifact = newest_artifact(github, runs, f"gate-{matrix_os}")
    if artifact is None:
        raise Failure(
            f"No full run of `{job}` saved results for `{head[:12]}`. Re-run the full CI "
            "workflow for this commit from the Actions page. It reads the labels when it "
            "judges."
        )
    run_id = artifact["workflow_run"]["id"]
    saved = read_artifact(github, artifact)
    found = problems(saved, head, number, matrix_os, run_id)
    if found:
        raise Failure(
            f"Run {run_id} cannot be approved by a label: " + " ".join(found)
            + " Push a fix, or re-run the full workflow if the run was interrupted."
        )
    records = {name: saved[name] for name in GATES}
    summary, failures = judge(records, True, lambda: labels(github, number))
    server = env.get("GITHUB_SERVER_URL", "https://github.com")
    url = f"{server}/{env['GITHUB_REPOSITORY']}/actions/runs/{run_id}"
    preface = (
        f"Judged the measurements that [run {run_id}, attempt {saved['run_attempt']}]({url}) "
        f"saved for `{head[:12]}` with the pull request's current labels. Nothing was "
        "rebuilt.\n\n"
    )
    return preface + summary, failures


def main(argv=None):
    # The Windows console code page would mangle the summary in the job log.
    sys.stdout.reconfigure(encoding="utf-8")
    env = os.environ
    command = (argv if argv is not None else sys.argv[1:]) or [""]
    if command[0] == "record":
        record(env)
        return
    if command[0] != "judge":
        raise SystemExit("Usage: gate.py record|judge")
    try:
        github = GitHub(env)
        if env.get("GATE_ONLY") == "true":
            summary, failures = judge_saved(env, github)
        else:
            summary, failures = judge_here(env, github)
    except Failure as failure:
        summary, failures = f"### Approval gates\n\n**Failed:** {failure}\n", [str(failure)]
    if summary:
        size.report(env, summary)
    for message in failures:
        print(f"::error::{message}", file=sys.stderr)
    if failures:
        raise SystemExit("A gate failed. See the job summary.")


if __name__ == "__main__":
    main()
