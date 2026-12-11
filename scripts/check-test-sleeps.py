"""Keep the sleeps in Axio's tests from growing.

A test should wait on a signal (a line of output, a file, a closed pipe), not
on a sleep: a sleep is either too short on a slow runner, which makes a flaky
test, or too long everywhere, which makes a slow one. The tests still sleep in
places, so this check holds the number where it is and lets it only go down.

Test code is every Python file under e2e/, every Rust file under a crate's
tests/ folder, and in the other Rust files under crates/ each item a cfg on
`test` gates (`#[cfg(test)]`, `#[cfg(all(test, unix))]`), including a module
declared out of line (`#[cfg(test)] mod tests;`) and its files. A sleep is a
call of `sleep(...)`, such as `time.sleep(0.1)` or `thread::sleep(d)`, or of
a name it is imported as (`sleep as nap`), outside comments and strings; the
call may break its line before the `(`. A function's own `def sleep` or
`fn sleep` is not one.

Not counted: `sleep` run by a shell (a helper script, or a command string a
test hands to bash), and, on Python before 3.12, a call inside an f-string.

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

import bisect
import io
import json
import pathlib
import re
import sys
import tokenize

BASELINE = pathlib.Path("scripts") / "test-sleep-baseline.json"
DECLARATION = re.compile(r"\b(?:fn|def)\s+$")
CFG = re.compile(r"^(\s*)#\[cfg\(")
ALIAS = re.compile(r"\bsleep\s+as\s+([A-Za-z_][A-Za-z0-9_]*)")
OUT_OF_LINE_MOD = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;")
PATH_ATTR = re.compile(r'#\[path\s*=\s*"([^"]+)"\]')


def is_test_cfg(condition: str) -> bool:
    """`test`, `all(test, unix)` and the like; not `not(test)`."""
    without_not = re.sub(r"not\s*\(\s*test\s*\)", "", condition)
    return re.search(r"\btest\b", without_not) is not None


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


def cfg_test_items(code: list[str]) -> tuple[set[int], list[str]]:
    """The 0-based lines of each item a cfg on `test` gates (`#[cfg(test)]`,
    `#[cfg(all(test, unix))]`): from the attribute to the item's `;`, or to
    the `}` at the attribute's indentation. Also the module files such an
    item declares out of line (`mod tests;`, or its `#[path]`)."""
    inside: set[int] = set()
    modules: list[str] = []
    k = 0
    while k < len(code):
        match = CFG.match(code[k])
        if not match:
            k += 1
            continue
        # The attribute can span lines; it ends at the line closing `)]`.
        attr_end = k
        while attr_end < len(code) - 1 and not code[attr_end].rstrip().endswith(")]"):
            attr_end += 1
        condition = " ".join(code[k : attr_end + 1])
        if not is_test_cfg(condition):
            k = attr_end + 1
            continue
        indent, start = match.group(1), k
        j = attr_end + 1
        attrs = condition
        while j < len(code) and code[j].strip().startswith("#["):
            attrs += code[j]
            j += 1
        if j < len(code) and code[j].rstrip().endswith(";"):
            end = j
            declared = OUT_OF_LINE_MOD.match(code[j])
            if declared:
                path = PATH_ATTR.search(attrs)
                modules.append(path.group(1) if path else declared.group(1))
        else:
            end = j
            while end < len(code) and not code[end].startswith(indent + "}"):
                end += 1
        inside.update(range(start, end + 1))
        k = end + 1
    return inside, modules


def module_files(relative: str, declared: str) -> list[str]:
    """Where an out-of-line module `mod <declared>;` in `relative` lives: its
    file, and the folder that holds its own submodules."""
    source = pathlib.PurePosixPath(relative)
    if declared.endswith(".rs"):
        file = source.parent / declared
        return [file.as_posix(), file.with_suffix("").as_posix() + "/"]
    folder = source.parent if source.name in ("lib.rs", "main.rs", "mod.rs") else source.with_suffix("")
    return [(folder / f"{declared}.rs").as_posix(), (folder / declared).as_posix() + "/"]


def code_of(path: pathlib.Path, relative: str) -> list[str]:
    text = path.read_text(encoding="utf-8", errors="replace")
    return python_code(text) if relative.endswith(".py") else rust_code(text)


def sleep_lines(code: list[str], counted: set[int] | None) -> list[int]:
    """The line of each sleep call, counting only `counted` lines when given.
    A call may break its line before the `(`, and may use a name imported
    `as` another (`from time import sleep as nap`)."""
    names = {"sleep", *ALIAS.findall("\n".join(code))}
    call = re.compile(r"(?<![A-Za-z0-9_])(" + "|".join(sorted(names)) + r")(?:\s|\\\n)*\(")
    starts = [0]
    for line in code:
        starts.append(starts[-1] + len(line) + 1)
    text = "\n".join(code)
    found = []
    for match in call.finditer(text):
        index = bisect.bisect_right(starts, match.start()) - 1
        if counted is not None and index not in counted:
            continue
        if not DECLARATION.search(text[starts[index] : match.start()]):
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

    files = test_files(root)
    code = {rel: code_of(root / rel, rel) for rel in files}
    gated: dict[str, set[int]] = {}
    test_modules: list[str] = []
    for rel in files:
        if rel.endswith(".rs") and "/tests/" not in rel:
            gated[rel], modules = cfg_test_items(code[rel])
            test_modules += [m for d in modules for m in module_files(rel, d)]
    whole = lambda rel: not rel.endswith(".rs") or "/tests/" in rel or any(
        rel == m or (m.endswith("/") and rel.startswith(m)) for m in test_modules
    )
    lines = {rel: sleep_lines(code[rel], None if whole(rel) else gated[rel]) for rel in files}
    counts = {rel: len(found) for rel, found in lines.items() if found}
    baseline_path = root / BASELINE
    try:
        baseline = json.loads(baseline_path.read_text())
    except FileNotFoundError:
        baseline = None
    except (OSError, ValueError) as error:
        print(f"test sleeps: {BASELINE.as_posix()} is not a JSON object of file counts: {error}")
        return 1
    if baseline is not None and not (
        isinstance(baseline, dict) and all(isinstance(k, str) and type(v) is int for k, v in baseline.items())
    ):
        print(f"test sleeps: {BASELINE.as_posix()} is not a JSON object of file counts")
        return 1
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
