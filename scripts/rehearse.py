"""Package unsigned alpha candidates for inspection only. Never publishes."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
TARGETS = {
    "aarch64-apple-darwin": "axio",
    "x86_64-unknown-linux-gnu": "axio",
    "x86_64-pc-windows-msvc": "axio.exe",
}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def filename(target):
    extension = "zip" if target.endswith("msvc") else "tar.gz"
    return f"axio-{VERSION}-{target}.{extension}"


def record(archive, target, sha):
    return dict(target=target, name=archive.name, binary=TARGETS[target],
                bytes=archive.stat().st_size, sha256=digest(archive), commit=sha)


def check_revision(sha):
    if not re.fullmatch(r"[a-f0-9]{40}", sha):
        raise ValueError("expected a full commit SHA")


def package(binary, out, target, sha):
    check_revision(sha)
    if target not in TARGETS:
        raise ValueError("unsupported target")
    out.mkdir(parents=True, exist_ok=True)
    archive = out / filename(target)
    files = [(binary, TARGETS[target]), (ROOT / "LICENSE", "LICENSE")]
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
            for source, name in files:
                bundle.write(source, name)
    else:
        with tarfile.open(archive, "w:gz") as bundle:
            for source, name in files:
                info = bundle.gettarinfo(str(source), name)
                info.uid = info.gid = 0
                info.mode = 0o755 if name == TARGETS[target] else 0o644
                info.uname = info.gname = ""
                with source.open("rb") as stream:
                    bundle.addfile(info, stream)
    (out / f"{target}.json").write_text(json.dumps(record(archive, target, sha)), encoding="utf-8")
    return archive


def unpack(archive, folder, target):
    folder.mkdir()
    name = TARGETS[target]
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as bundle:
            names = bundle.namelist()
            data = bundle.read(name)
            license_bytes = bundle.read("LICENSE")
    else:
        with tarfile.open(archive, "r:gz") as bundle:
            names = bundle.getnames()
            if not all(entry.isfile() for entry in bundle) or not bundle.getmember(name).mode & 0o111:
                raise ValueError("expected regular files and an executable")
            data = bundle.extractfile(name).read()
            license_bytes = bundle.extractfile("LICENSE").read()
    if sorted(names) != ["LICENSE", name] or license_bytes != (ROOT / "LICENSE").read_bytes():
        raise ValueError("unexpected archive contents")
    path = folder / name
    path.write_bytes(data)
    path.chmod(0o755)
    return path


def snapshot(folders):
    return {path: digest(path) if path.is_file() else None
            for folder in folders for path in folder.rglob("*")}


def smoke(archive, target, sha, built):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp).resolve()
        verify(archive.parent, target, sha)
        binary = unpack(archive, root / "bin", target)
        expected = digest(built)
        if digest(binary) != expected:
            raise ValueError("packaged executable differs from build output")
        work = root / "project"
        commands = root / ".cargo" / "bin"
        old = [commands, root / ".axio", root / "old-home", work / ".axio"]
        for folder in old:
            folder.mkdir(parents=True)
        for name in ("axio", "ax"):
            (commands / (name + binary.suffix)).write_bytes(b"previous command")
        for folder in old[1:]:
            (folder / "settings.json").write_bytes(b"{}")
        (root / ".axio" / "sessions").mkdir()
        (root / ".axio" / "sessions" / "old.jsonl").write_bytes(b"previous session")
        before = snapshot(old)
        data = root / "data"
        other = root / "other data"
        profiles = {data: "openai:trial", other: "openai:other"}
        originals = {}
        for folder, model in profiles.items():
            folder.mkdir()
            path = folder / "user-settings.json"
            originals[path] = json.dumps({"model": model}).encode()
            path.write_bytes(originals[path])
        # Ship builds use native credential stores. Keep config offline and
        # ask on the scripted provider, selected before any credential lookup.
        env = {k: v for k, v in os.environ.items()
               if k.upper() in {"SYSTEMROOT", "WINDIR", "COMSPEC"}}
        env.update(HOME=str(root), USERPROFILE=str(root),
                   AXIO_HOME=str(root / "old-home"), TMP=str(root), TEMP=str(root),
                   TMPDIR=str(root), PATH=os.pathsep.join([str(commands), os.defpath]),
                   AXIO_DEV_SCRIPT=str(ROOT / "tests/fixtures/ask/answer.json"))

        def run(executable, *args, profile=data):
            return subprocess.run([executable, *args], cwd=work, check=True,
                                  env=dict(env, AXIO_DIR=str(profile)),
                                  timeout=30, stdin=subprocess.DEVNULL,
                                  capture_output=True, text=True, encoding="utf-8").stdout

        def check_settings(executable, profile):
            setting = json.loads(run(executable, "config", "get", "model", "--json",
                                     profile=profile))
            if setting.get("layer") != "user" or setting.get("value") != profiles[profile]:
                raise ValueError("wrong user settings for AXIO_DIR")

        if run(binary, "--version").strip() != f"axio {VERSION} ({sha})":
            raise ValueError("wrong version or revision")
        reply = "Hello from the script.\n"
        if "Usage: axio" not in run(binary, "--help") or run(binary, "ask", "hello") != reply:
            raise ValueError("offline smoke test failed")
        logs = list((data / "sessions").glob("*.jsonl"))
        if len(logs) != 1:
            raise ValueError("expected one isolated session")
        log = logs[0]

        def resume(executable, prompt):
            previous = log.read_bytes()
            if run(executable, "ask", "--continue", prompt) != reply:
                raise ValueError("offline continuation failed")
            if list(log.parent.glob("*.jsonl")) != logs or not log.read_bytes().startswith(previous):
                raise ValueError("continuation did not preserve the original session")

        alpha = commands / ("axio-alpha" + binary.suffix)
        binary.rename(alpha)
        if "Usage: axio-alpha " not in run(alpha, "--help"):
            raise ValueError("wrong launcher help for renamed candidate")
        check_settings(alpha, other)
        check_settings(alpha, data)
        resume(alpha, "again")
        alpha.unlink()

        # Reinstall from the same archive without reusing an extraction.
        verify(archive.parent, target, sha)
        recovered = unpack(archive, root / "recovered", target)
        if digest(recovered) != expected:
            raise ValueError("recovered executable differs from build output")
        if run(recovered, "--version").strip() != f"axio {VERSION} ({sha})":
            raise ValueError("wrong recovered version or revision")
        resume(recovered, "recovered")
        check_settings(recovered, data)
        if any(not path.is_file() or path.read_bytes() != content
               for path, content in originals.items()):
            raise ValueError("user settings changed during rehearsal")
        if set(other.iterdir()) != {other / "user-settings.json"}:
            raise ValueError("unexpected data beside the other profile's user settings")
        if snapshot(old) != before:
            raise ValueError("existing commands or data changed")
        records = map(json.loads, log.read_text(encoding="utf-8").splitlines())
        prompts = [r["body"]["text"] for r in records if r["kind"] == "prompt"]
        if prompts != ["hello", "again", "recovered"]:
            raise ValueError("unexpected prompt history")
        return dict(status="unsigned-rehearsal", version=VERSION,
                    archive=verify(archive.parent, target, sha),
                    executable=dict(bytes=recovered.stat().st_size, sha256=expected))


def verify(out, target, sha):
    archive = out / filename(target)
    metadata = out / f"{target}.json"
    if not archive.is_file() or not metadata.is_file():
        raise ValueError(f"missing candidate for {target}")
    item = record(archive, target, sha)
    if item != json.loads(metadata.read_text(encoding="utf-8")):
        raise ValueError(f"candidate mismatch for {target}")
    return item


def index(out, sha):
    check_revision(sha)
    assets = [verify(out, target, sha) for target in TARGETS]
    manifest = dict(schema=1, repository="umbral-au/axio", tag=f"v{VERSION}", commit=sha,
                    status="unsigned-rehearsal", prerelease=True, assets=assets)
    (out / "release.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    (out / "SHA256SUMS").write_text("".join(f"{a['sha256']}  {a['name']}\n" for a in assets),
                                    encoding="ascii", newline="\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["build", "index"])
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    if revision != os.environ["GITHUB_SHA"] or VERSION != "0.1.0-alpha.1":
        raise SystemExit("unexpected release version or checkout")
    if args.action == "index":
        index(args.out, revision)
    else:
        host = next(line.split(": ")[1] for line in subprocess.check_output(
            ["rustc", "-vV"], text=True).splitlines() if line.startswith("host: "))
        if host != os.environ["EXPECTED_TARGET"] or host not in TARGETS:
            raise SystemExit("unexpected runner architecture")
        subprocess.run(["cargo", "build", "--locked", "--profile", "ship", "--bin", "axio"],
                       check=True, env=dict(os.environ, AXIO_REVISION=revision))
        built = ROOT / "target/ship" / TARGETS[host]
        archive = package(built, args.out, host, revision)
        evidence = smoke(archive, host, revision, built)
        print("Verified version, help, offline task, side-by-side continuation and recovery")
        print(json.dumps(evidence, sort_keys=True))
