"""Says whether a ci run failed only because GitHub never gave its macOS jobs
a runner. Hosted macOS arm64 runners run short; after 15 minutes in the queue
GitHub cancels the job before its first step and annotates it.

    python3 -I .github/scripts/ci-unacquired.py OWNER/REPO RUN_ID

Exits 0, naming the jobs, when every failed, cancelled or timed-out job of the
run's latest attempt (the gate aside: it fails because of them) is a macOS job
with no steps that carries GitHub's not-acquired annotation, and there is at
least one. Anything else, including an API error or an answer it cannot read,
exits 1. Reads the API through `gh api`, with GH_TOKEN.
"""

import json
import re
import subprocess
import sys

NOT_ACQUIRED = "The job was not acquired by Runner of type hosted even after multiple attempts"
PASSED = {"success", "skipped", "neutral"}


def api(path):
    out = subprocess.run(["gh", "api", path], capture_output=True, text=True)
    if out.returncode != 0:
        raise SystemExit(f"gh api {path} failed: {out.stderr.strip()}")
    try:
        return json.loads(out.stdout)
    except ValueError:
        raise SystemExit(f"gh api {path} did not answer JSON")


def main():
    if len(sys.argv) != 3 or not re.fullmatch(r"[\w.-]+/[\w.-]+", sys.argv[1]) or not sys.argv[2].isdigit():
        raise SystemExit("usage: ci-unacquired.py OWNER/REPO RUN_ID")
    repo, run = sys.argv[1], sys.argv[2]
    jobs = api(f"repos/{repo}/actions/runs/{run}/jobs?filter=latest&per_page=100")
    if not isinstance(jobs, dict) or not isinstance(jobs.get("jobs"), list):
        raise SystemExit("the jobs answer has no job list")
    # One page holds them all today; a job on a page not read could be a real
    # failure.
    if jobs.get("total_count") != len(jobs["jobs"]):
        raise SystemExit(f"read {len(jobs['jobs'])} of {jobs.get('total_count')} jobs")
    excused = []
    for job in jobs["jobs"]:
        if not isinstance(job, dict):
            raise SystemExit("the jobs answer has an entry that is not a job")
        name, conclusion = job.get("name"), job.get("conclusion")
        # The gate is still running, or failed because of the jobs judged here.
        if name == "gate" or conclusion is None or conclusion in PASSED:
            continue
        steps, labels, job_id = job.get("steps"), job.get("labels"), job.get("id")
        if not isinstance(job_id, int) or isinstance(job_id, bool):
            raise SystemExit(f"{name}: no job id")
        if not isinstance(labels, list) or not any(isinstance(l, str) and l.startswith("macos") for l in labels):
            raise SystemExit(f"{name}: {conclusion}, and it is not a macOS job")
        if steps != []:
            raise SystemExit(f"{name}: {conclusion} after it started")
        notes = api(f"repos/{repo}/check-runs/{job_id}/annotations")
        if not isinstance(notes, list) or not any(isinstance(n, dict) and n.get("message") == NOT_ACQUIRED for n in notes):
            raise SystemExit(f"{name}: {conclusion} with no steps, but without the not-acquired annotation")
        excused.append(name)
    if not excused:
        raise SystemExit("no job failed for want of a runner")
    for name in excused:
        print(f"never acquired: {name}")


main()
