"""Decide whether a pull request changes only documentation.

`classify` runs before the check jobs. It compares the pull request's
merge commit with its first parent, the base, in Git. When every added,
modified or deleted file is documentation, each `check (…)` job runs on
Linux, checks privacy and runs these scripts' tests, and `report` says in
its job summary what it skipped and why. Anything else, including any
doubt or error, runs full CI. Main checks the change in full once it
merges, on the push or in the nightly run, which catches a change this
classified wrongly.

Documentation is regular Markdown that no skipped step reads.
The public guide checks run in the privacy step even on docs-only PRs.
`markdown_reads` guards against reads outside that step.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path, PurePosixPath
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[2]


class Change(NamedTuple):
    status: str
    old_mode: str
    new_mode: str
    path: str


class Unsure(Exception):
    """A reason the change cannot be classified, so full CI runs."""


STATUS = {"A": "Added", "M": "Modified", "D": "Deleted"}
REGULAR = {"100644", "100755"}
ABSENT = "000000"
# Folders that CI, tests or builds read, matched at any depth and in any
# case. A folder whose name contains "fixture" counts too.
READ_FOLDERS = {".github", "benches", "crates", "examples", "scripts", "src", "test", "tests"}
# Axio reads these instruction files from the folder it works in.
INSTRUCTIONS = "agents.md"

PLATFORMS = {"ubuntu-latest": "Linux", "macos-latest": "macOS", "windows-latest": "Windows"}
REPORT_STEP = "Report a documentation-only change"
# Steps of the check job that a documentation-only change runs.
RAN = ("Check repository privacy",)
# The other steps and why a documentation-only change skips each.
SKIPPED = {
    "Check formatting": "No Rust source changed.",
    "Lint": "No Rust source, manifest or lockfile changed.",
    "Test and check for leftover temporary files":
        "No code, test or fixture changed. The privacy step checks public guides.",
    "Record executable sizes": "Nothing that is built changed, so each size equals the base's.",
    "Count allocations": "Nothing that runs changed, so each count equals the base's.",
    "Judge size and allocations": "Nothing was measured, so no gate applies.",
    "Record results for approval labels": "Nothing was measured or tested to record.",
    "Upload results for approval labels":
        "No `gate-{os}` artifact is saved. An approval label repeats these checks instead.",
    "Measure offline baselines": "Runs only on a manual run given a baseline commit.",
    "Compare with platform evidence": "Runs only on a push to `main`.",
}
# Lists longer than this end with a count, to keep the summary small.
LISTED = 300

MARKDOWN = re.compile(r"\.md\b", re.IGNORECASE)
INCLUDE = re.compile(r"\b(include(?:_str|_bytes)?)\s*!\s*[(\[{]")
# The classifier and the tests that give it file names name Markdown files
# without reading them.
CLASSIFIER = {".github/ci/changes.py", ".github/ci/test_changes.py", ".github/ci/test_evidence.py"}


def parse(raw):
    """Read `git diff-tree -r -z` output. A rename or copy lists both paths."""
    fields = raw.decode("utf-8", "surrogateescape").split("\0")
    if fields[-1] == "":
        fields.pop()
    found = []
    position = 0
    while position < len(fields):
        meta = fields[position]
        parts = meta[1:].split(" ") if meta.startswith(":") else []
        if len(parts) != 5:
            raise ValueError(f"Unexpected diff entry {meta!r}.")
        old_mode, new_mode, _, _, status = parts
        count = 2 if status[:1] in "RC" else 1
        paths = fields[position + 1:position + 1 + count]
        if len(paths) != count or not all(paths):
            raise ValueError(f"Diff entry {meta!r} lacks its path.")
        found += [Change(status, old_mode, new_mode, path) for path in paths]
        position += 1 + count
    return found


def refusal(change):
    """Why this change is not documentation, or None if it is."""
    path = PurePosixPath(change.path)
    if change.status not in STATUS:
        return f"`{change.path}` has the change type `{change.status}`."
    modes = {change.old_mode, change.new_mode} - {ABSENT}
    if not modes or not modes <= REGULAR:
        return f"`{change.path}` is not a regular file."
    if path.suffix != ".md":
        return f"`{change.path}` is not a Markdown file."
    for folder in path.parts[:-1]:
        if folder.lower() in READ_FOLDERS or "fixture" in folder.lower():
            return f"`{change.path}` is under `{folder}/`, which CI, tests or builds read."
    if path.name.lower() == INSTRUCTIONS:
        return f"`{change.path}` is an instruction file that Axio reads."
    return None


def needs_full_ci(changes):
    """Why these changes need full CI, or None when all are documentation."""
    if not changes:
        return "No files changed."
    for change in changes:
        reason = refusal(change)
        if reason:
            return reason
    return None


def git(cwd, *args):
    return subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True).stdout


def merge_base(env, cwd):
    """The base: the first parent of the pull request's merge commit."""
    if env.get("GITHUB_EVENT_NAME") != "pull_request":
        raise Unsure("Only a pull request can take the documentation-only path.")
    event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    head = event["pull_request"]["head"]["sha"]
    commits = git(cwd, "rev-list", "--parents", "-n", "1", "HEAD").decode().split()
    # A shallow checkout of one commit shows no parents.
    if commits[0] != env.get("GITHUB_SHA") or len(commits) != 3 or commits[2] != head:
        raise Unsure("The checkout is not the pull request's merge commit with both parents.")
    return commits[1]


def changed(base, cwd):
    """Every file the merge changes against the base. A rename is a deletion and an addition."""
    return parse(git(cwd, "diff-tree", "-r", "-z", "--no-renames", base, "HEAD"))


def balanced(text, start):
    """The text from the bracket at `start` to its match."""
    depth = 0
    for index in range(start, min(len(text), start + 2000)):
        if text[index] in "([{":
            depth += 1
        elif text[index] in ")]}":
            depth -= 1
            if depth == 0:
                return text[start:index + 1]
    return text[start:start + 2000]


def statement(text, index):
    """The statement around `index`, roughly: from the last `;` or brace to the next."""
    start = max(text.rfind(mark, 0, index) for mark in ";{}") + 1
    ends = [end for end in (text.find(mark, index) for mark in ";}") if end != -1]
    return text[start:min(ends, default=len(text))]


def markdown_reads(path, text):
    """Ways a Rust or Python source reads a Markdown file."""
    found = []
    if path.endswith(".rs"):
        for match in INCLUDE.finditer(text):
            if MARKDOWN.search(balanced(text, match.end() - 1)):
                found.append(f"{path} includes Markdown with `{match.group(1)}!`.")
        for match in re.finditer(r"CARGO_MANIFEST_DIR", text):
            if MARKDOWN.search(statement(text, match.start())):
                found.append(f"{path} reads Markdown from its package.")
        if "CARGO_PKG_README" in text:
            found.append(f"{path} reads `CARGO_PKG_README`, which names a Markdown file.")
        if PurePosixPath(path).name == "build.rs" and MARKDOWN.search(text):
            found.append(f"{path} is a build script that names Markdown.")
    elif (path.endswith(".py") and path not in CLASSIFIER
          and path != ".github/ci/test_public_docs.py" and MARKDOWN.search(text)):
        found.append(f"{path} names a Markdown file.")
    return found


def append(env, name, text):
    if name in env:
        with open(env[name], "a", encoding="utf-8") as output:
            output.write(text)


def classify(env, cwd=ROOT):
    """Tell the check jobs whether to take the documentation-only path. Never fails."""
    try:
        reason = needs_full_ci(changed(merge_base(env, cwd), cwd))
    except Unsure as error:
        reason = str(error)
    except Exception as error:
        reason = f"Could not classify the change: {error}"
        print(f"::warning::{reason}")
    if reason is None:
        summary = (
            "### Documentation-only change\n\nEvery changed file is documentation, so each "
            "`check (…)` job checks privacy and runs the CI scripts' tests on Linux. Its job "
            "summary lists the files and every step it skipped.\n"
        )
    else:
        summary = f"### Full CI\n\n{reason} Every `check (…)` job runs in full.\n"
    print(summary)
    append(env, "GITHUB_STEP_SUMMARY", summary)
    append(env, "GITHUB_OUTPUT", f"docs={'true' if reason is None else 'false'}\n")


def cell(path):
    """A path as a table cell."""
    text = path.replace("\n", " ").replace("|", "\\|")
    return f"`` {text} ``" if "`" in text else f"`{text}`"


def render(env, base, changes):
    matrix_os = env["MATRIX_OS"]
    platform = PLATFORMS.get(matrix_os, matrix_os)
    where = "on Linux" if platform == "Linux" else f"on Linux, not {platform},"
    privacy = env.get("PRIVACY")
    outcome = {"success": "both passed", "failure": "they failed"}.get(
        privacy, "they did not run" if not privacy else f"their step was {privacy}")
    lines = [
        f"### Documentation-only change · check ({matrix_os})", "",
        f"Every changed file is documentation, so this job ran {where} and built, linted "
        f"and tested nothing. It checked repository privacy and ran the CI scripts' tests: "
        f"{outcome}. `main` still checks it in full on every platform, on the push or in "
        "the nightly run.", "",
    ]
    if env.get("GATE_ONLY") == "true":
        event = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        label = event.get("label", {}).get("name", "")
        verb = "removed" if event.get("action") == "unlabeled" else "added"
        lines += [
            f"The `{label}` label was {verb}. A documentation-only change measures no "
            "sizes or allocations, so there is nothing for an approval label to approve. "
            "This job repeated the documentation checks instead of judging saved results.",
            "",
        ]
    lines += [f"Changed files, compared with the base `{base[:12]}`:", "",
              "| Change | File |", "| --- | --- |"]
    lines += [f"| {STATUS[c.status]} | {cell(c.path)} |" for c in changes[:LISTED]]
    if len(changes) > LISTED:
        lines.append(f"| … | {len(changes) - LISTED} more |")
    lines += ["", "Skipped steps:", "", "| Step | Why |", "| --- | --- |"]
    lines += [f"| {step} | {why.format(os=matrix_os)} |" for step, why in SKIPPED.items()]
    return "\n".join(lines) + "\n"


def report(env, cwd=ROOT):
    """Say what a documentation-only check job skipped. Fails on any doubt."""
    try:
        base = merge_base(env, cwd)
        changes = changed(base, cwd)
        reason = needs_full_ci(changes)
    except Exception as error:
        base, reason = None, f"Could not confirm the change is documentation-only: {error}"
    if reason is not None:
        append(env, "GITHUB_STEP_SUMMARY", (
            f"### Not a documentation-only change\n\n{reason} This job skipped the build "
            "and tests, so it fails. Re-run the workflow to run full CI.\n"
        ))
        print(f"::error::{reason}")
        raise SystemExit(reason)
    summary = render(env, base, changes)
    print(summary)
    append(env, "GITHUB_STEP_SUMMARY", summary)
    print(
        "::notice title=Documentation-only change::Built and tested nothing: every changed "
        "file is documentation. Checked privacy and the CI scripts on Linux. Skipped "
        f"formatting, lint, tests, the size ledger, allocation counts, judging and the "
        f"gate-{env['MATRIX_OS']} artifact. The job summary lists the files."
    )
    if env.get("PRIVACY") != "success":
        message = "The privacy check and CI script tests did not pass."
        print(f"::error::{message}")
        raise SystemExit(message)


def main(argv=None):
    # The Windows console code page would mangle the summary in the job log.
    sys.stdout.reconfigure(encoding="utf-8")
    command = (argv if argv is not None else sys.argv[1:]) or [""]
    if command[0] == "classify":
        classify(os.environ)
    elif command[0] == "report":
        report(os.environ)
    else:
        raise SystemExit("Usage: changes.py classify|report")


if __name__ == "__main__":
    main()
