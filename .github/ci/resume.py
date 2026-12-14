"""Decide whether to time a 1,000-turn resume.

Wall time on shared runners is too noisy to gate pull requests, so the
Resume timing workflow times `resuming_a_thousand_turns` nightly against
main, after a push to main that can change resume time, and when started
by hand. This decides for a push: it compares the commit before the push
with the pushed commit in Git, and times the resume when any changed file
can change the timed test's code or how it is built. Any doubt or error
times it too. A skipped timing says why in the job summary.
"""

import json
import os
import sys
from pathlib import Path, PurePosixPath

from changes import ROOT, append, git, parse

# The timed test's crate and every crate it links, so a global allocator
# or shared code cannot change resume time unseen. A test checks this
# against the manifests.
CRATES = ("crates/axio-anthropic/", "crates/axio-core/", "crates/axio-openai/",
          "crates/axio-runtime/")
# Files that change how the test is built: features that Cargo unifies
# across the workspace, profiles, locked versions and the toolchain.
BUILD_FILES = {"cargo.toml", "cargo.lock", "rust-toolchain", "rust-toolchain.toml"}
TIMING = {".github/workflows/resume.yml", ".github/ci/resume.py", ".github/ci/changes.py"}
LISTED = 50
NO_COMMIT = "0" * 40


def reason(path):
    """Why a change to this path can change resume time, or None."""
    for crate in CRATES:
        if path.startswith(crate):
            return f"`{path}` is in `{crate}`, which the timed test builds."
    parts = PurePosixPath(path).parts
    if parts[-1].lower() in BUILD_FILES or ".cargo" in (p.lower() for p in parts[:-1]):
        return f"`{path}` can change how the timed test is built."
    if path in TIMING:
        return f"`{path}` is part of the timing itself."
    return None


def reason_to_time(changes):
    """Why these changes need a timing, or None when none can change it."""
    if not changes:
        return "The push changed no files, so nothing rules the timing out."
    for change in changes:
        found = reason(change.path)
        if found:
            return found
    return None


def pushed(env, cwd):
    """Every file the push changed, across all its commits."""
    event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    before = event["before"]
    if before == NO_COMMIT:
        return None
    return parse(git(cwd, "diff-tree", "-r", "-z", "--no-renames", before, env["GITHUB_SHA"]))


def listing(changes):
    lines = [f"- `{c.path}`" for c in changes[:LISTED]]
    if len(changes) > LISTED:
        lines.append(f"- and {len(changes) - LISTED} more")
    return "\n".join(lines)


def decide(env, cwd=ROOT):
    """Tell the timing job whether to run. Never fails."""
    event = env.get("GITHUB_EVENT_NAME")
    changes = []
    if event == "pull_request":
        why = None
        summary = (
            "### Resume timing skipped\n\nPull requests never time a resume: wall time on "
            "shared runners is too noisy to gate them.\n"
        )
    elif event == "schedule":
        why = "This is the nightly run against `main`."
    elif event == "workflow_dispatch":
        why = "This run was started by hand."
    else:
        try:
            changes = pushed(env, cwd)
            why = ("The push has no earlier commit to compare with." if changes is None
                   else reason_to_time(changes))
        except Exception as error:
            why = f"Could not tell what the push changed: {error}"
            print(f"::warning::{why}")
        if why is None:
            summary = (
                f"### Resume timing skipped\n\nThis push changed {len(changes)} "
                f"file{'s' if len(changes) != 1 else ''}, and none can change resume time. "
                "None is in a crate the timed test builds ("
                + ", ".join(f"`{crate}`" for crate in CRATES)
                + "), a Cargo manifest, the lockfile, the toolchain, Cargo configuration or "
                "the timing's own workflow and scripts. The nightly run times `main` again."
                f"\n\n{listing(changes)}\n"
            )
            print(
                "::notice title=Resume timing skipped::This push changed nothing that can "
                "change resume time. The nightly run times main again. The job summary "
                "lists the files."
            )
    if why is not None:
        summary = f"### Resume timing\n\n{why} Each platform times a 1,000-turn resume.\n"
    print(summary)
    append(env, "GITHUB_STEP_SUMMARY", summary)
    append(env, "GITHUB_OUTPUT", f"time={'true' if why is not None else 'false'}\n")


def main():
    # The Windows console code page would mangle the summary in the job log.
    sys.stdout.reconfigure(encoding="utf-8")
    decide(os.environ)


if __name__ == "__main__":
    main()
