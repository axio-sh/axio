"""Run the same offline checks in CI and release rehearsal."""
import os
import pathlib
import subprocess
import sys
import tempfile

if sys.platform.startswith("linux"):
    subprocess.run(["cargo", "fmt", "--all", "--", "--check"], check=True)
subprocess.run(["cargo", "clippy", "--locked", "--workspace", "--all-targets",
                "--", "-D", "warnings"], check=True)

with tempfile.TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as root:
    env = dict(os.environ, TMPDIR=root, TEMP=root, TMP=root)
    result = subprocess.run(["cargo", "test", "--locked", "--workspace"], env=env)
    if result.returncode == 0:
        # The live check's offline tests, with the axio the tests built.
        axio = "target/debug/axio" + (".exe" if os.name == "nt" else "")
        result = subprocess.run(
            [sys.executable, "-B", "-m", "unittest", "discover", "-s", "scripts"],
            env=dict(env, AXIO_LIVE_TEST_BINARY=axio),
        )
    leftovers = sum(1 for _ in pathlib.Path(root).iterdir())
    if leftovers:
        raise SystemExit(f"Test run left {leftovers} temporary entries behind.")
    result.check_returncode()
