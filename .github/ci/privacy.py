"""Report privacy findings without printing the matched contents."""

import re
import subprocess
from pathlib import Path


LOCAL_ADDRESS = re.compile(rb"@[\w.-]+\.local\b", re.IGNORECASE)
HOME_PATH = re.compile(
    rb"(?<![\w./-])(?:/(?:Users|home)/|[A-Z]:[\\/]{1,2}Users[\\/]{1,2})[\w.-]+",
    re.IGNORECASE,
)


def contains_private_data(data):
    return bool(LOCAL_ADDRESS.search(data) or HOME_PATH.search(data))


def main():
    history = subprocess.check_output(
        ["git", "log", "--format=%an%n%ae%n%cn%n%ce%n%B", "HEAD"]
    )
    if contains_private_data(history):
        raise SystemExit("Check authors, committers and commit messages for local identifiers.")

    ignored = subprocess.check_output(
        ["git", "ls-files", "--cached", "--ignored", "--exclude-from=.gitignore", "-z"]
    )
    if ignored:
        raise SystemExit("A tracked path matches .gitignore. Review the staged files.")

    paths = subprocess.check_output(["git", "ls-files", "-z"])
    for raw in paths.split(b"\0"):
        if not raw:
            continue
        path = Path(raw.decode(errors="surrogateescape"))
        if path.is_symlink():
            continue
        with path.open("rb") as file:
            for number, line in enumerate(file, 1):
                if contains_private_data(line):
                    raise SystemExit(
                        f"Local identifier in {path} at line {number}. Use a synthetic example."
                    )


if __name__ == "__main__":
    main()
