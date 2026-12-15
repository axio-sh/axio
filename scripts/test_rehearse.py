"""Synthetic archives only. Hosted jobs exercise the actual binaries."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import rehearse


class Rehearsal(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.out = self.root / "out"
        self.file = self.root / "binary"
        self.file.write_bytes(b"fixture")
        self.file.chmod(0o644)
        self.sha = "a" * 40

    def package(self, target, sha=None):
        return rehearse.package(self.file, self.out, target, sha or self.sha)

    def test_all_three_archives_round_trip_and_match_the_index(self):
        for target in rehearse.TARGETS:
            archive = self.package(target)
            binary = rehearse.unpack(archive, self.root / target, target)
            self.assertEqual(binary.read_bytes(), b"fixture")
            self.assertEqual(binary.name, "axio.exe" if target.startswith("x86_64-pc") else "axio")
        rehearse.index(self.out, self.sha)
        result = json.loads((self.out / "release.json").read_text())
        self.assertEqual(result["repository"], "umbral-au/axio")
        self.assertEqual(result["tag"], "v0.1.0-alpha.1")
        self.assertEqual(result["commit"], self.sha)
        self.assertEqual(result["status"], "unsigned-rehearsal")
        self.assertEqual(len(result["assets"]), 3)
        for line in (self.out / "SHA256SUMS").read_text().splitlines():
            digest, name = line.split()
            self.assertEqual(digest, rehearse.digest(self.out / name))

    def test_checksums_are_in_the_sha256sum_format(self):
        for target in rehearse.TARGETS:
            self.package(target)
        rehearse.index(self.out, self.sha)
        names = [rehearse.filename(target) for target in rehearse.TARGETS]
        expected = "".join(f"{rehearse.digest(self.out / name)}  {name}\n" for name in names)
        self.assertEqual((self.out / "SHA256SUMS").read_bytes(), expected.encode("ascii"))
        tool = shutil.which("sha256sum") or shutil.which("shasum")
        if tool:
            algorithm = ["-a", "256"] if Path(tool).stem == "shasum" else []
            subprocess.run([tool, *algorithm, "--check", "SHA256SUMS"], cwd=self.out,
                           check=True, capture_output=True)

    def smoke(self, target, fault=None):
        calls = []
        suffix = Path(rehearse.TARGETS[target]).suffix

        def run(argv, *, env, **kwargs):
            binary, *args = argv
            calls.append((binary.name, args))
            self.assertEqual(binary.read_bytes(), b"fixture")
            home = Path(env["HOME"])
            self.assertEqual(env["USERPROFILE"], str(home))
            self.assertNotEqual(Path(kwargs["cwd"]), home)
            self.assertNotIn("OPENAI_API_KEY", env)
            self.assertIn("AXIO_DEV_SCRIPT", env)
            if args == ["config", "get", "model", "--json"]:
                settings = Path(env["AXIO_DIR"]) / "user-settings.json"
                model = json.loads(settings.read_text(encoding="utf-8"))["model"]
                if fault == "wrong_settings" and binary.stem == "axio-alpha":
                    model = "openai:other"
                if fault == "ignored_switch":
                    model = "openai:trial"
                if fault == "wrong_recovery" and binary.stem == "axio":
                    model = "openai:other"
                if fault == "extra_data" and model == "openai:other":
                    (settings.parent / "sessions").mkdir()
                if fault == "modified_settings":
                    settings.write_bytes(settings.read_bytes() + b"\n")
                layer = "environment" if fault == "wrong_layer" else "user"
                output = json.dumps(dict(key="model", value=model, layer=layer))
            elif args == ["--version"]:
                output = f"axio {rehearse.VERSION} ({self.sha})"
            elif args == ["--help"]:
                output = "Usage: axio " if fault == "wrong_channel" else f"Usage: {binary.stem} "
            else:
                output = "Hello from the script.\n"
                data = Path(env["AXIO_DIR"])
                self.assertNotEqual(data, home / ".axio")
                logs = data / "sessions"
                logs.mkdir(parents=True, exist_ok=True)
                log = logs / "one.jsonl"
                if "--continue" in args:
                    self.assertTrue(log.exists())
                    if args[-1] == "recovered":
                        self.assertEqual(binary.name, "axio" + suffix)
                        self.assertFalse((home / ".cargo" / "bin" / ("axio-alpha" + suffix)).exists())
                        if fault == "lost_history":
                            log.write_bytes(b"")
                    else:
                        self.assertEqual(binary.name, "axio-alpha" + suffix)
                    for name in ("axio", "ax"):
                        self.assertTrue((home / ".cargo" / "bin" / (name + suffix)).is_file())
                    if fault == "replace":
                        (binary.parent / ("ax" + suffix)).write_bytes(b"changed")
                    if fault == "legacy":
                        (home / ".axio" / "extra").touch()
                    if fault == "truncate":
                        log.write_bytes(b"")
                    if fault == "wrong_prompt":
                        args[-1] = "unexpected"
                    if fault == "failed_resume":
                        output = "unexpected reply"
                    if fault == "split":
                        log = logs / "two.jsonl"
                with log.open("a", encoding="utf-8") as stream:
                    print(json.dumps(dict(kind="prompt", body=dict(text=args[-1]))), file=stream)
            return rehearse.subprocess.CompletedProcess(argv, 0, stdout=output)

        with patch.dict(rehearse.os.environ, OPENAI_API_KEY="synthetic"), \
                patch.object(rehearse.subprocess, "run", side_effect=run):
            archive = self.package(target)
            if fault == "different_build":
                self.file.write_bytes(b"other build")
            evidence = rehearse.smoke(archive, target, self.sha, self.file)
        self.assertEqual(evidence["status"], "unsigned-rehearsal")
        self.assertEqual(evidence["version"], rehearse.VERSION)
        self.assertEqual(evidence["archive"], rehearse.record(archive, target, self.sha))
        self.assertEqual(evidence["executable"], {
            "bytes": self.file.stat().st_size,
            "sha256": rehearse.digest(self.file),
        })
        self.assertNotIn(str(self.root), json.dumps(evidence))
        self.assertIn(("axio-alpha" + suffix, ["config", "get", "model", "--json"]), calls)
        self.assertIn(("axio-alpha" + suffix, ["ask", "--continue", "again"]), calls)
        self.assertIn(("axio" + suffix, ["ask", "--continue", "recovered"]), calls)

    def test_renamed_candidate_continues_beside_existing_commands(self):
        for target in rehearse.TARGETS:
            with self.subTest(target=target):
                self.smoke(target)

    def test_rehearsal_detects_wrong_or_modified_user_settings(self):
        for fault in ("wrong_settings", "modified_settings", "ignored_switch",
                      "wrong_layer", "wrong_recovery", "extra_data"):
            with self.subTest(fault=fault), self.assertRaisesRegex(ValueError, "user settings"):
                self.smoke(next(iter(rehearse.TARGETS)), fault)

    def test_rehearsal_rejects_replacement_data_changes_and_split_sessions(self):
        failures = {
            "wrong_channel": "launcher help",
            "replace": "existing commands",
            "legacy": "existing commands",
            "split": "original session",
            "truncate": "original session",
            "lost_history": "original session",
            "wrong_prompt": "unexpected prompt history",
            "failed_resume": "offline continuation failed",
            "different_build": "packaged executable differs",
        }
        for fault, reason in failures.items():
            with self.subTest(fault=fault), self.assertRaisesRegex(ValueError, reason):
                self.smoke(next(iter(rehearse.TARGETS)), fault)

    def test_interrupted_extraction_is_left_alone_and_a_fresh_retry_works(self):
        for target, name in rehearse.TARGETS.items():
            with self.subTest(target=target):
                archive = self.package(target)
                partial = self.root / target
                partial.mkdir()
                (partial / name).write_bytes(b"incomplete")
                with self.assertRaises(FileExistsError):
                    rehearse.unpack(archive, partial, target)
                self.assertEqual((partial / name).read_bytes(), b"incomplete")
                rehearse.verify(self.out, target, self.sha)
                retry = rehearse.unpack(archive, self.root / (target + "-retry"), target)
                self.assertEqual(retry.read_bytes(), self.file.read_bytes())

    def test_missing_mixed_or_modified_archives_cannot_be_indexed(self):
        a, b, c = rehearse.TARGETS
        archive = self.package(a)
        self.package(b)
        with self.assertRaises(ValueError):
            rehearse.index(self.out, self.sha)
        self.package(c, "b" * 40)
        with self.assertRaises(ValueError):
            rehearse.index(self.out, self.sha)
        self.package(c)
        archive.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            rehearse.index(self.out, self.sha)
        self.assertFalse((self.out / "release.json").exists())

    def test_unapproved_target_and_revision_are_rejected(self):
        for target, sha in [("unknown", self.sha), (next(iter(rehearse.TARGETS)), "main")]:
            with self.assertRaises(ValueError):
                self.package(target, sha)

    def test_each_workspace_member_has_the_release_version(self):
        manifest = rehearse.tomllib.loads((rehearse.ROOT / "Cargo.toml").read_text(encoding="utf-8"))
        for member in manifest["workspace"]["members"]:
            with self.subTest(member=member):
                source = (rehearse.ROOT / member / "Cargo.toml").read_text(encoding="utf-8")
                self.assertEqual(rehearse.tomllib.loads(source)["package"]["version"], rehearse.VERSION)

    def test_hosted_rehearsal_keeps_executables_on_the_build_host(self):
        workflow = (rehearse.ROOT / ".github/workflows/rehearse.yml").read_text(encoding="utf-8")
        self.assertNotIn("upload-artifact", workflow)
        self.assertNotIn("download-artifact", workflow)
        self.assertNotIn("actions/cache", workflow)
        self.assertIn("scripts/rehearse.py build", workflow)
        for target in rehearse.TARGETS:
            self.assertEqual(workflow.count(f"target: {target}"), 1)

    def test_each_host_rejects_archive_changes_after_packaging(self):
        target = next(iter(rehearse.TARGETS))
        archive = self.package(target)
        archive.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "candidate mismatch"):
            rehearse.verify(self.out, target, self.sha)
