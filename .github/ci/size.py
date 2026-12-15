"""Record the stripped size of each shipped executable against its base."""

import json
import os
import sys
import tempfile
import tomllib
from pathlib import Path
from time import perf_counter

from performance import checkout, command

PROFILE = "ship"
# The docs write 50 KB, so this is decimal.
REASON_BYTES = 50_000
REPORT_PERCENT = 5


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


def large_increase(row):
    if row["delta"] is None or row["delta"] <= 0:
        return False
    return row["base"] == 0 or row["delta"] * 100 > REPORT_PERCENT * row["base"]


def growth_notes(rows):
    notes = []
    for row in rows:
        name = row["name"]
        if row["head"] is not None and row["base"] is None:
            notes.append(f"`{name}` is a new executable with no base size.")
        elif row["head"] is None:
            notes.append(f"`{name}` is no longer built.")
        if needs_reason(row):
            notes.append(
                f"`{name}` grew by more than 50 KB."
            )
        if large_increase(row):
            notes.append(f"`{name}` grew by more than {REPORT_PERCENT}%.")
    return notes


def number(value, signed=False):
    if value is None:
        return "-"
    return f"{value:+,}" if signed else f"{value:,}"


def percentage(value):
    return "-" if value is None else f"{value:+.2f}%"


def render(platform, rows, notes, details):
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
    lines += [f"**Flagged:** {message}" for message in notes]
    if not notes:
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
        details.append("No matching base commit, so there is no base to compare.")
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
    details.append(f"Base `{base[:12]}`, with the profile {origin}.")
    return head_sizes, base_sizes


def report(env, summary):
    print(summary)
    if "GITHUB_STEP_SUMMARY" in env:
        with open(env["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as output:
            output.write(summary)


def comparison_base(event):
    # Use commit time so every platform compares the same window even when queued.
    if event == "schedule":
        cutoff = int(command("git", "log", "-1", "--format=%ct", "HEAD")) - 86400
        return command("git", "rev-list", "--first-parent", "-1",
                       f"--before=@{cutoff}", "HEAD") or None
    return command("git", "rev-parse", "--verify", "HEAD^1")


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
    base = comparison_base(env.get("GITHUB_EVENT_NAME"))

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
    rows = compare(base_sizes or {}, head_sizes)
    notes = growth_notes(rows) if base_sizes is not None else ["No base comparison available."]
    report(env, render(platform, rows, notes, details))


if __name__ == "__main__":
    main()
