"""Run the local debug CLI in a disposable, scripted workspace."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    root = Path(__file__).resolve().parents[1]
    if not (sys.stdin.isatty() and sys.stdout.isatty()):
        sys.exit("Run this demo in an interactive terminal.")
    binary = root / "target" / "debug" / ("axio.exe" if os.name == "nt" else "axio")
    if not binary.is_file():
        sys.exit("Build the debug binary with cargo build --locked first.")
    with tempfile.TemporaryDirectory(prefix="axio-demo-") as scratch:
        folder = Path(scratch)
        work = folder / "work"
        work.mkdir()
        (work / "retry.rs").write_text(
            "while retries <= limit {\n    retry();\n}\n", encoding="utf-8", newline="\n"
        )
        (work / "notes.txt").write_text("Allow three retries.\n", encoding="utf-8")
        env = {
            k: os.environ[k]
            for k in ("PATH", "TERM", "COLORTERM", "NO_COLOR", "LANG", "LC_ALL", "SystemRoot")
            if k in os.environ
        }
        env.update(
            AXIO_DIR=str(folder / "data"),
            HOME=scratch,
            USERPROFILE=scratch,
            AXIO_DEV_SCRIPT=str(root / "tests" / "fixtures" / "terminal-demo.json"),
        )
        print("Offline demo · Try /appearance, then send a prompt. F3 inspects the result.", flush=True)
        return subprocess.run([binary], cwd=work, env=env, check=False).returncode


if __name__ == "__main__":
    sys.exit(main())
