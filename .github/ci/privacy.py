"""Report privacy findings without printing the matched contents."""

import re
import subprocess


def contains_private_data(data):
    return bool(re.search(rb"@[\w.-]+\.local\b", data, re.IGNORECASE))


def main():
    history = subprocess.check_output(["git", "log", "--format=%ae%n%ce%n%B", "HEAD"])
    if contains_private_data(history):
        raise SystemExit("Check authors, committers and commit messages for local identifiers.")


if __name__ == "__main__":
    main()
