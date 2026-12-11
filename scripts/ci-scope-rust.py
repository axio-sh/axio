"""Whether a Rust change touches platform-specific code.

Usage: ci-scope-rust.py <base> <head> <path>

Exits 0 when a changed line, on either side of the change, lies in a
platform region, 1 when none does, and 2 when git fails. A region starts at
a line naming a platform (#[cfg(unix)], cfg!(windows), target_os,
std::env::consts::OS, ...) and runs to the end of the item or block that
line opens: rustfmt puts the closing brace at the line's own indentation.
"""
import re
import subprocess
import sys

PLATFORM = re.compile(r"cfg!?\(.*\b(target_os|target_family|target_vendor|unix|windows)\b|std::env::consts|consts::(OS|FAMILY)")


def git(*args):
    r = subprocess.run(["git", *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(2)
    return r.stdout


def show(rev, path):
    r = subprocess.run(["git", "show", f"{rev}:{path}"], capture_output=True, text=True)
    return r.stdout.splitlines() if r.returncode == 0 else []


def regions(lines):
    """Line numbers (1-based) inside a platform region."""
    inside = set()
    for i, line in enumerate(lines):
        if not PLATFORM.search(line):
            continue
        indent = len(line) - len(line.lstrip())
        end = i
        # An attribute or a condition opens the item or block that follows;
        # it ends at the first later line at the same indentation that closes
        # it, or at the first line ending a statement when nothing opens.
        depth_open = False
        for j in range(i, len(lines)):
            text = lines[j]
            stripped = text.strip()
            if j > i and stripped and (len(text) - len(text.lstrip())) <= indent and stripped.startswith(("}", ")", "]")):
                end = j
                break
            if "{" in text:
                depth_open = True
            if not depth_open and stripped.endswith((";", ",")) and j > i:
                end = j
                break
            if j > i and stripped and (len(text) - len(text.lstrip())) < indent:
                end = j - 1
                break
            end = j
        inside.update(range(i + 1, end + 2))
    return inside


def main():
    base, head, path = sys.argv[1:4]
    diff = git("diff", "-U0", "--no-renames", base, head, "--", path)
    old_lines, new_lines = set(), set()
    for m in re.finditer(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", diff, re.M):
        a, b = int(m.group(1)), int(m.group(2) or 1)
        c, d = int(m.group(3)), int(m.group(4) or 1)
        old_lines.update(range(a, a + b) if b else {a, a + 1})
        new_lines.update(range(c, c + d) if d else {c, c + 1})
    if old_lines & regions(show(base, path)) or new_lines & regions(show(head, path)):
        return 0
    return 1


sys.exit(main())
