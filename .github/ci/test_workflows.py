"""Keep the merge checks distinct from optional measurements."""
import os
import re
import runpy
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

WORKFLOWS = Path(__file__).resolve().parents[1] / "workflows"


def workflow(name):
    return (WORKFLOWS / name).read_text(encoding="utf-8")


def jobs(text):
    """Each job's lines, keyed by its id."""
    parts = re.split(r"(?m)^  ([\w-]+):\n", text.split("\njobs:\n", 1)[1])
    return dict(zip(parts[1::2], parts[2::2]))


def step(job, name):
    """One named step's lines."""
    return re.split(r"(?m)^      - ", job.split(f"      - name: {name}\n", 1)[1], maxsplit=1)[0]


class WorkflowTests(unittest.TestCase):
    def test_workflows_are_pinned_uncached_and_only_the_release_job_writes(self):
        self.assertEqual({p.name for p in WORKFLOWS.iterdir()},
                         {"ci.yml", "resume.yml", "rehearse.yml", "release.yml"})
        for path in WORKFLOWS.iterdir():
            text = workflow(path.name)
            self.assertIn("\npermissions:\n  contents: read\n", text)
            writers = {name for name, job in jobs(text).items() if re.search(r":\s*write\b", job)}
            self.assertEqual(writers, {"release"} if path.name == "release.yml" else set())
            self.assertEqual(len(re.findall(r":\s*write\b", text)), len(writers))
            for name in writers:
                self.assertIn("    permissions:\n      contents: write\n", jobs(text)[name])
            for action in re.findall(r"uses: (\S+)", text):
                self.assertRegex(action, r"@[0-9a-f]{40}$")
            self.assertEqual(text.count("actions/checkout@"), text.count("persist-credentials: false"))
            self.assertNotIn("actions/cache", text)
            self.assertNotRegex(text, r"(?m)^\s+cache:")
            self.assertNotIn("pull_request_target", text)

    def test_pr_checks_keep_their_names_and_only_linux_checks_docs(self):
        ci = workflow("ci.yml")
        self.assertIn("  pull_request:", ci)
        self.assertIn("  schedule:", ci)
        self.assertNotIn("  push:", ci)
        self.assertNotIn("labeled", ci)
        self.assertNotIn("continue-on-error", ci)
        self.assertNotIn("size.py", ci)
        self.assertNotIn("allocations.py", ci)
        for os in ("ubuntu", "windows", "macos"):
            job = ci.split(f"name: check ({os}-latest)\n")[1].split("\n\n")[0]
            self.assertIn(f"runs-on: {os}-latest", job)
            self.assertIn("python -B .github/ci/verify.py", job)
            self.assertIn("!cancelled()", job)
            self.assertIn("needs.classify.outputs.docs != 'true'", job)
        self.assertEqual(ci.count("changes.py report"), 1)
        self.assertEqual(ci.count("privacy.py"), 1)

    def test_desktop_has_separate_native_linux_and_windows_checks(self):
        job = jobs(workflow("ci.yml"))["desktop"]
        self.assertIn("os: [ubuntu-latest, windows-latest]", job)
        self.assertIn("shell: bash", job)
        self.assertIn("./desktop/check.sh --voice-local", job)
        self.assertIn("./desktop/fetch.sh", job)

    def test_linux_window_check_requires_a_real_rendered_editor(self):
        job = jobs(workflow("ci.yml"))["desktop"]
        self.assertIn("mesa-vulkan-drivers", job)
        self.assertIn("xvfb-run -a ./desktop/check.sh --window", job)
        gate = (WORKFLOWS.parents[1] / "desktop/check.sh").read_text(encoding="utf-8")
        self.assertIn("--features window-trial", gate)
        self.assertIn("--window-trial", gate)
        self.assertIn("Window trial passed.", gate)

    def test_linux_audio_checks_use_generated_speech_without_a_microphone(self):
        job = jobs(workflow("ci.yml"))["desktop"]
        for arg in ["libspeexdsp1", "espeak-ng", "AXIO_SPEEXDSP", "AXIO_ESPEAK_NG", "libsdl2-2.0-0", "AXIO_SDL2"]:
            self.assertIn(arg, job)
        self.assertNotIn("AXIO_VOICE_SOURCE=microphone", job)
        gate = (WORKFLOWS.parents[1] / "desktop/check.sh").read_text(encoding="utf-8")
        self.assertIn("--features audio-fixtures", gate)
        self.assertIn("SDL_AUDIODRIVER=dummy", gate)
        self.assertIn("local::duplex::fixture", gate)

    def test_desktop_is_verified_on_macos_without_changing_cli_builds(self):
        ci = jobs(workflow("ci.yml"))
        self.assertIn("fetch-depth: 2", ci["macos"])
        self.assertIn("git diff --quiet HEAD^1 HEAD -- desktop/", ci["macos"])
        self.assertIn("./desktop/fetch.sh", ci["macos"])
        self.assertIn("./desktop/check.sh", ci["macos"])
        self.assertLess(ci["macos"].index("./desktop/fetch.sh"),
                        ci["macos"].index("./desktop/check.sh"))
        for other in ("linux", "windows"):
            self.assertNotIn("desktop/check.sh", ci[other])

    @unittest.skipUnless(os.name == "posix", "requires Unix shell scripts")
    def test_desktop_fetch_prepares_apple_shader_metadata(self):
        # The shader build looks up GPUI from the published Apple crate.
        # A host-only fetch of the app misses part of that crate's lockfile.
        with tempfile.TemporaryDirectory() as tmp:
            tools = Path(tmp)
            cargo = tools / "cargo"
            cargo.write_text("""#!/bin/sh
echo "$PWD: cargo $*" >> "$CALLS"
if [ "$1" = metadata ] && [ "$5" = --manifest-path ]; then
    [ "$#" = 6 ] && [ "$6" = "/test crate/Cargo.toml" ] || exit 1
fi
if [ "$1" = metadata ]; then
    echo '{"packages":[{"name":"gpui"},{"name":"gpui_platform_apple","manifest_path":"/test crate/Cargo.toml"}]}'
fi
""")
            rustc = tools / "rustc"
            rustc.write_text("#!/bin/sh\necho 'host: aarch64-apple-darwin'\n")
            for tool in (cargo, rustc):
                tool.chmod(0o755)
            calls = tools / "calls"
            root = WORKFLOWS.parents[1]
            env = dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"], CALLS=str(calls))
            subprocess.run(["./desktop/fetch.sh"], cwd=root, check=True, env=env)
            lines = calls.read_text().splitlines()
            for folder in (root, root / "desktop"):
                self.assertIn(f"{folder}: cargo fetch --locked --target aarch64-apple-darwin", lines)
            self.assertEqual(lines[-1], f"{root}/desktop: cargo metadata --locked --format-version 1 "
                                        "--manifest-path /test crate/Cargo.toml")

    def test_measurements_are_nightly_or_manual_only(self):
        timing = workflow("resume.yml")
        self.assertIn("  schedule:", timing)
        self.assertIn("  workflow_dispatch:", timing)
        self.assertNotIn("  push:", timing)
        self.assertNotIn("pull_request", timing)
        self.assertNotIn("check (", timing)
        self.assertIn("os: [ubuntu-latest, macos-latest, windows-latest]", timing)
        for item in ("session::tests::resuming_a_thousand_turns", "size.py", "allocations.py"):
            self.assertIn(item, timing)

    def test_rehearsal_requires_all_three_platforms_before_packaging(self):
        text = workflow("rehearse.yml")
        self.assertIn("if: github.ref == 'refs/heads/main'", text)
        self.assertNotIn("continue-on-error", text)
        for os in ("ubuntu", "macos", "windows"):
            self.assertIn(f"- os: {os}-latest", text)
        self.assertLess(text.index("python -B .github/ci/verify.py"), text.index("rehearse.py build"))

    def test_release_runs_only_from_a_dispatch_on_main(self):
        text = workflow("release.yml")
        trigger = text.split("\non:\n", 1)[1].split("\npermissions:\n", 1)[0]
        self.assertEqual(re.findall(r"(?m)^  (\S+):", trigger), ["workflow_dispatch"])
        self.assertRegex(trigger, r"\n      tag:\n(        .+\n)*        required: true\n")
        parts = jobs(text)
        self.assertEqual(list(parts), ["preflight", "build", "release"])
        # The first job runs from any ref so that a wrong one fails loudly.
        self.assertNotRegex(parts["preflight"], r"(?m)^    if:")
        self.assertIn("run: python3 -B scripts/release.py check\n", parts["preflight"])
        for name, before in (("build", "preflight"), ("release", "build")):
            self.assertIn(f"    needs: {before}\n    if: github.ref == 'refs/heads/main'\n",
                          parts[name])
        self.assertNotRegex(text, r"always\(\)|cancelled\(\)|continue-on-error")

    def test_release_checks_the_tag_before_building_and_again_before_the_draft(self):
        text = workflow("release.yml")
        # The tag reaches scripts only through the environment, never as shell text.
        self.assertEqual(text.count("${{ inputs.tag }}"), 3)
        self.assertEqual(text.count("          TAG: ${{ inputs.tag }}\n"), 3)
        parts = jobs(text)
        for job, name in ((parts["preflight"], "Check the branch, tag, release and notes"),
                          (parts["release"], "Check the tag and release again and write the notes")):
            check = step(job, name)
            self.assertIn("GH_TOKEN: ${{ github.token }}", check)
            self.assertIn("scripts/release.py check", check)
        release = parts["release"]
        order = [release.index(command) for command in (
            "rehearse.py index candidate", "release.py check --notes", "gh release create")]
        self.assertEqual(order, sorted(order))

    def test_release_creates_only_a_draft_prerelease_of_the_built_commit(self):
        text = workflow("release.yml")
        create = step(jobs(text)["release"], "Create a draft prerelease of this commit")
        command = " ".join(create.split("run: |", 1)[1].replace("\\\n", " ").split())
        for part in ('gh release create "$TAG"', "--draft", "--prerelease",
                     '--target "$GITHUB_SHA"', '--notes-file "$RUNNER_TEMP/notes"',
                     "candidate/axio-*.tar.gz", "candidate/axio-*.zip", "candidate/SHA256SUMS"):
            self.assertIn(part, command)
        self.assertEqual(text.count("gh release"), 1)
        self.assertNotRegex(text, r"git (tag|push)|--latest|draft=false|make_latest")

    def test_release_builds_and_checks_exactly_as_the_rehearsal_does(self):
        rehearsal = workflow("rehearse.yml")
        shared = rehearsal[rehearsal.index("    if: github.ref"):
                           rehearsal.index("      - name: Measure terminal latency offline")]
        text = workflow("release.yml")
        parts = jobs(text)
        self.assertIn(shared, parts["build"])
        self.assertNotIn("terminal_latency", text)
        keep = step(parts["build"], "Keep the archive and its build record")
        self.assertIn("name: axio-${{ matrix.target }}-attempt-${{ github.run_attempt }}\n", keep)
        self.assertIn("path: candidate/\n", keep)
        self.assertIn("if-no-files-found: error\n", keep)
        fetch = step(parts["release"], "Download this attempt's archives and build records")
        self.assertIn("pattern: axio-*-attempt-${{ github.run_attempt }}\n", fetch)
        self.assertIn("merge-multiple: true\n", fetch)
        self.assertIn("runs-on: ubuntu-latest\n", parts["release"])

    def test_release_never_signs_or_claims_a_signature(self):
        scripts = WORKFLOWS.parents[1] / "scripts"
        for text in (workflow("release.yml"), workflow("rehearse.yml"),
                     (scripts / "release.py").read_text(encoding="utf-8")):
            self.assertNotRegex(text.lower().replace("unsigned", ""),
                                r"sign|notari[sz]|gpg|attest|certificate")

    def test_local_and_hosted_rust_checks_match(self):
        script = WORKFLOWS.parent / "ci" / "verify.py"
        local = (WORKFLOWS.parents[1] / "scripts/check.sh").read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as parent, \
                patch.dict(os.environ, RUNNER_TEMP=parent), \
                patch("sys.platform", "linux"), patch("subprocess.run") as run:
            run.return_value.returncode = 0
            runpy.run_path(str(script))
        commands = [call.args[0] for call in run.call_args_list]
        rust = [" ".join(args) for args in commands if args[0] == "cargo"]
        self.assertEqual(rust, re.findall(r"^step .*? (cargo .+)$", local, re.M))
        self.assertEqual([cmd.split()[1] for cmd in rust], ["fmt", "clippy", "test"])
        self.assertEqual(commands[-1][-3:], ["discover", "-s", "scripts"])
