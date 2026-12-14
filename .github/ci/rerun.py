"""Re-run once the jobs of a failed run that no hosted runner acquired.

GitHub's hosted macOS arm64 runners are short of capacity, and a job that
no runner picks up is cancelled after about 15 minutes, failing its run
without running a step. The Re-run unacquired jobs workflow calls this
when a run of CI or Resume timing completes. It re-runs the run's failed
jobs only when all of these hold:

- the run failed on its first attempt, so a re-run, attempt 2 or later,
  is never re-run again;
- it was not started by hand;
- every job of that attempt that did not pass has no runner and no
  steps, and GitHub annotated it as not acquired. Job fields alone are not
  enough: a queued job that a newer run cancels has no runner or steps
  either, and any job that ran can write an annotation, but has a runner
  and steps;
- for CI, the run's head is still its pull request's or branch's head,
  since CI cancels an older run when a newer one starts and re-running
  an older head could cancel the newer head's run. Resume timing has no
  concurrency group, and each timing is the only one of its commit.

Any doubt or API error re-runs nothing. The job summary says what was
decided and why. It never fails: its run reports on the default branch's
head commit, where a failure would read as a broken `main`.
"""

import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

# Each workflow this re-runs, and whether its concurrency group cancels an
# older run when a newer one starts.
WORKFLOWS = {
    ".github/workflows/ci.yml": ("CI", True),
    ".github/workflows/resume.yml": ("Resume timing", False),
}
EVENTS = ("pull_request", "push", "schedule")
PASSED = ("success", "skipped")
# GitHub's annotation on a job that no hosted runner picked up.
NOT_ACQUIRED = ("The job was not acquired by Runner of type hosted even after multiple "
                "attempts")
ENDED = {"failure": "failed", "cancelled": "was cancelled", "timed_out": "timed out"}
LIMIT = 1_000_000


class Failure(Exception):
    """A GitHub request that did not succeed."""


class Skip(Exception):
    """Why the run is not re-run."""


class GitHub:
    """The few REST calls the decision makes, with the job's token."""

    def __init__(self, env):
        self.root = f"{env.get('GITHUB_API_URL', 'https://api.github.com')}/repos/"
        self.root += env["GITHUB_REPOSITORY"]
        self.token = env["GH_TOKEN"]

    def request(self, method, path, params=None):
        url = f"{self.root}/{path}"
        if params:
            url += "?" + urllib.parse.urlencode(params)
        request = urllib.request.Request(url, method=method, headers={
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "ci-rerun",
        })
        request.add_unredirected_header("Authorization", f"Bearer {self.token}")
        # A request that changes something is sent once: one that failed
        # may still have taken effect.
        tries = 3 if method == "GET" else 1
        for attempt in range(tries):
            try:
                with urllib.request.urlopen(request, timeout=60) as response:
                    data = response.read(LIMIT + 1)
                if len(data) > LIMIT:
                    raise Failure(f"GitHub returned more than {LIMIT:,} bytes for {path}.")
                return data
            except urllib.error.HTTPError as error:
                if error.code < 500 or attempt == tries - 1:
                    raise Failure(f"GitHub answered {error.code} for {path}.") from None
            except urllib.error.URLError as error:
                if attempt == tries - 1:
                    raise Failure(f"Could not reach GitHub for {path}: {error.reason}.") from None
            time.sleep(5 * (attempt + 1))

    def get(self, path, **params):
        return json.loads(self.request("GET", path, params))

    def post(self, path):
        self.request("POST", path)


def code(text):
    """A name as inline code on one line. A fork's pull request can name its
    jobs, and a line break in the log could start a workflow command."""
    return f"`{re.sub(r'[\x00-\x1f\x7f`]', ' ', str(text))}`"


def ran(job):
    """Whether a runner picked the job up: it has a runner or steps."""
    return bool(job.get("runner_id") or job.get("runner_name") or job.get("steps"))


def not_acquired(notes):
    return any(note.get("annotation_level") == "failure" and note.get("message") == NOT_ACQUIRED
               for note in notes)


def pull_request(run, github):
    """The number of the run's pull request."""
    numbers = [pull.get("number") for pull in run.get("pull_requests") or []]
    if len(numbers) == 1:
        return numbers[0]
    if numbers:
        raise Skip(f"the run belongs to {len(numbers)} pull requests.")
    # The event lists no pull request for a fork's run, so look it up by
    # the fork's owner and branch.
    owner = run["head_repository"]["owner"]["login"]
    found = github.get("pulls", state="open", head=f"{owner}:{run['head_branch']}",
                       per_page=100)
    if len(found) != 1:
        raise Skip(f"{len(found)} open pull requests have the run's head branch, so its "
                   "current head is unknown.")
    return found[0]["number"]


def current_head(run, github):
    """Raise Skip unless the run's head is still its pull request's or branch's head."""
    head = run["head_sha"]
    if run["event"] == "pull_request":
        number = pull_request(run, github)
        pull = github.get(f"pulls/{number}")
        if pull["state"] != "open":
            raise Skip(f"pull request #{number} is {pull['state']}.")
        now, where = pull["head"]["sha"], f"pull request #{number}'s head"
    else:
        branch = run["head_branch"]
        now = github.get(f"branches/{urllib.parse.quote(branch)}")["commit"]["sha"]
        where = f"{code(branch)}'s head"
    if now != head:
        raise Skip(f"{where} is now {code(now[:12])}, not the run's {code(head[:12])}. CI "
                   "cancels an older run when a newer one starts, so re-running this one "
                   "could cancel the newer head's run.")


def decide(run, github):
    """The names of the jobs to re-run. Raises Skip to re-run nothing."""
    if run.get("path") not in WORKFLOWS:
        raise Skip(f"{code(run.get('path'))} is not a workflow this re-runs.")
    if run.get("conclusion") != "failure":
        raise Skip(f"the run ended as {code(run.get('conclusion'))}, and only a failed run "
                   "is re-run.")
    if run.get("run_attempt") != 1:
        raise Skip(f"this was attempt {run.get('run_attempt')}, and only a first attempt is "
                   "re-run, so no job is re-run twice.")
    if run.get("event") == "workflow_dispatch":
        raise Skip("a run started by hand is left to whoever started it.")
    if run.get("event") not in EVENTS:
        raise Skip(f"{code(run.get('event'))} runs are not re-run.")

    attempt = github.get(f"actions/runs/{run['id']}")["run_attempt"]
    if attempt != 1:
        raise Skip(f"the run is on attempt {attempt} now, so it was already re-run.")
    listing = github.get(f"actions/runs/{run['id']}/attempts/1/jobs", per_page=100)
    jobs = listing["jobs"]
    if listing["total_count"] != len(jobs):
        raise Skip(f"GitHub listed {len(jobs)} of the run's {listing['total_count']} jobs, "
                   "so the rest could not be checked.")
    failed = [job for job in jobs if job["conclusion"] not in PASSED]
    if not failed:
        raise Skip("no job of the first attempt failed.")
    started = [job for job in failed if ran(job)]
    if started:
        raise Skip(", and ".join(
            f"{code(job['name'])} started and "
            f"{ENDED.get(job['conclusion'], 'ended as ' + code(job['conclusion']))}"
            for job in started) + ".")
    for job in failed:
        if not not_acquired(github.get(f"check-runs/{job['id']}/annotations", per_page=100)):
            raise Skip(f"{code(job['name'])} never started, but GitHub does not report that no "
                       "runner acquired it, as when a newer run cancels a queued job.")
    if WORKFLOWS[run["path"]][1]:
        current_head(run, github)
    return [job["name"] for job in failed]


def handle(env, github=None):
    """Re-run the jobs no runner acquired, or say why not. Never fails."""
    warning = None
    try:
        event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        run = event["workflow_run"]
        heading = (f"{code(run.get('name'))} [run {run.get('id')}]({run.get('html_url')}), "
                   f"attempt {run.get('run_attempt')}, for {code(str(run.get('head_sha'))[:12])}")
    except Exception as error:
        run, heading = None, "The triggering run"
        decision = f"No re-run: the event could not be read ({error!r})."
        warning = decision
    if run is not None:
        try:
            github = github or GitHub(env)
            names = decide(run, github)
        except Skip as skip:
            decision = f"No re-run: {skip}"
        except Failure as failure:
            decision = f"No re-run: {failure}"
            warning = decision
        except Exception as error:
            decision = f"No re-run: GitHub's answer could not be read ({error!r})."
            warning = decision
        else:
            listed = ", ".join(code(name) for name in names)
            try:
                github.post(f"actions/runs/{run['id']}/rerun-failed-jobs")
            except Failure as failure:
                decision = f"No re-run: GitHub refused to re-run {listed}. {failure}"
                warning = decision
            else:
                decision = (f"Re-ran {len(names)} job{'s' if len(names) != 1 else ''} never "
                            f"acquired: {listed}. The re-run is attempt 2, which is never "
                            "re-run again.")
    summary = f"### Re-run of unacquired jobs\n\n{heading}.\n\n{decision}\n"
    print(summary)
    if warning:
        print(f"::warning::{warning}")
    if "GITHUB_STEP_SUMMARY" in env:
        with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
            output.write(summary)


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    handle(os.environ)


if __name__ == "__main__":
    main()
