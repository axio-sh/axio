"""Decide when a run on main can reuse full platform evidence.

Full platform evidence is a run of this repository's `ci.yml` in which all
three `check (…)` jobs ran on their own platform, on a standard
GitHub-hosted runner, in full, and every step succeeded.

Not yet implemented: every run on main builds in full.
"""

import json
import os
import sys
from typing import NamedTuple

import gate
from changes import ROOT, append

WORKFLOW = ".github/workflows/ci.yml"
PLATFORMS = ("ubuntu-latest", "macos-latest", "windows-latest")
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


def image_from_log(text):
    return None


def job_problems(job, platform):
    return ["Not implemented."]


class Search:
    def __init__(self, env, github, cwd=ROOT):
        self.github, self.cwd = github, cwd

    def verify(self, run, commit):
        raise NoEvidence("Not implemented.")


def decide(env, cwd=ROOT, github=None):
    summary = "### Full CI\n\nEvery `check (…)` job runs in full.\n"
    print(summary)
    append(env, "GITHUB_STEP_SUMMARY", summary)
    append(env, "GITHUB_OUTPUT", "evidence=\nverified=false\n")


def compare(env):
    append(env, "GITHUB_OUTPUT", "reused=false\n")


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
