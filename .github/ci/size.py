"""Record the stripped size of each shipped executable against its base.

This measures and saves the sizes. `gate.py` judges them with the pull
request's labels, so an approval label never needs a rebuild.
"""

import json
import os
import sys
import tempfile
import tomllib
from pathlib import Path
from time import perf_counter

from performance import checkout, command

PROFILE = "ship"
APPROVAL_LABEL = "size-approved"
# The docs write 50 KB, so this is decimal.
REASON_BYTES = 50_000
APPROVAL_PERCENT = 5


class Unverified(Exception):
    """Cargo did not build a measured workspace artifact in this run.

    Not a RuntimeError, so a base build fails the ledger rather than
    skipping the comparison.
    """


def profile_settings(manifest, name=PROFILE):
    profile = tomllib.loads(manifest).get("profile", {}).get(name)
    if profile is None:
        return None
    for key, value in profile.items():
        if not isinstance(value, (str, int, bool)):
            raise ValueError(f"Unsupported setting profile.{name}.{key}")
    return profile


def config_arguments(settings, name=PROFILE):
    """Define the profile for a revision whose manifest predates it."""
    arguments = []
    for key, value in settings.items():
        if isinstance(value, bool):
            literal = "true" if value else "false"
        elif isinstance(value, int):
            literal = str(value)
        else:
            literal = json.dumps(value)
        arguments += ["--config", f"profile.{name}.{key}={literal}"]
    return arguments


def describe(settings):
    return ", ".join(f"{key} {json.dumps(value)}" for key, value in settings.items())


def executables(metadata):
    members = set(metadata["workspace_members"])
    found = {}
    for package in metadata["packages"]:
        if package["id"] not in members:
            continue
        for target in package["targets"]:
            if "bin" in target["kind"]:
                found[target["name"]] = package["name"]
    return found


def compare(base, head):
    """Pair sizes by executable. A missing side is None."""
    rows = []
    for name in sorted(set(base) | set(head)):
        before, after = base.get(name), head.get(name)
        delta = None if before is None or after is None else after - before
        percent = None if delta is None or before == 0 else 100 * delta / before
        rows.append(dict(name=name, base=before, head=after, delta=delta, percent=percent))
    return rows


def needs_reason(row):
    return row["delta"] is not None and row["delta"] > REASON_BYTES


def needs_approval(row):
    if row["head"] is not None and row["base"] is None:
        return True
    if row["delta"] is None or row["delta"] <= 0:
        return False
    return row["base"] == 0 or row["delta"] * 100 > APPROVAL_PERCENT * row["base"]


def verdict(rows, gated, approved):
    """Return failure messages and notes for the rows."""
    failures, notes = [], []
    for row in rows:
        name = row["name"]
        if row["head"] is not None and row["base"] is None:
            notes.append(f"`{name}` is a new executable with no base size.")
        elif row["head"] is None:
            notes.append(f"`{name}` is no longer built.")
        if needs_reason(row):
            notes.append(
                f"`{name}` grew by more than 50 KB. State the reason in the pull request."
            )
        if needs_approval(row):
            if not gated:
                notes.append(f"`{name}` grew by more than {APPROVAL_PERCENT}%.")
            elif approved:
                notes.append(
                    f"`{name}` grew by more than {APPROVAL_PERCENT}%. "
                    f"Approved by the `{APPROVAL_LABEL}` label."
                )
            else:
                failures.append(
                    f"`{name}` grew by more than {APPROVAL_PERCENT}%, which needs owner "
                    f"approval. An owner approves it by adding the `{APPROVAL_LABEL}` "
                    "label, which judges these sizes again without rebuilding."
                )
    return failures, notes


def number(value, signed=False):
    if value is None:
        return "-"
    return f"{value:+,}" if signed else f"{value:,}"


def percentage(value):
    return "-" if value is None else f"{value:+.2f}%"


def render(platform, rows, failures, notes, details):
    lines = [
        f"### Size ledger · {platform}",
        "",
        *[f"* {detail}" for detail in details],
        "",
        "| Executable | Base bytes | Head bytes | Change, bytes | Change |",
        "|---|---:|---:|---:|---:|",
    ]
    for row in rows:
        lines.append(
            f"| `{row['name']}` | {number(row['base'])} | {number(row['head'])} "
            f"| {number(row['delta'], True)} | {percentage(row['percent'])} |"
        )
    lines.append("")
    lines += [f"**Failed:** {message}" for message in failures]
    lines += [f"**Flagged:** {message}" for message in notes]
    if not failures and not notes:
        lines.append("Within the ledger thresholds.")
    return "\n".join(lines) + "\n"


def build(source, target, settings, inject, toolchain):
    """Build every workspace executable with the profile and return its sizes.

    Cargo keys dependencies by version, so reusing them from an earlier
    build in the target is safe. It names workspace members' outputs by
    their path inside the checkout and judges them fresh by file times,
    so another revision's build could pass for this one. Cargo's messages
    say whether it built or reused each artifact, and only artifacts this
    call built may be reused.
    """
    env = dict(CARGO_TARGET_DIR=target, RUSTUP_TOOLCHAIN=toolchain)
    metadata = json.loads(command(
        "cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
        cwd=source, **env,
    ))
    found = executables(metadata)
    members = set(metadata["workspace_members"])
    extra = config_arguments(settings) if inject else []
    built, linked = set(), set()
    for package in sorted(set(found.values())):
        output = command(
            "cargo", "build", "--locked", "--profile", PROFILE, "-p", package, "--bins",
            "--message-format=json-render-diagnostics", *extra, cwd=source, **env,
        )
        for line in output.splitlines():
            message = json.loads(line)
            if message["reason"] != "compiler-artifact" or message["package_id"] not in members:
                continue
            files = tuple(message["filenames"])
            if message["fresh"] and files not in built:
                raise Unverified(
                    f"Cargo reused `{message['target']['name']}` from an earlier build in "
                    "its target directory, so the sizes could belong to another revision."
                )
            built.add(files)
            if message["executable"]:
                linked.add(message["target"]["name"])
    missing = sorted(set(found) - linked)
    if missing:
        names = ", ".join(f"`{name}`" for name in missing)
        raise Unverified(f"Cargo did not report building {names} in this run.")
    suffix = ".exe" if sys.platform == "win32" else ""
    return {name: (Path(target) / PROFILE / f"{name}{suffix}").stat().st_size for name in found}


def measure(root, settings, toolchain, base, details):
    """Build the checked-out head, then the base in a worktree, into one target.

    The base reuses the head's dependencies, and `build` verifies that
    each revision built its own workspace members.
    """
    target = root / "target"
    head_sizes = build(Path.cwd(), target, settings, False, toolchain)
    if base is None:
        details.append("No parent commit, so there is no base to compare.")
        return head_sizes, None
    source = root / "base"
    try:
        with checkout(source, base):
            own = profile_settings((source / "Cargo.toml").read_text(encoding="utf-8"))
            base_sizes = build(source, target, own or settings, own is None, toolchain)
    except (RuntimeError, ValueError) as error:
        details.append(f"Base `{base[:12]}` could not be built, so sizes are not compared.")
        print(f"::warning::Size ledger base build failed: {error}", file=sys.stderr)
        return head_sizes, None
    origin = "from its manifest" if own else "injected from the head, as it predates it"
    details.append(f"Base `{base[:12]}`, the first parent, with the profile {origin}.")
    return head_sizes, base_sizes


def judge(record, gated, approved):
    """Return the summary and failures for saved sizes.

    `approved` is called only when a change needs the label, so labels are
    read at judgement time and only when they matter.
    """
    rows = compare(record["base_sizes"] or {}, record["head_sizes"])
    failures, notes = [], []
    if record["base_sizes"] is not None:
        failures, notes = verdict(rows, gated, False)
        if failures and approved():
            failures, notes = verdict(rows, gated, True)
    return render(record["platform"], rows, failures, notes, record["details"]), failures


def measurements(env):
    """The folder of saved measurements, uploaded for later judgement."""
    return Path(env["RUNNER_TEMP"], "measurements")


def save(env, name, record):
    folder = measurements(env)
    folder.mkdir(parents=True, exist_ok=True)
    (folder / f"{name}.json").write_text(json.dumps(record), encoding="utf-8")


def report(env, summary):
    print(summary)
    if "GITHUB_STEP_SUMMARY" in env:
        with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
            output.write(summary)


def main():
    # The Windows console code page would mangle the summary in the job log.
    sys.stdout.reconfigure(encoding="utf-8")
    env = os.environ
    start = perf_counter()
    platform = f"{env.get('RUNNER_OS', sys.platform)} {env.get('RUNNER_ARCH', '')}".strip()
    head = command("git", "rev-parse", "HEAD")
    try:
        settings = profile_settings(Path("Cargo.toml").read_text(encoding="utf-8"))
    except ValueError as error:
        raise SystemExit(f"Could not read the head profile: {error}")
    if settings is None:
        raise SystemExit(f"The root Cargo.toml has no [profile.{PROFILE}] to measure.")
    toolchain = tomllib.loads(Path("rust-toolchain.toml").read_text(encoding="utf-8"))
    toolchain = toolchain["toolchain"]["channel"]
    try:
        base = command("git", "rev-parse", "--verify", "--quiet", "HEAD^1^{commit}")
    except RuntimeError:
        base = None

    details = [
        f"Profile `{PROFILE}`: {describe(settings)}. Rust {toolchain} for both revisions.",
        f"Head `{head[:12]}`.",
    ]
    with tempfile.TemporaryDirectory(dir=env["RUNNER_TEMP"]) as directory:
        try:
            head_sizes, base_sizes = measure(
                Path(directory).resolve(), settings, toolchain, base, details,
            )
        except RuntimeError as error:
            message = f"Could not build the head with profile `{PROFILE}`: {error}."
            report(env, f"### Size ledger · {platform}\n\n**Failed:** {message}\n")
            raise SystemExit(message)
        except Unverified as error:
            report(env, f"### Size ledger · {platform}\n\n**Failed:** {error}\n")
            raise SystemExit(str(error))

    details.append(f"Built in {perf_counter() - start:.0f} s.")
    save(env, "size", dict(
        platform=platform, details=details, head_sizes=head_sizes, base_sizes=base_sizes,
    ))
    print(f"Measured {len(head_sizes)} executables. The judging step reports them.")


if __name__ == "__main__":
    main()
