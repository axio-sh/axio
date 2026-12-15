"""Check a release dispatch and write its notes. Never tags or publishes."""
import argparse
import os
from pathlib import Path
import re
import subprocess

from rehearse import ROOT, VERSION, check_revision

# A link target with neither a scheme nor a leading `#` is a repository path.
RELATIVE_LINK = re.compile(r"\]\((?![a-zA-Z][a-zA-Z0-9+.-]*:|#)([^)\s]+)\)")
NOTICE = """
### Verify downloads

These archives are unsigned. `SHA256SUMS` shows that a download matches
what this release published, not who built it.
[Verify a download]({base}/docs/alpha.md#verify-a-download) gives the
commands for each platform.
"""


def check_tag(tag):
    if tag != f"v{VERSION}":
        raise ValueError(f"The tag must be v{VERSION}, from Cargo.toml, not {tag!r}.")


def notes(changelog, version, base):
    """The version's changelog section, with repository links pinned to
    `base`, and how to verify downloads."""
    sections = [section for section in re.split(r"(?m)^## ", changelog)[1:]
                if re.match(rf"{re.escape(version)}(?: |\n|$)", section)]
    if not sections:
        raise ValueError(f"CHANGELOG.md has no section for {version}. Add one first.")
    if len(sections) > 1:
        raise ValueError(f"CHANGELOG.md has more than one section for {version}.")
    heading, _, body = sections[0].partition("\n")
    if "unreleased" in heading.lower():
        raise ValueError(f"CHANGELOG.md still marks {version} as unreleased: {heading!r}.")
    body = body.strip()
    if not body:
        raise ValueError(f"CHANGELOG.md's section for {version} is empty.")
    if "Breaking" in re.findall(r"(?m)^### (.+)$", body)[1:]:
        raise ValueError(f"CHANGELOG.md must list Breaking changes first in {version}.")
    body = RELATIVE_LINK.sub(lambda link: f"]({base}/{link[1]})", body)
    return body + "\n" + NOTICE.format(base=base)


def gh_api(*args):
    return subprocess.run(["gh", "api", *args], check=True, stdout=subprocess.PIPE,
                          text=True).stdout.split()


def check_unused(tag, repository):
    """Refuse a tag that exists, or a release of it. Drafts count where the
    token can see them, which needs write access."""
    refs = gh_api(f"repos/{repository}/git/matching-refs/tags/{tag}", "--jq", ".[].ref")
    if f"refs/tags/{tag}" in refs:
        raise ValueError(f"The tag {tag} already exists. A release never moves a tag.")
    if tag in gh_api("--paginate", f"repos/{repository}/releases", "--jq", ".[].tag_name"):
        raise ValueError(f"A release for {tag} already exists, perhaps as a draft. "
                         "Review it, and delete a failed draft before dispatching again.")


def check(env, changelog, out=None):
    """Check the dispatch from GitHub's environment, then write the notes."""
    if env.get("GITHUB_REF") != "refs/heads/main":
        raise ValueError("Dispatch the release from main.")
    sha = env["GITHUB_SHA"]
    check_revision(sha)
    head = subprocess.run(["git", "rev-parse", "HEAD"], check=True, stdout=subprocess.PIPE,
                          text=True).stdout.strip()
    if head != sha:
        raise ValueError("The checkout is not the dispatched commit.")
    tag = env["TAG"]
    check_tag(tag)
    repository = env["GITHUB_REPOSITORY"]
    server = env.get("GITHUB_SERVER_URL", "https://github.com")
    text = notes(changelog.read_text(encoding="utf-8"), VERSION,
                 f"{server}/{repository}/blob/{sha}")
    check_unused(tag, repository)
    if out:
        out.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["check"])
    parser.add_argument("--notes", type=Path, help="write the release notes to this file")
    args = parser.parse_args()
    try:
        check(os.environ, ROOT / "CHANGELOG.md", args.notes)
    except ValueError as error:
        raise SystemExit(f"Release refused. {error}")
    print(f"Ready to release v{VERSION} from {os.environ['GITHUB_SHA']}.")
