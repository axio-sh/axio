#!/usr/bin/env python3
"""Check Axio against real providers within the monthly spending cap.

A maintainer starts this by hand from their own terminal, with keys from
their own environment (decision 18). For each paid provider it runs
`axio ask --json` on a small synthetic task in a temporary folder and
reports whether the task was done. Nothing in CI runs it against a paid
provider.

Before anything starts, it works out the most each run could cost from
the model catalogue's prices and Axio's limits, and refuses to start if
that could take the month's spending past the cap. Each run is recorded
in a spending record outside the repository: at its worst case before
Axio starts, then at the cost Axio estimated for each reply. A request
cut off mid-reply reports no usage, so it counts at its worst case, and
so does each attempt Axio sent again that the provider may have billed,
and a compaction's summary request that failed.

`python3 scripts/live.py --help` lists the options. The contributing
guide says how to run it, and the architecture document how the bound
works.
"""

import argparse
import collections
import contextlib
import json
import ntpath
import os
import posixpath
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from dataclasses import dataclass, field
from datetime import datetime, timezone
from decimal import ROUND_CEILING, Decimal, InvalidOperation
from pathlib import Path, PurePosixPath, PureWindowsPath

ROOT = Path(__file__).resolve().parent.parent
BUNDLED = ROOT / "crates" / "axio-runtime" / "src" / "models" / "catalogue.json"

# Axio counts money in picodollars (10^-12 US dollars), and so does this.
DOLLAR = 10**12
CAP = 10 * DOLLAR
ALLOWANCE = DOLLAR // 20
# Axio's own limit, which bounds every request: at most OUTPUT_LIMIT output
# tokens (MAX_OUTPUT_TOKENS for Responses, MAX_TOKENS for Messages). The
# tests check that it still matches the Rust sources. A reasoning level of
# xhigh or max raises it, so the check chooses no level, and its private
# settings folder and workspace leave no setting that could. A compaction's
# summary request never asks for more than the usual limit.
OUTPUT_LIMIT = 32_768
TIMEOUT = 600.0
DRAIN = 10.0

RECORD_VARIABLE = "AXIO_LIVE_RECORD"
RECORD_NAME = "live-spending.json"
FORMAT = 1
DEV_KEY = "AXIO_DEV_KEY"
DEV_MODELS = "AXIO_DEV_MODELS"


@dataclass(frozen=True)
class Provider:
    name: str
    key: str
    endpoint: str
    prefix: str
    model: str


PROVIDERS = {
    provider.name: provider
    for provider in (
        Provider("openai", "OPENAI_API_KEY", "AXIO_DEV_OPENAI_ENDPOINT", "openai:", "gpt-5.4-nano"),
        Provider("anthropic", "ANTHROPIC_API_KEY", "AXIO_DEV_ANTHROPIC_ENDPOINT", "anthropic:",
                 "claude-haiku-5-5"),
    )
}
SECRETS = tuple(provider.key for provider in PROVIDERS.values()) + (DEV_KEY,)

# The task: one read, one edit and a short answer, in a folder of its own.
TASK_FILE = "notes.txt"
BEFORE = "one\n"
AFTER = "two\n"
PROMPT = (
    "notes.txt in the working folder says one. Read it with read_file, then use edit_file "
    "to change one to two. Change nothing else, and finish with one short sentence."
)
RULE = "edit_file:notes.txt"

# The only variables Axio inherits besides its own folders and one key.
KEPT = {
    "PATH", "SYSTEMROOT", "WINDIR", "COMSPEC", "PATHEXT", "TEMP", "TMP", "TMPDIR",
    "LANG", "LC_ALL", "LC_CTYPE", "SSL_CERT_FILE", "SSL_CERT_DIR",
}
MONTHS = (
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
)


class Refusal(Exception):
    """Ends the check before anything runs, with an exit code."""

    def __init__(self, code, message):
        super().__init__(message)
        self.code = code
        self.message = message


class Unknown(Exception):
    """Why a model's cost cannot be bounded."""


def per_token(price):
    """Picodollars per token for a price in US dollars per million tokens."""
    return int((decimal(price) * 10**6).to_integral_value(rounding=ROUND_CEILING))


def dollars(picodollars, up=True):
    """US dollars to four places under a dollar and two from a dollar up,
    rounded up for spending and down for what is left."""

    def rounded(unit):
        return -(-picodollars // unit) if up else picodollars // unit

    tenths = rounded(DOLLAR // 10_000)
    if tenths < 10_000:
        return f"${tenths // 10_000}.{tenths % 10_000:04d}"
    cents = rounded(DOLLAR // 100)
    return f"${cents // 100:,}.{cents % 100:02d}"


def to_record(picodollars):
    """Dollars for the record: six places, rounded up."""
    micro = -(-picodollars // 10**6)
    return float(Decimal(micro) / 10**6)


def picodollars(value):
    """Picodollars for a number of US dollars, rounded up."""
    return int((decimal(value) * DOLLAR).to_integral_value(rounding=ROUND_CEILING))


def decimal(value):
    """A JSON number as written, never as the nearest binary fraction."""
    return Decimal(str(value)) if isinstance(value, float) else Decimal(value)


def amount(value):
    return isinstance(value, (int, float, Decimal)) and not isinstance(value, bool) \
        and decimal(value).is_finite() and value >= 0


def load_catalogue(path):
    try:
        catalogue = json.loads(Path(path).read_text(encoding="utf-8"), parse_float=Decimal)
    except (OSError, ValueError):
        raise Refusal(2, f"Could not read the model catalogue {path}.") from None
    if not isinstance(catalogue, dict) or catalogue.get("format") != FORMAT \
            or not isinstance(catalogue.get("models"), list):
        raise Refusal(2, f"The model catalogue {path} is not in format {FORMAT}.")
    return [model for model in catalogue["models"] if isinstance(model, dict)]


def find(models, provider, name):
    for model in models:
        if model.get("provider") == provider and (
            model.get("id") == name or name in model.get("aliases", [])
        ):
            return model
    return None


def request_worst_case(model):
    """The most one request can cost: the largest input the model accepts
    at the dearest input, cache read or cache write rate of any tier, plus
    the most output Axio asks for at the dearest output rate."""
    prices = model.get("prices")
    if not isinstance(prices, dict):
        raise Unknown("the catalogue lists no prices for it")
    window = model.get("max_input") or model.get("context_window")
    if not isinstance(window, int) or window <= 0:
        raise Unknown("the catalogue lists no context window for it")
    output = model.get("max_output")
    output = min(output, OUTPUT_LIMIT) if isinstance(output, int) and output > 0 else OUTPUT_LIMIT
    tiers = prices.get("tiers", [])
    if not isinstance(tiers, list) or not all(isinstance(tier, dict) for tier in tiers):
        raise Unknown("the catalogue's price tiers for it are malformed")
    reading = writing = 0
    for rates in [prices, *tiers]:
        if not amount(rates.get("input")) or not amount(rates.get("output")):
            raise Unknown("the catalogue lacks its input or output price")
        for name in ("input", "cache_read", "cache_write"):
            if amount(rates.get(name)):
                reading = max(reading, per_token(rates[name]))
        writing = max(writing, per_token(rates["output"]))
    return window * reading + output * writing


def run_worst_case(allowance, request):
    """The most a run can cost. The check stops Axio once its requests
    cost the allowance: each reply at its estimate, and each attempt Axio
    sent again that may have been billed, and each compaction summary
    request that failed, at a request's worst case. So it spends less than
    the allowance before the request that reaches it, that request, and
    the request Axio may already have sent when it stops: the allowance
    and two requests. This holds however many requests a turn sends,
    compaction summaries and attempts sent again included."""
    return allowance + 2 * request


@dataclass
class Plan:
    provider: Provider
    model: str
    request: int
    worst: int
    development: bool


def make_plans(args, env):
    plans = []
    for name in dict.fromkeys(args.provider or PROVIDERS):
        provider = PROVIDERS[name]
        model_id = getattr(args, f"{name}_model") or provider.model
        development = bool(env.get(provider.endpoint))
        catalogue = env.get(DEV_MODELS) if development and env.get(DEV_MODELS) else BUNDLED
        model = find(load_catalogue(catalogue), name, model_id)
        why = "it is not in the model catalogue" if model is None else None
        if model is not None:
            try:
                request = request_worst_case(model)
            except Unknown as reason:
                why = str(reason)
        if why:
            raise Refusal(
                2, f"Refused {name} {model_id}: {why}, so its cost is unknown. A live check "
                   f"needs a model with catalogued prices and context window.")
        plans.append(Plan(provider, model_id, request, run_worst_case(args.allowance, request),
                          development))
    return plans


def record_path(env, windows=os.name == "nt"):
    """The spending record: `AXIO_LIVE_RECORD`, or `live-spending.json` in
    Axio's folder in the user's data folder. Never in an earlier Axio's
    folders."""
    pure, paths = (PureWindowsPath, ntpath) if windows else (PurePosixPath, posixpath)

    def absolute(value):
        return value if value and pure(value).is_absolute() else None

    given = env.get(RECORD_VARIABLE)
    if given:
        if not absolute(given):
            raise Refusal(2, f"{RECORD_VARIABLE} must be an absolute path.")
        path = pure(paths.normpath(given))
    else:
        home = absolute(env.get("HOME"))
        if windows:
            base = absolute(env.get("LOCALAPPDATA"))
        else:
            base = absolute(env.get("XDG_DATA_HOME")) or (
                home and paths.join(home, ".local", "share"))
        if not base:
            raise Refusal(
                2, f"Found no data folder for the spending record. Set {RECORD_VARIABLE}.")
        path = pure(paths.normpath(base)) / "axio" / RECORD_NAME
    home = absolute(env.get("USERPROFILE" if windows else "HOME"))
    if home:
        for earlier in (pure(home) / ".axio", pure(home) / ".config" / "axio"):
            if path == earlier or earlier in path.parents:
                raise Refusal(
                    2, f"The spending record cannot be in {earlier}, which an earlier, separate "
                       f"Axio install uses. Set {RECORD_VARIABLE} to another path.")
    return path


def parse_time(value):
    try:
        return datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)
    except (TypeError, ValueError):
        return None


def stamp(moment):
    return moment.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def load_record(path):
    """The record, or an empty one when there is none. A record this check
    cannot read is refused, since the month's spending would be unknown."""
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return {"format": FORMAT, "runs": []}
    except OSError as error:
        raise Refusal(2, f"Could not read the spending record {path}: {error.strerror}.") from None
    damaged = Refusal(
        2, f"The spending record {path} is damaged, so this month's spending is unknown. "
           "Repair or move it first.")
    try:
        record = json.loads(text, parse_float=Decimal)
    except ValueError:
        raise damaged from None
    if not isinstance(record, dict) or not isinstance(record.get("format"), int):
        raise damaged
    if record["format"] > FORMAT:
        raise Refusal(
            2, f"The spending record {path} uses format {record['format']}, which this check "
               f"cannot read. Update the checkout.")
    runs = record.get("runs")
    if record["format"] != FORMAT or not isinstance(runs, list) or not all(
        isinstance(run, dict) and parse_time(run.get("time")) and amount(run.get("cost_usd"))
        for run in runs
    ):
        raise damaged
    return record


def month_spent(record, now):
    """What the runs started in `now`'s calendar month (UTC) cost."""
    now = now.astimezone(timezone.utc)
    return sum(
        picodollars(run["cost_usd"])
        for run in record["runs"]
        if (parse_time(run["time"]).year, parse_time(run["time"]).month) == (now.year, now.month)
    )


def save_record(path, record):
    """Replaces the record in one step with a file only its owner can read,
    so a crash leaves either the old record or the new one."""
    path = Path(path)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    text = json.dumps(record, indent=2, default=float) + "\n"
    descriptor, temporary = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp",
                                             dir=path.parent)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as file:
            file.write(text)
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
    except BaseException:
        with contextlib.suppress(OSError):
            os.unlink(temporary)
        raise
    if os.name != "nt":
        folder = os.open(path.parent, os.O_RDONLY)
        try:
            os.fsync(folder)
        finally:
            os.close(folder)


@contextlib.contextmanager
def locked(path):
    """Holds the record's lock for the whole check, so two checks never
    spend the same budget. The system releases it if the check dies."""
    path = Path(path)
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    descriptor = os.open(path.with_name(path.name + ".lock"), os.O_RDWR | os.O_CREAT, 0o600)
    try:
        try:
            if os.name == "nt":
                import msvcrt
                msvcrt.locking(descriptor, msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(descriptor, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            raise Refusal(1, "Another live check is using the spending record. Wait for it to "
                             "finish.") from None
        try:
            yield
        finally:
            if os.name == "nt":
                import msvcrt
                with contextlib.suppress(OSError):
                    msvcrt.locking(descriptor, msvcrt.LK_UNLCK, 1)
    finally:
        os.close(descriptor)


def commit():
    """This checkout's commit, marked when tracked files have changed."""
    def git(*args):
        return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True,
                              check=True, timeout=30).stdout.strip()
    try:
        head = git("rev-parse", "HEAD")
        changed = git("status", "--porcelain", "--untracked-files=no")
    except (OSError, subprocess.SubprocessError):
        return "unknown"
    return head + ("-dirty" if changed else "")


def default_axio(env):
    target = Path(env.get("CARGO_TARGET_DIR") or "target")
    return (ROOT / target) / "debug" / ("axio.exe" if os.name == "nt" else "axio")


def axio_command(path):
    return [str(path)]


def child_environment(env, plan, folder):
    """Axio's environment: a few system variables, folders inside the run's
    own folder, so no settings, instructions, sessions or trust of the
    user's are read or written, and the one key this provider needs. A
    development endpoint gets only the development key."""
    child = {name: value for name, value in env.items() if name.upper() in KEPT}
    child.update({
        "HOME": str(folder),
        "USERPROFILE": str(folder),
        "XDG_CONFIG_HOME": str(folder / "config"),
        "XDG_DATA_HOME": str(folder / "data"),
        "APPDATA": str(folder / "config"),
        "LOCALAPPDATA": str(folder / "data"),
        "AXIO_DIR": str(folder / "axio"),
    })
    if plan.development:
        child[plan.provider.endpoint] = env[plan.provider.endpoint]
        child[DEV_KEY] = env[DEV_KEY]
        if env.get(DEV_MODELS):
            child[DEV_MODELS] = env[DEV_MODELS]
    else:
        child[plan.provider.key] = env[plan.provider.key]
    return child


@dataclass
class Watched:
    started: bool = False
    replies: int = 0
    # Attempts Axio sent again that may have been billed.
    retried: int = 0
    spent: int = 0
    result: dict = None
    # Why the check stopped Axio: "allowance", "time" or "interrupt".
    stopped: str = None
    # Whether a compaction has started without its summary request's usage.
    compacting: bool = False
    # Summary requests that failed, and so reported no usage.
    failed: int = 0
    errors: collections.deque = field(default_factory=lambda: collections.deque(maxlen=20))


def reply_cost(cost, request):
    """A reply's estimated cost, or the worst case of a request when Axio
    could not estimate it."""
    if isinstance(cost, dict) and amount(cost.get("usd")):
        return picodollars(cost["usd"])
    return request


def billed(event):
    """Whether an attempt Axio sends again may have been billed: one that
    was sent, or may have been, and that no error status refused."""
    status = event.get("status")
    refused = isinstance(status, int) and not isinstance(status, bool) and status >= 400
    return event.get("sent") is not False and not refused


def stop(process):
    with contextlib.suppress(OSError):
        process.kill()


def pump(stream, put, end=False):
    for raw in iter(stream.readline, b""):
        put(raw.decode("utf-8", "replace"))
    if end:
        put(None)


def watch(process, request, allowance):
    """Reads Axio's events as they arrive and stops it once its requests
    cost the allowance, after the time limit, or on Ctrl+C."""
    seen = Watched()
    lines = queue.Queue()
    readers = [
        threading.Thread(target=pump, args=(process.stdout, lines.put, True), daemon=True),
        threading.Thread(target=pump, args=(process.stderr, seen.errors.append), daemon=True),
    ]
    for reader in readers:
        reader.start()
    deadline = time.monotonic() + TIMEOUT

    def spend(cost):
        nonlocal deadline
        seen.spent += cost
        if seen.stopped is None and seen.spent >= allowance:
            stop(process)
            seen.stopped = "allowance"
            deadline = time.monotonic()

    while True:
        try:
            try:
                line = lines.get(timeout=0.1)
            except queue.Empty:
                if seen.stopped is None and time.monotonic() > deadline:
                    stop(process)
                    seen.stopped = "time"
                # Once Axio is stopped, its output ends soon; stop waiting
                # if something it left behind keeps the pipe open.
                if seen.stopped and process.poll() is not None \
                        and time.monotonic() > deadline + DRAIN:
                    break
                continue
            if line is None:
                break
            try:
                event = json.loads(line, parse_float=Decimal)
            except ValueError:
                continue
            if not isinstance(event, dict):
                continue
            kind = event.get("type")
            if kind == "turn.started":
                seen.started = True
            elif kind == "step.usage":
                if event.get("purpose") == "compaction":
                    seen.compacting = False
                seen.replies += 1
                spend(reply_cost(event.get("cost"), request))
            elif kind == "step.retrying" and billed(event):
                # A turn's request or a compaction's summary request alike.
                seen.retried += 1
                spend(request)
            elif kind == "compaction.started":
                seen.compacting = True
            elif kind == "compaction.completed":
                # The turn goes on after a summary request that failed, so
                # only this counts it. An interrupted one ends the turn,
                # which counts it as cut off.
                if seen.compacting and event.get("outcome") == "failed":
                    seen.failed += 1
                    spend(request)
                seen.compacting = False
            elif kind == "result":
                seen.result = event
        except KeyboardInterrupt:
            stop(process)
            seen.stopped = "interrupt"
            deadline = time.monotonic()
    for reader in readers:
        reader.join(timeout=5)
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        stop(process)
        process.wait()
    # A reader still blocked on a pipe would block its closing too.
    if not any(reader.is_alive() for reader in readers):
        process.stdout.close()
        process.stderr.close()
    return seen


def settle(seen, plan, allowance, returncode, notes):
    """The run's outcome, what it cost and how to describe it. A request
    that may have been cut off mid-reply counts at its worst case, as
    `watch` counted each attempt sent again that may have been billed."""
    result = seen.result
    cut = (seen.started and result is None) or (
        result is not None and result.get("stop") in ("provider", "cancelled"))
    cost = seen.spent + (plan.request if cut else 0)
    calls = result.get("tool_calls") if result else None
    ran = isinstance(calls, list) and any(
        isinstance(call, dict) and call.get("status") == "done" for call in calls)
    if seen.stopped == "interrupt":
        outcome, reason = "interrupted", "interrupted"
    elif result is None and seen.stopped == "allowance":
        outcome = "stopped"
        reason = (f"stopped once its requests cost {dollars(seen.spent)}, past its allowance of "
                  f"{dollars(allowance)}")
    elif result is None and seen.stopped == "time":
        outcome, reason = "stopped", f"stopped after {TIMEOUT:g} seconds"
    elif result is None:
        last = seen.errors[-1].strip() if seen.errors else ""
        outcome = "failed"
        reason = f"failed: Axio exited with status {returncode}" + (f": {last}" if last else "")
    elif result.get("error"):
        outcome, reason = "failed", f"failed: {str(result['error']).rstrip('.')}"
    elif returncode != 0 or result.get("outcome") != "completed":
        outcome, reason = "failed", f"failed: the turn ended {result.get('outcome')}"
    elif not ran:
        outcome, reason = "failed", "failed: no tool call ran"
    elif notes != AFTER:
        outcome, reason = "failed", f"failed: {TASK_FILE} was not changed to two"
    else:
        outcome, reason = "passed", f"passed in {seen.replies} replies"
    if seen.retried:
        counted = ("1 retried request at its" if seen.retried == 1
                   else f"{seen.retried} retried requests at their")
        reason += f", counting {counted} worst case"
    if seen.failed == 1:
        reason += ", with a failed compaction request counted at its worst case"
    elif seen.failed:
        reason += f", with {seen.failed} failed compaction requests counted at their worst case"
    if cut:
        reason += ", with one request that may have been cut off counted at its worst case"
    return outcome, cost, reason


def run(plan, axio, allowance, env, record, path, head, clock, say):
    """Runs one provider's task, recording it first at its worst case."""
    entry = {
        "time": stamp(clock()),
        "provider": plan.provider.name,
        "model": plan.model,
        "commit": head,
        "outcome": "provisional",
        "cost_usd": to_record(plan.worst),
        "worst_case_usd": to_record(plan.worst),
    }
    record["runs"].append(entry)
    save_record(path, record)
    say(f"{plan.provider.name} {plan.model}: running.")
    folder = Path(tempfile.mkdtemp(prefix="axio-live-"))
    try:
        work = folder / "work"
        work.mkdir()
        with open(work / TASK_FILE, "w", encoding="utf-8", newline="\n") as file:
            file.write(BEFORE)
        command = axio_command(axio) + [
            "ask", "--json", "--model", plan.provider.prefix + plan.model, "--allow", RULE, PROMPT,
        ]
        try:
            process = subprocess.Popen(
                command, cwd=work, env=child_environment(env, plan, folder),
                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        except OSError as error:
            entry.update(outcome="failed", cost_usd=to_record(0))
            save_record(path, record)
            raise Refusal(2, f"Could not start {axio}: {error.strerror}.") from None
        seen = watch(process, plan.request, allowance)
        try:
            with open(work / TASK_FILE, encoding="utf-8", newline="") as file:
                notes = file.read()
        except (OSError, ValueError):
            notes = None
        outcome, cost, reason = settle(seen, plan, allowance, process.returncode, notes)
        entry.update(outcome=outcome, cost_usd=to_record(cost))
        save_record(path, record)
        say(f"{plan.provider.name} {plan.model}: {reason}. Counted {dollars(cost)}.")
        return outcome
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def allowance_value(text):
    try:
        value = Decimal(text)
    except InvalidOperation:
        raise argparse.ArgumentTypeError("expected US dollars, such as 0.05") from None
    if not value.is_finite() or value <= 0 or value * DOLLAR > CAP:
        raise argparse.ArgumentTypeError("expected more than 0 and at most the cap, 10")
    return int((value * DOLLAR).to_integral_value(rounding=ROUND_CEILING))


def parse(argv):
    parser = argparse.ArgumentParser(
        prog="live.py",
        description="Run Axio on a synthetic task against each paid provider, within the "
                    "US$10 monthly spending cap (UTC) that all providers share. Each provider "
                    "takes its key from its own variable, OPENAI_API_KEY or ANTHROPIC_API_KEY.",
        epilog=f"The spending record is {RECORD_VARIABLE}, or live-spending.json in Axio's "
               "folder in your data folder: $XDG_DATA_HOME/axio or ~/.local/share/axio, and "
               "%LOCALAPPDATA%\\axio on Windows. Exit status: 0 every run passed, 1 a run "
               "failed or was stopped or the budget refused the check, 2 a usage error, "
               "130 interrupted.")
    parser.add_argument("--provider", action="append", choices=list(PROVIDERS),
                        help="check only this provider; repeat for more (default: all)")
    for provider in PROVIDERS.values():
        parser.add_argument(f"--{provider.name}-model", metavar="ID",
                            help=f"the {provider.name} model (default: {provider.model})")
    parser.add_argument("--allowance", type=allowance_value, default=ALLOWANCE, metavar="USD",
                        help="stop a run once its requests cost this much (default: 0.05)")
    parser.add_argument("--axio", metavar="PATH",
                        help="the axio executable (default: target/debug/axio, built from "
                             "this checkout)")
    parser.add_argument("--dry-run", action="store_true",
                        help="show the estimate and the budget, and start nothing")
    return parser.parse_args(argv)


def check(args, env, clock, say):
    plans = make_plans(args, env)
    path = record_path(env)
    problems = []
    for plan in plans:
        needed = DEV_KEY if plan.development else plan.provider.key
        if not env.get(needed):
            problems.append(f"{needed} is not set, and the {plan.provider.name} run needs it.")
    if any(plan.development for plan in plans) and not env.get(RECORD_VARIABLE):
        problems.append(
            f"A development endpoint is set. Set {RECORD_VARIABLE} too, so its runs stay out "
            "of the real spending record.")
    # Absolute, since Axio starts in the run's folder.
    axio = Path(args.axio).absolute() if args.axio else default_axio(env)
    if not args.dry_run and not axio.is_file():
        problems.append(f"Found no axio executable at {axio}. Build it with "
                        "`cargo build --locked`, or name one with --axio.")

    record = load_record(path)
    now = clock()
    spent = month_spent(record, now)
    left = max(CAP - spent, 0)
    worst = sum(plan.worst for plan in plans)
    month = f"{MONTHS[now.month - 1]} {now.year}"
    say(f"Cap: {dollars(CAP)} a calendar month (UTC), shared by every provider.")
    say(f"Spending record: {path}")
    say(f"{month}: {dollars(spent)} spent, {dollars(left, up=False)} left.")
    for plan in plans:
        where = ", development endpoint" if plan.development else ""
        say(f"{plan.provider.name} {plan.model}{where}: at most {dollars(plan.worst)}. One "
            f"request costs at most {dollars(plan.request)}, and the run stops once its "
            f"requests cost {dollars(args.allowance)}.")
    say(f"This check could cost at most {dollars(worst)}.")
    if problems:
        for problem in problems:
            say(problem, error=True)
        return 2
    if worst > left:
        say(f"Refused: that is more than the {dollars(left, up=False)} left this month. Check "
            "fewer providers with --provider, choose cheaper models, lower --allowance or wait "
            "for next month (UTC).", error=True)
        return 1
    if args.dry_run:
        say("Dry run: nothing was started or recorded.")
        return 0

    code = 0
    head = commit()
    with locked(path):
        record = load_record(path)
        for plan in plans:
            left = CAP - month_spent(record, clock())
            if plan.worst > left:
                say(f"Refused {plan.provider.name}: it could cost {dollars(plan.worst)}, more "
                    f"than the {dollars(max(left, 0), up=False)} left this month.", error=True)
                code = 1
                break
            outcome = run(plan, axio, args.allowance, env, record, path, head, clock, say)
            if outcome == "interrupted":
                code = 130
                break
            if outcome != "passed":
                code = 1
        now = clock()
        spent = month_spent(record, now)
        say(f"{MONTHS[now.month - 1]} {now.year}: {dollars(spent)} spent, "
            f"{dollars(max(CAP - spent, 0), up=False)} left.")
    return code


def main(argv=None, env=None, clock=None, out=None, err=None):
    env = dict(os.environ if env is None else env)
    clock = clock or (lambda: datetime.now(timezone.utc))
    out = out or sys.stdout
    err = err or sys.stderr
    secrets = [env[name] for name in SECRETS if len(env.get(name) or "") >= 8]

    def say(text, error=False):
        for secret in secrets:
            text = text.replace(secret, "[key]")
        print(text, file=err if error else out, flush=True)

    try:
        return check(parse(argv), env, clock, say)
    except Refusal as refusal:
        say(refusal.message, error=True)
        return refusal.code
    except OSError as error:
        say(f"Could not use the spending record: {error.strerror or error}. A run it had "
            "started stays counted at its worst case.", error=True)
        return 1
    except KeyboardInterrupt:
        say("Interrupted.", error=True)
        return 130


if __name__ == "__main__":
    sys.exit(main())
