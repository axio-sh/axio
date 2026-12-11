"""Fail if an e2e script uses an http.server or socketserver server class
without importing loopback first (see e2e/loopback.py). Names are resolved
through imports, so aliases and attribute access are found too."""
import ast
import pathlib
import sys

MODULES = {"http.server", "socketserver"}
slow = []
for path in sorted(pathlib.Path(sys.argv[1]).glob("*.py")):
    if path.name == "loopback.py":
        continue
    tree = ast.parse(path.read_text(encoding="utf-8"), str(path))
    modules, classes, loopback = set(), set(), None
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for a in node.names:
                if a.name in MODULES:
                    modules.add(a.asname or a.name)
                if a.name == "loopback" and node.col_offset == 0:
                    loopback = min(loopback or node.lineno, node.lineno)
        elif isinstance(node, ast.ImportFrom) and node.module in MODULES:
            for a in node.names:
                if a.name.endswith("Server"):
                    classes.add(a.asname or a.name)
    first = None
    for node in ast.walk(tree):
        name = None
        if isinstance(node, ast.Name) and node.id in classes:
            name = node.id
        elif isinstance(node, ast.Attribute) and node.attr.endswith("Server"):
            base = ast.unparse(node.value)
            if base in modules:
                name = node.attr
        if name:
            first = min(first or node.lineno, node.lineno)
    if first and (loopback is None or loopback > first):
        slow.append(f"{path}:{first}")
print(" ".join(slow))
