"""Keep the sleeps in Axio's tests from growing.

A test should wait on a signal (a line of output, a file, a closed pipe), not
on a sleep: a sleep is either too short on a slow runner, which makes a flaky
test, or too long everywhere, which makes a slow one. The tests still sleep in
places, so this check holds the number where it is and lets it only go down.

Test code is every Python file under e2e/, every Rust file under a crate's
tests/ folder, and in the other Rust files under crates/ each item marked
`#[cfg(test)]` (a test module, a test-only function or impl). A sleep is a
call of `sleep(...)`, such as `time.sleep(0.1)` or `thread::sleep(d)`, outside
comments and strings; a function's own `def sleep` or `fn sleep` is not one.

scripts/test-sleep-baseline.json holds each file's count. The check fails when
the total is above the baseline's, and names the files that grew, with each
sleep's line. It also
fails when the counts differ in any other way, so the baseline goes down as
each sleep goes: `--write` then records the counts, unless their total is
above the baseline's, so removing a sleep or moving a test file needs only
`--write`. A sleep a test must have, such as a fake server that answers late
on purpose, needs its file's count raised by hand, with the reason in the pull
request.

Usage:
  python3 -I scripts/check-test-sleeps.py [--root DIR] [--write]
"""

from __future__ import annotations

import io
import json
import pathlib
import re
import sys
import tokenize

BASELINE = pathlib.Path("scripts") / "test-sleep-baseline.json"
SLEEP_CALL = re.compile(r"(?<![A-Za-z0-9_])sleep\s*\(")
DECLARATION = re.compile(r"\b(?:fn|def)\s+$")
CFG_TEST = re.compile(r"^(\s*)#\[cfg\(test\)\]")


def python_code(text: str) -> list[str]:
    """The file's lines with comments and strings blanked out."""
    lines = text.splitlines()
    blank = [list(line) for line in lines]
    try:
        tokens = list(tokenize.generate_tokens(io.StringIO(text).readline))
    except (tokenize.TokenError, SyntaxError):
        return lines
    for token in tokens:
        if token.type not in (tokenize.COMMENT, tokenize.STRING) and token.type != getattr(tokenize, "FSTRING_MIDDLE", -1):
            continue
        (row, col), (end_row, end_col) = token.start, token.end
        for r in range(row, end_row + 1):
            chars = blank[r - 1]
            first = col if r == row else 0
            last = end_col if r == end_row else len(chars)
            for c in range(first, last):
                chars[c] = " "
    return ["".join(chars) for chars in blank]


def rust_code(text: str) -> list[str]:
    """The file's lines with comments, strings and char literals blanked out."""
    out = list(text)
    i, n = 0, len(text)

    def blank(start: int, end: int) -> None:
        for k in range(start, min(end, n)):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = text[i]
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end < 0 else end
            blank(i, end)
            i = end
        elif text.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif text.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
        elif (raw := re.compile(r'b?r(#*)"').match(text, i)) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            close = '"' + raw.group(1)
            end = text.find(close, raw.end())
            end = n if end < 0 else end + len(close)
            blank(i, end)
            i = end
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            blank(i, j + 1)
            i = j + 1
        elif c == "'":
            # A char literal ('x', '\n', '\u{1F600}'); otherwise a lifetime.
            if text.startswith("\\", i + 1):
                end = text.find("'", i + 2)
                end = i + 1 if end < 0 else end + 1
                blank(i, end)
                i = end
            elif i + 2 < n and text[i + 2] == "'":
                blank(i, i + 3)
                i += 3
            else:
                i += 1
        else:
            i += 1
    return "".join(out).splitlines()


def cfg_test_lines(code: list[str]) -> set[int]:
    """The 0-based lines of each `#[cfg(test)]` item: from the attribute to
    the item's `;`, or to the `}` at the attribute's indentation."""
    inside: set[int] = set()
    k = 0
    while k < len(code):
        match = CFG_TEST.match(code[k])
        if not match:
            k += 1
            continue
        indent, start = match.group(1), k
        j = k + 1
        while j < len(code) and code[j].strip().startswith("#["):
            j += 1
        if j < len(code) and code[j].rstrip().endswith(";"):
            end = j
        else:
            end = j
            while end < len(code) and not code[end].startswith(indent + "}"):
                end += 1
        inside.update(range(start, end + 1))
        k = end + 1
    return inside


def sleep_lines(path: pathlib.Path, relative: str) -> list[int]:
    text = path.read_text(encoding="utf-8", errors="replace")
    if relative.endswith(".py"):
        code, counted = python_code(text), None
    else:
        code = rust_code(text)
        counted = None if "/tests/" in relative else cfg_test_lines(code)
    found = []
    for index, line in enumerate(code):
        if counted is not None and index not in counted:
            continue
        for match in SLEEP_CALL.finditer(line):
            if not DECLARATION.search(line[: match.start()]):
                found.append(index + 1)
    return found


def test_files(root: pathlib.Path) -> list[str]:
    files = [p for p in (root / "e2e").rglob("*.py")]
    files += [p for p in (root / "crates").rglob("*.rs") if "target" not in p.relative_to(root).parts]
    return sorted(p.relative_to(root).as_posix() for p in files if p.is_file())


def main(argv: list[str]) -> int:
    root = pathlib.Path(__file__).resolve().parents[1]
    write = False
    args = list(argv)
    while args:
        arg = args.pop(0)
        if arg == "--root" and args:
            root = pathlib.Path(args.pop(0)).resolve()
        elif arg == "--write":
            write = True
        else:
            print(__doc__.split("Usage:")[1].strip(), file=sys.stderr)
            return 2

    lines = {rel: sleep_lines(root / rel, rel) for rel in test_files(root)}
    counts = {rel: len(found) for rel, found in lines.items() if found}
    baseline_path = root / BASELINE
    try:
        baseline = json.loads(baseline_path.read_text())
    except FileNotFoundError:
        baseline = None
    total = sum(counts.values())

    if write:
        if baseline is not None and total > sum(baseline.values()):
            print(f"test sleeps: {total} is above the baseline's {sum(baseline.values())}; "
                  f"raise a file's count by hand, with the reason in the pull request")
            return 1
        baseline_path.write_text(json.dumps(counts, indent=2, sort_keys=True) + "\n")
        print(f"test sleeps: wrote {BASELINE.as_posix()} ({total} in {len(counts)} files)")
        return 0

    if baseline is None:
        print(f"test sleeps: {BASELINE.as_posix()} is missing; run with --write")
        return 1
    grew = {rel: n for rel, n in counts.items() if n > baseline.get(rel, 0)}
    if total > sum(baseline.values()):
        print("test sleeps: these files sleep more than the baseline allows. Wait on a signal instead:")
        for rel in sorted(grew):
            where = ", ".join(f"{rel}:{line}" for line in lines[rel])
            print(f"  {rel}: {grew[rel]} (baseline {baseline.get(rel, 0)}) at {where}")
        return 1
    if counts != baseline:
        print(f"test sleeps: the counts ({total}) no longer match {BASELINE.as_posix()} "
              f"({sum(baseline.values())}); run with --write to record them")
        return 1
    print(f"test sleeps: {total} in {len(counts)} files, as the baseline holds")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
