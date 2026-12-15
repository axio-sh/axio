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


def smoke(archive, target, sha):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        binary = unpack(archive, root / "bin", target)
        env = {k: v for k, v in os.environ.items()
               if k.upper() in {"PATH", "SYSTEMROOT", "TEMP", "TMP", "WINDIR", "COMSPEC"}}
        env.update(HOME=temp, USERPROFILE=temp, AXIO_DIR=str(root / "data"),
                   AXIO_DEV_SCRIPT=str(ROOT / "tests/fixtures/ask/answer.json"))
        def run(*args):
            return subprocess.run([binary, *args], cwd=root, env=env, check=True,
                                  timeout=30, stdin=subprocess.DEVNULL,
                                  capture_output=True, text=True, encoding="utf-8").stdout
        if run("--version").strip() != f"axio {VERSION} ({sha})":
            raise ValueError("wrong version or revision")
        if "Usage: axio" not in run("--help") or run("ask", "hello") != "Hello from the script.\n":
            raise ValueError("offline smoke test failed")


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
    manifest = dict(schema=1, repository="axio-sh/axio", tag=f"v{VERSION}", commit=sha,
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
        archive = package(ROOT / "target/ship" / TARGETS[host], args.out, host, revision)
        smoke(archive, host, revision)
        verify(args.out, host, revision)
        print(f"Verified {host} at {revision}: version, help, offline task and archive digest")
