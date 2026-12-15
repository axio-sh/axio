"""Checks gitignore.txt against Git.

Builds each case in a new repository in a temporary folder and asks
`git check-ignore` about every listed file, with core.ignorecase off so
matching is case sensitive as in Axio. Run it by hand after changing the
cases: python3 gitignore.py. It prints each disagreement and exits 1 if
there is any. Cases marked [unix] are skipped on Windows.
"""

import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))


def cases(text):
    found = []
    case = None
    block = None
    for line in text.split("\n"):
        if line.startswith("== "):
            title = line[3:]
            case = {"title": title, "unix": title.startswith("[unix] "), "files": {},
                    "checks": [], "root": ""}
            block = None
            found.append(case)
        elif case is None:
            continue
        elif line.startswith("-- "):
            block = line[3:]
            case["files"][block] = []
        elif line[:2] in ("+ ", "- "):
            block = None
            case["checks"].append((line[0] == "-", line[2:].replace("␠", " ")))
        elif line.startswith("@ root "):
            block = None
            case["root"] = line[7:]
        elif block is not None:
            case["files"][block].append(line)
    return found


def content(lines):
    while lines and lines[-1] == "":
        lines = lines[:-1]
    return "".join(line.replace("␠", " ").replace("␍", "\r") + "\n" for line in lines)


def check(case):
    problems = []
    with tempfile.TemporaryDirectory() as top:
        subprocess.run(["git", "init", "-q", top], check=True)
        for path, lines in case["files"].items():
            write(top, path, content(lines))
        for _, path in case["checks"]:
            if path not in case["files"]:
                write(top, path, "x\n")
        for ignored, path in case["checks"]:
            done = subprocess.run(
                ["git", "-c", "core.ignorecase=false", "check-ignore", "-q", "--", path],
                cwd=top)
            if done.returncode not in (0, 1):
                problems.append(f"{path}: git check-ignore failed")
            elif (done.returncode == 0) != ignored:
                want = "ignored" if ignored else "kept"
                problems.append(f"{path}: expected {want}, but Git disagrees")
    return problems


def write(top, path, text):
    full = os.path.join(top, *path.split("/"))
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w", newline="") as file:
        file.write(text)


def main():
    with open(os.path.join(HERE, "gitignore.txt"), encoding="utf-8") as file:
        text = file.read()
    failed = 0
    checked = 0
    for case in cases(text):
        if case["unix"] and os.name == "nt":
            continue
        checked += 1
        for problem in check(case):
            failed += 1
            print(f"{case['title']}: {problem}")
    print(f"{checked} cases checked, {failed} disagreements.")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
