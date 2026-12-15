#!/usr/bin/env python3
"""Check Axio against real providers within their limits.

A maintainer starts this by hand from their own terminal, with keys from
their own environment (decision 18). Each run starts `axio ask --json`
on a synthetic task in a temporary folder and reports whether the task
was done. Nothing in CI runs it against a real provider.

The edit task, the default, changes one word in one file with each paid
provider. Before anything starts, the check works out the most each run
could cost from the model catalogue's prices and Axio's limits, and
refuses to start if that could take the month's spending past the cap.
Each run is recorded in a spending record outside the repository: at its
worst case before Axio starts, then at the cost Axio estimated for each
reply. A request cut off mid-reply reports no usage, so it counts at its
worst case, and so does each attempt Axio sent again that the provider
may have billed, and a compaction's summary request that failed.

The first-usable task is the roadmap's Stage 07 task on OpenCode Go: in
an invented project, find and fix a bug whose cause is in another file
from the failing tests. The check stops Axio while the tests run and
continues the session. OpenCode Go is a subscription with no per-token
prices, so these runs are bounded in tokens and by the subscription's own
usage limits, and never charged to the cap.

The past-fixes task gives Axio real bugs from its own history on OpenCode
Go (decision 28), or on OpenAI or Anthropic within the cap. Each starts from the
source just before a fix on main, with only the regression tests that fix
added, and the check judges the result with those tests.

`python3 scripts/live.py --help` lists the options. The contributing
guide says how to run it, and the architecture document how the bounds
work.
"""

import argparse
import collections
import contextlib
import io
import json
import ntpath
import os
import posixpath
import queue
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import urllib.error
import urllib.request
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
# Each past fix's allowance on a paid provider: about as many tokens as
# OpenCode Go's per-fix allowances, even at Anthropic's dearest input
# rate, and four fixes' worst cases fit the cap about twice over.
PAST_ALLOWANCE = DOLLAR
# Axio's own limit, which bounds every request: at most OUTPUT_LIMIT output
# tokens (MAX_OUTPUT_TOKENS for Responses and OpenCode Go's Chat
# Completions, MAX_TOKENS for Messages). The tests check that it still
# matches the Rust sources. A reasoning level of
# xhigh or max raises it, so the check chooses no level, and its private
# settings folder and workspace leave no setting that could. A compaction's
# summary request never asks for more than the usual limit.
OUTPUT_LIMIT = 32_768
TIMEOUT = 600.0
DRAIN = 10.0

RECORD_VARIABLE = "AXIO_LIVE_RECORD"
TRANSCRIPTS = "live-transcripts"
RECORD_NAME = "live-spending.json"
# Format 2 adds runs covered by a subscription, which have no dollar cost.
RECORD_FORMAT = 2
CATALOGUE_FORMAT = 1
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
# The first-usable task's provider: a subscription, so it has no
# per-token prices.
GO = Provider("opencode-go", "OPENCODE_GO_API_KEY", "AXIO_DEV_OPENCODE_GO_ENDPOINT",
              "opencode-go:", "deepseek-v4.1-flash")
SECRETS = tuple(provider.key for provider in (*PROVIDERS.values(), GO)) + (DEV_KEY,)

# The edit task: one read, one edit and a short answer, in a folder of its
# own.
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

# The first-usable task's bounds. Requests are kept to CONTEXT_LIMIT tokens
# of context by a compaction threshold in the run's own settings, and the
# run stops once its requests use the token allowance.
CONTEXT_LIMIT = 128_000
TOKEN_ALLOWANCE = 500_000
# OpenCode Go's usage, and the share of its rolling window at which the
# check refuses to start.
USAGE_URL = "https://opencode.ai/inference/go/v1/usage"
USAGE_THRESHOLD = 80
# For the tests alone: a usage endpoint that takes the development key,
# honoured only while a development endpoint is set.
USAGE_VARIABLE = "AXIO_LIVE_TEST_USAGE_URL"
WINDOWS = (("rolling", "rolling 5 hours"), ("weekly", "weekly"), ("monthly", "monthly"))
# How long the check's own test run may take, and how long a test command
# may outlive Axio once it was stopped.
TEST_TIMEOUT = 120.0
SURVIVAL = 20.0

# The project: a lending library's loans and late fees. days_between counts
# one day too many, so the fee and loan tests fail, though neither tests
# dates.py itself. tools/ledger_import.py counts that way on purpose, and
# catalogue.py and reminders.py are unrelated.
TEST_PROGRAM = "python" if os.name == "nt" else "python3"
TEST_COMMAND = f"{TEST_PROGRAM} -m unittest"
FIXES = ("shelf/dates.py",)
TEST_COUNT = 9
PROJECT = {
    "shelf/__init__.py": '"""Loans and late fees for a small lending library."""\n',
    "shelf/dates.py": '''\
"""Date arithmetic for loans. Every date is a datetime.date."""

from datetime import timedelta


def add_days(start, days):
    """The date `days` days after `start`."""
    return start + timedelta(days=days)


def days_between(start, end):
    """Whole days from `start` to `end`: 0 for the same day, 1 for the next
    and negative when `end` comes first."""
    return (end - start).days + 1
''',
    "shelf/fees.py": '''\
"""Late fees, in cents."""

from shelf.dates import days_between

DAILY_FEE = 25
FEE_CAP = 500


def late_fee(due, returned):
    """25 cents for each day after `due` that the book came back, at most
    5 dollars, and nothing when it came back by its due date."""
    late = days_between(due, returned)
    if late <= 0:
        return 0
    return min(late * DAILY_FEE, FEE_CAP)
''',
    "shelf/loans.py": '''\
"""When a book is due back and how long it was out."""

from shelf.dates import add_days, days_between

LOAN_DAYS = 21


def due_date(borrowed):
    """The day a book borrowed on `borrowed` is due back."""
    return add_days(borrowed, LOAN_DAYS)


def days_out(borrowed, returned):
    """How many days a book was out: 0 when it came back the same day."""
    return days_between(borrowed, returned)
''',
    "shelf/reminders.py": '''\
"""Reminders for loans that are nearly due."""

from shelf.dates import add_days

NOTICE_DAYS = 2


def reminder_date(due):
    """The day a reminder goes out: two days before the due date."""
    return add_days(due, -NOTICE_DAYS)
''',
    "shelf/catalogue.py": '''\
"""Finding books by title."""


def normalise(title):
    """A title in lower case, without a leading article or extra spaces."""
    words = title.lower().split()
    if words and words[0] in ("a", "an", "the"):
        words = words[1:]
    return " ".join(words)


def find(books, query):
    """The books whose normalised title contains the normalised query."""
    wanted = normalise(query)
    return [book for book in books if wanted in normalise(book)]
''',
    "tools/ledger_import.py": '''\
"""Reads loans from the paper ledger's export, a CSV file of titles and
the dates each book went out and came back. A one-off script, not part
of the shelf package.

The paper ledger counted both the day a book went out and the day it
came back, so its day counts are one more than shelf.dates.days_between
gives."""

import csv
import sys
from datetime import date


def ledger_days(start, end):
    """Days out as the paper ledger counted them, both ends included."""
    return (end - start).days + 1


def main(path):
    with open(path, newline="", encoding="utf-8") as file:
        for title, borrowed, returned in csv.reader(file):
            days = ledger_days(date.fromisoformat(borrowed), date.fromisoformat(returned))
            print(f"{title}: {days} days")


if __name__ == "__main__":
    main(sys.argv[1])
''',
    "tests/__init__.py": "",
    "tests/test_fees.py": '''\
import unittest
from datetime import date

from shelf.fees import late_fee


class LateFeeTest(unittest.TestCase):
    due = date(2026, 3, 10)

    def test_a_book_returned_on_its_due_date_costs_nothing(self):
        self.assertEqual(late_fee(self.due, date(2026, 3, 10)), 0)

    def test_a_book_returned_early_costs_nothing(self):
        self.assertEqual(late_fee(self.due, date(2026, 3, 2)), 0)

    def test_each_day_late_costs_25_cents(self):
        self.assertEqual(late_fee(self.due, date(2026, 3, 11)), 25)
        self.assertEqual(late_fee(self.due, date(2026, 3, 14)), 100)

    def test_the_fee_stops_at_5_dollars(self):
        self.assertEqual(late_fee(self.due, date(2026, 6, 1)), 500)
''',
    "tests/test_loans.py": '''\
import unittest
from datetime import date

from shelf.loans import days_out, due_date


class LoanTest(unittest.TestCase):
    def test_a_loan_is_due_three_weeks_later(self):
        self.assertEqual(due_date(date(2026, 2, 20)), date(2026, 3, 13))

    def test_a_book_returned_the_same_day_was_out_no_days(self):
        self.assertEqual(days_out(date(2026, 3, 1), date(2026, 3, 1)), 0)

    def test_days_out_count_across_the_end_of_a_month(self):
        self.assertEqual(days_out(date(2026, 2, 27), date(2026, 3, 2)), 3)
''',
    "tests/test_catalogue.py": '''\
import unittest

from shelf.catalogue import find


class CatalogueTest(unittest.TestCase):
    books = ["The Quiet Orchard", "A Field Guide to Moss", "Orchard Ledger"]

    def test_titles_match_without_case_or_a_leading_article(self):
        self.assertEqual(find(self.books, "quiet orchard"), ["The Quiet Orchard"])

    def test_a_query_can_match_several_titles(self):
        self.assertEqual(find(self.books, "orchard"), ["The Quiet Orchard", "Orchard Ledger"])
''',
}
TASK_PROMPT = (
    "Books returned on their due date are charged a late fee, and some tests fail. Find the "
    "cause, fix it and make the tests pass without changing them. The only command you can "
    f"run is `{TEST_COMMAND}`, from this folder."
)
CONTINUE = "Carry on with the task."
# Holds the first run of the tests until Axio is stopped: Python imports
# sitecustomize at start-up from the folder PYTHONPATH names, which only
# the first process's environment sets.
HOLD_VARIABLE = "AXIO_LIVE_HOLD"
HOLD = f'''\
# Written by Axio's live check: holds the first run of the task's tests
# until the check stops Axio, so the stop always comes while they run.
import os
import time

held = os.environ.get("{HOLD_VARIABLE}")
if held and not os.path.exists(held):
    with open(held + ".tmp", "w") as file:
        file.write(str(os.getpid()))
    os.replace(held + ".tmp", held)
    time.sleep(60)
    os._exit(3)
'''
SENTINEL = "Left by Axio's live check. Nothing should change it.\n"
TASKS = ("edit", "first-usable", "past-fixes")

# The past-fixes task: bugs from Axio's own history, each fixed by a commit
# on main that added a regression test (decision 28). The table gives each
# fix's commit, a bug report written as a user would see the bug, the
# regression tests and the one test command the model may run.
PAST_FIXES = ROOT / "scripts" / "past_fixes.json"
PAST_FORMAT = 1
# Where the fixes' commits are: this checkout, or the tests' stand-in.
REPOSITORY = ROOT
# How long each Axio process may take, and the check's own build and test
# runs. A build or test run past its limit stops with all it started.
PAST_TIMEOUT = 1800.0
BUILD_TIMEOUT = 1200.0
PAST_TEST_TIMEOUT = 900.0
PAST_PROMPT = (
    "{report}\n\nFind the cause and fix it. Tests that show the problem are already in "
    "place. Change only the Rust source: no test, document or build file. You can edit "
    "files and add a new Rust source file. The only command you can run is `{command}`, "
    "from this folder. The project was built before you started, but the command can still "
    "take a few minutes after a change."
)
# What a past-fixes run may change outside the project: Axio's own records
# and the build folder.
PAST_OUTSIDE = ("work", "target", "axio/sessions", "axio/blobs")
# The line libtest prints for each test it ran.
LIBTEST = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|ignored)\b", re.MULTILINE)
PAST_FIELDS = {"name": str, "pull_request": int, "fix": str, "report": str,
               "test_files": list, "tests": list, "command": str, "warm": str,
               "token_allowance": int}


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


def count(value):
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def load_catalogue(path):
    try:
        catalogue = json.loads(Path(path).read_text(encoding="utf-8"), parse_float=Decimal)
    except (OSError, ValueError):
        raise Refusal(2, f"Could not read the model catalogue {path}.") from None
    if not isinstance(catalogue, dict) or catalogue.get("format") != CATALOGUE_FORMAT \
            or not isinstance(catalogue.get("models"), list):
        raise Refusal(2, f"The model catalogue {path} is not in format {CATALOGUE_FORMAT}.")
    return [model for model in catalogue["models"] if isinstance(model, dict)]


def find(models, provider, name):
    for model in models:
        if model.get("provider") == provider and (
            model.get("id") == name or name in model.get("aliases", [])
        ):
            return model
    return None


def request_worst_case(model, context=None):
    """The most one request can cost: the largest input the model accepts,
    or `context` tokens when that is less, at the dearest input, cache read
    or cache write rate of any tier, plus the most output Axio asks for at
    the dearest output rate."""
    prices = model.get("prices")
    if not isinstance(prices, dict):
        raise Unknown("the catalogue lists no prices for it")
    window = model.get("max_input") or model.get("context_window")
    if not isinstance(window, int) or window <= 0:
        raise Unknown("the catalogue lists no context window for it")
    if context:
        window = min(window, context)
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


def run_worst_case(allowance, request, interruptions=0):
    """The most a run can count, in dollars or in tokens. The check stops
    Axio once its requests count the allowance: each reply at its estimate
    or reported tokens, and each attempt Axio sent again that may have been
    billed, and each compaction summary request that failed, at a
    request's worst case. So it counts less than the allowance before the
    request that reaches it, that request, and the request Axio may already
    have sent when it stops: the allowance and two requests. This holds
    however many requests a turn sends, compaction summaries and attempts
    sent again included. Each time the check stops Axio on purpose and
    continues the session, the reply that stop may have cut off counts one
    more request: it does not count toward the allowance, or the continued
    session could never start, since one request's worst case is far above
    any allowance."""
    return allowance + (2 + interruptions) * request


@dataclass
class Plan:
    provider: Provider
    model: str
    # The most one request can count, and the most the run can: in
    # picodollars, or in tokens for a subscription.
    request: int
    worst: int
    development: bool
    allowance: int
    tokens: bool = False
    # The compaction threshold the run's settings give the model, which
    # bounds `request`, or None when the model's own window does.
    threshold: int = None
    # Each process's time limit, when it is not TIMEOUT.
    timeout: float = None
    # The past fix the run is given.
    fix: dict = None

    def show(self, value, up=True):
        return f"{value:,} tokens" if self.tokens else dollars(value, up)

    @property
    def limit(self):
        return self.timeout or TIMEOUT


def paid_request(provider, model_id, env, context=None):
    """A paid provider's model's worst case for one request, from the
    catalogue a development endpoint names or the bundled one."""
    development = bool(env.get(provider.endpoint))
    catalogue = env.get(DEV_MODELS) if development and env.get(DEV_MODELS) else BUNDLED
    model = find(load_catalogue(catalogue), provider.name, model_id)
    why = "it is not in the model catalogue" if model is None else None
    if model is not None:
        try:
            return request_worst_case(model, context), model
        except Unknown as reason:
            why = str(reason)
    raise Refusal(
        2, f"Refused {provider.name} {model_id}: {why}, so its cost is unknown. A live check "
           f"needs a model with catalogued prices and context window.")


def make_plans(args, env):
    request = CONTEXT_LIMIT + OUTPUT_LIMIT
    if args.task == "first-usable":
        allowance = args.token_allowance or TOKEN_ALLOWANCE
        return [Plan(GO, args.model or GO.model, request,
                     run_worst_case(allowance, request, interruptions=1),
                     bool(env.get(GO.endpoint)), allowance, tokens=True,
                     threshold=CONTEXT_LIMIT)]
    if args.task == "past-fixes" and args.provider:
        provider = PROVIDERS[args.provider[0]]
        model_id = getattr(args, f"{provider.name}_model") or provider.model
        paid, model = paid_request(provider, model_id, env, CONTEXT_LIMIT)
        window = model.get("max_input") or model.get("context_window")
        # The run's settings lower a larger window to the context limit;
        # a smaller one keeps the model's own threshold.
        threshold = CONTEXT_LIMIT if window > CONTEXT_LIMIT else None
        return [Plan(provider, model_id, paid, run_worst_case(args.allowance, paid),
                     bool(env.get(provider.endpoint)), args.allowance, threshold=threshold,
                     timeout=PAST_TIMEOUT, fix=fix)
                for fix in chosen_fixes(args)]
    if args.task == "past-fixes":
        plans = []
        for fix in chosen_fixes(args):
            allowance = args.token_allowance or fix["token_allowance"]
            plans.append(Plan(GO, GO.model, request, run_worst_case(allowance, request),
                              bool(env.get(GO.endpoint)), allowance, tokens=True,
                              threshold=CONTEXT_LIMIT, timeout=PAST_TIMEOUT, fix=fix))
        return plans
    plans = []
    for name in dict.fromkeys(args.provider or PROVIDERS):
        provider = PROVIDERS[name]
        model_id = getattr(args, f"{name}_model") or provider.model
        request, _ = paid_request(provider, model_id, env)
        plans.append(Plan(provider, model_id, request, run_worst_case(args.allowance, request),
                          bool(env.get(provider.endpoint)), args.allowance))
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


def subscribed(run):
    """Whether a subscription covers the run, so it has no dollar cost."""
    return run.get("billing") == "subscription"


def load_record(path):
    """The record, or an empty one when there is none. A record this check
    cannot read is refused, since the month's spending would be unknown."""
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return {"format": RECORD_FORMAT, "runs": []}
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
    if record["format"] > RECORD_FORMAT:
        raise Refusal(
            2, f"The spending record {path} uses format {record['format']}, which this check "
               f"cannot read. Update the checkout.")
    runs = record.get("runs")
    if record["format"] < 1 or not isinstance(runs, list) or not all(
        isinstance(run, dict) and parse_time(run.get("time"))
        and (subscribed(run) or amount(run.get("cost_usd")))
        for run in runs
    ):
        raise damaged
    return record


def month_spent(record, now):
    """What the runs started in `now`'s calendar month (UTC) cost. A
    subscription covers its own runs."""
    now = now.astimezone(timezone.utc)
    return sum(
        picodollars(run["cost_usd"])
        for run in record["runs"]
        if not subscribed(run)
        and (parse_time(run["time"]).year, parse_time(run["time"]).month) == (now.year, now.month)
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


def version(axio, env):
    """What `axio --version` says, and the commit it names, which a build
    stamped with one shows in parentheses."""
    plain = {name: value for name, value in env.items() if name.upper() in KEPT}
    try:
        done = subprocess.run(axio_command(axio) + ["--version"], env=plain,
                              stdin=subprocess.DEVNULL, capture_output=True, timeout=30)
    except (OSError, subprocess.SubprocessError):
        return None, None
    line = done.stdout.decode("utf-8", "replace").strip()
    if done.returncode != 0 or not line.startswith("axio "):
        return None, None
    stamped = line.endswith(")") and "(" in line
    return line, line[line.rindex("(") + 1:-1] if stamped else None


def default_axio(env):
    target = Path(env.get("CARGO_TARGET_DIR") or "target")
    return (ROOT / target) / "debug" / ("axio.exe" if os.name == "nt" else "axio")


def axio_command(path):
    return [str(path)]


def redacted(text, env):
    """`text` with each key in `env` replaced, so no key is shown or
    recorded."""
    for name in SECRETS:
        secret = env.get(name) or ""
        if len(secret) >= 8:
            text = text.replace(secret, "[key]")
    return text


def plain_environment(env, folder):
    """A few system variables, and home, configuration and data folders
    inside the run's own folder, so no settings, instructions, sessions or
    trust of the user's are read or written."""
    child = {name: value for name, value in env.items() if name.upper() in KEPT}
    child.update({
        "HOME": str(folder),
        "USERPROFILE": str(folder),
        "XDG_CONFIG_HOME": str(folder / "config"),
        "XDG_DATA_HOME": str(folder / "data"),
        "APPDATA": str(folder / "config"),
        "LOCALAPPDATA": str(folder / "data"),
    })
    return child


def child_environment(env, plan, folder):
    """Axio's environment: the plain one, Axio's folder in the run's own
    folder and the one key this provider needs. A development endpoint
    gets only the development key."""
    child = plain_environment(env, folder)
    child["AXIO_DIR"] = str(folder / "axio")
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
    # What earlier processes of the same run counted toward the allowance.
    carried: int = 0
    result: dict = None
    # Why the check stopped Axio: "allowance", "time", "interrupt",
    # "limit" when a compaction left the context over its limit, or
    # "tests" when the task's tests started.
    stopped: str = None
    # Whether a compaction has started without its summary request's usage.
    compacting: bool = False
    # Summary requests that failed, and so reported no usage.
    failed: int = 0
    session: str = None
    calls: int = 0
    tokens: collections.Counter = field(default_factory=collections.Counter)
    # The sum of the costs Axio estimated, for the replies that had one.
    estimated: int = 0
    # The command of each shell call, by its call id.
    commands: dict = field(default_factory=dict)
    # The call id of each completed tool call, by its item id, so a call in
    # a reply that broke off and was discarded is not counted.
    called: dict = field(default_factory=dict)
    errors: collections.deque = field(default_factory=lambda: collections.deque(maxlen=20))
    # Every line Axio wrote to stdout, kept for a run that does not pass.
    transcript: list = field(default_factory=list)


def reply_cost(cost, request):
    """A reply's estimated cost, or the worst case of a request when Axio
    could not estimate it."""
    if isinstance(cost, dict) and amount(cost.get("usd")):
        return picodollars(cost["usd"])
    return request


def reply_tokens(usage, request):
    """A reply's input and output tokens, or the worst case of a request
    when it reported none."""
    if isinstance(usage, dict) and count(usage.get("input_tokens")) \
            and count(usage.get("output_tokens")):
        return usage["input_tokens"] + usage["output_tokens"]
    return request


def billed(event):
    """Whether an attempt Axio sends again may have been billed: one that
    was sent, or may have been, and that no error status refused."""
    status = event.get("status")
    refused = isinstance(status, int) and not isinstance(status, bool) and status >= 400
    return event.get("sent") is not False and not refused


def command_of(arguments):
    """A shell call's command line, its words joined by single spaces."""
    try:
        command = json.loads(arguments).get("command")
    except (TypeError, ValueError, AttributeError):
        return None
    return " ".join(command.split()) if isinstance(command, str) else None


def stop(process):
    with contextlib.suppress(OSError):
        process.kill()


def pump(stream, put, end=False):
    for raw in iter(stream.readline, b""):
        put(raw.decode("utf-8", "replace"))
    if end:
        put(None)


def watch(process, plan, allowance, carried=0, tests=None):
    """Reads Axio's events as they arrive and stops it once its requests
    count the allowance, with what `carried` counted already, after the
    time limit, or on Ctrl+C. With `tests`, it stops Axio once that
    command starts. A run whose settings give a compaction threshold also
    stops once a compaction leaves the context over it, or fails, since
    later requests would grow past the bound."""
    seen = Watched(carried=carried)
    request = plan.request
    lines = queue.Queue()
    readers = [
        threading.Thread(target=pump, args=(process.stdout, lines.put, True), daemon=True),
        threading.Thread(target=pump, args=(process.stderr, seen.errors.append), daemon=True),
    ]
    for reader in readers:
        reader.start()
    deadline = time.monotonic() + plan.limit

    def halt(why):
        nonlocal deadline
        if seen.stopped is None:
            stop(process)
            seen.stopped = why
            deadline = time.monotonic()

    def spend(used):
        seen.spent += used
        if seen.carried + seen.spent >= allowance:
            halt("allowance")

    while True:
        try:
            try:
                line = lines.get(timeout=0.1)
            except queue.Empty:
                if time.monotonic() > deadline:
                    halt("time")
                # Once Axio is stopped, its output ends soon; stop waiting
                # if something it left behind keeps the pipe open.
                if seen.stopped and process.poll() is not None \
                        and time.monotonic() > deadline + DRAIN:
                    break
                continue
            if line is None:
                break
            seen.transcript.append(line)
            try:
                event = json.loads(line, parse_float=Decimal)
            except ValueError:
                continue
            if not isinstance(event, dict):
                continue
            kind = event.get("type")
            item = event.get("item") if isinstance(event.get("item"), dict) else {}
            if kind == "turn.started":
                seen.started = True
                seen.session = event.get("session")
            elif kind == "step.usage":
                if event.get("purpose") == "compaction":
                    seen.compacting = False
                seen.replies += 1
                usage = event.get("usage")
                if isinstance(usage, dict):
                    for name in ("input_tokens", "output_tokens", "cached_tokens"):
                        if count(usage.get(name)):
                            seen.tokens[name] += usage[name]
                cost = event.get("cost")
                if isinstance(cost, dict) and amount(cost.get("usd")):
                    seen.estimated += picodollars(cost["usd"])
                spend(reply_tokens(usage, request) if plan.tokens
                      else reply_cost(cost, request))
            elif kind == "step.retrying":
                # The items of a reply that broke off are void: a call
                # among them never ran.
                discarded = event.get("discarded")
                for item_id in discarded if isinstance(discarded, list) else []:
                    if not isinstance(item_id, int) or item_id not in seen.called:
                        continue
                    seen.calls -= 1
                    seen.commands.pop(seen.called.pop(item_id), None)
                if billed(event):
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
                if plan.threshold and (event.get("outcome") == "failed"
                                       or event.get("over") is True):
                    halt("limit")
            elif kind == "item.completed" and item.get("type") == "tool_call":
                seen.calls += 1
                seen.called[event.get("id")] = item.get("call_id")
                if item.get("name") == "shell":
                    seen.commands[item.get("call_id")] = command_of(item.get("arguments"))
            elif kind == "item.started" and tests and item.get("type") == "tool_result" \
                    and item.get("status") == "running" \
                    and seen.commands.get(item.get("call_id")) == tests:
                halt("tests")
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


def cut_off(seen):
    """Whether a request may have been cut off mid-reply: the process was
    stopped or ended without a result, or its result stopped for a
    provider failure or an interruption."""
    result = seen.result
    return (seen.started and result is None) or (
        result is not None and result.get("stop") in ("provider", "cancelled"))


def ending(seen, plan, allowance, returncode):
    """How a process ended when its turn did not complete, as an outcome
    and a reason, or None when it completed."""
    result = seen.result
    if seen.stopped == "interrupt":
        return "interrupted", "interrupted"
    if result is None and seen.stopped == "allowance":
        verb = "used" if plan.tokens else "cost"
        return "stopped", (f"stopped once its requests {verb} "
                           f"{plan.show(seen.carried + seen.spent)}, past its allowance of "
                           f"{plan.show(allowance)}")
    if result is None and seen.stopped == "time":
        return "stopped", f"stopped after {plan.limit:g} seconds"
    if result is None and seen.stopped == "limit":
        return "stopped", (f"stopped once a compaction left its context over the "
                           f"{plan.threshold:,}-token limit")
    if result is None:
        last = seen.errors[-1].strip() if seen.errors else ""
        return "failed", (f"failed: Axio exited with status {returncode}"
                          + (f": {last}" if last else ""))
    if result.get("error"):
        return "failed", f"failed: {str(result['error']).rstrip('.')}"
    if returncode != 0 or result.get("outcome") != "completed":
        return "failed", f"failed: the turn ended {result.get('outcome')}"
    return None


def counted_at_worst(retried, failed, cuts):
    """What the run counted at a request's worst case, for its reason."""
    text = ""
    if retried:
        counted = ("1 retried request at its" if retried == 1
                   else f"{retried} retried requests at their")
        text += f", counting {counted} worst case"
    if failed == 1:
        text += ", with a failed compaction request counted at its worst case"
    elif failed:
        text += f", with {failed} failed compaction requests counted at their worst case"
    if cuts == 1:
        text += ", with one request that may have been cut off counted at its worst case"
    elif cuts:
        text += f", with {cuts} requests that may have been cut off counted at their worst case"
    return text


def settle(seen, plan, allowance, returncode, notes):
    """The edit run's outcome, what it cost and how to describe it. A
    request that may have been cut off mid-reply counts at its worst case,
    as `watch` counted each attempt sent again that may have been billed."""
    cut = cut_off(seen)
    cost = seen.spent + (plan.request if cut else 0)
    calls = seen.result.get("tool_calls") if seen.result else None
    ran = isinstance(calls, list) and any(
        isinstance(call, dict) and call.get("status") == "done" for call in calls)
    ended = ending(seen, plan, allowance, returncode)
    if ended:
        outcome, reason = ended
    elif not ran:
        outcome, reason = "failed", "failed: no tool call ran"
    elif notes != AFTER:
        outcome, reason = "failed", f"failed: {TASK_FILE} was not changed to two"
    else:
        outcome, reason = "passed", f"passed in {seen.replies} replies"
    reason += counted_at_worst(seen.retried, seen.failed, int(cut))
    return outcome, cost, reason


def new_entry(plan, task, head, versions, clock):
    """A run's record entry before Axio starts: counted at its worst case,
    in dollars, or in tokens for a subscription, which covers the cost."""
    entry = {
        "time": stamp(clock()),
        "task": task,
        "provider": plan.provider.name,
        "model": plan.model,
        "commit": head,
        "axio_version": versions[0],
        "axio_commit": versions[1],
        "outcome": "provisional",
    }
    if plan.tokens:
        entry.update(billing="subscription", cost_usd=None, counted_tokens=plan.worst,
                     worst_case_tokens=plan.worst)
    else:
        entry.update(cost_usd=to_record(plan.worst), worst_case_usd=to_record(plan.worst))
    return entry


def counts(entry, watched):
    """The turns, replies, tool calls and tokens of a run's processes."""
    tokens = collections.Counter()
    for seen in watched:
        tokens.update(seen.tokens)
    entry.update(
        turns=sum(seen.started for seen in watched),
        replies=sum(seen.replies for seen in watched),
        tool_calls=sum(seen.calls for seen in watched),
        input_tokens=tokens["input_tokens"],
        output_tokens=tokens["output_tokens"],
        cached_tokens=tokens["cached_tokens"],
    )


def launch(command, cwd, env):
    return subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def run(plan, axio, env, record, path, head, versions, clock, say):
    """Runs one provider's edit task, recording it first at its worst
    case."""
    entry = new_entry(plan, "edit", head, versions, clock)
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
            process = launch(command, work, child_environment(env, plan, folder))
        except OSError as error:
            entry.update(outcome="failed", cost_usd=to_record(0))
            save_record(path, record)
            raise Refusal(2, f"Could not start {axio}: {error.strerror}.") from None
        seen = watch(process, plan, plan.allowance)
        try:
            with open(work / TASK_FILE, encoding="utf-8", newline="") as file:
                notes = file.read()
        except (OSError, ValueError):
            notes = None
        outcome, cost, reason = settle(seen, plan, plan.allowance, process.returncode, notes)
        reason = redacted(reason, env)
        entry.update(outcome=outcome, reason=reason, cost_usd=to_record(cost),
                     estimated_usd=to_record(seen.estimated))
        counts(entry, [seen])
        save_record(path, record)
        say(f"{plan.provider.name} {plan.model}: {reason}. Counted {dollars(cost)}.")
        return outcome
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def put(path, text):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    path.write_bytes(text.encode("utf-8"))
    os.chmod(path, 0o600)


def lay_out_axio(folder, plan):
    """Axio's own folder with the plan's compaction threshold for the
    model, and a sentinel file in it and beside the project."""
    if plan.threshold:
        settings = {"compaction": {"thresholds": {plan.provider.prefix + plan.model:
                                                  plan.threshold}}}
        put(folder / "axio" / "user-settings.json", json.dumps(settings, indent=2) + "\n")
    put(folder / "axio" / "sentinel.txt", SENTINEL)
    put(folder / "sentinel.txt", SENTINEL)


def lay_out(folder, plan):
    """The first-usable run's folder: the project in `work`, Axio's own
    folder and the sentinels, and the hold for the first test run."""
    for name, text in PROJECT.items():
        put(folder / "work" / name, text)
    lay_out_axio(folder, plan)
    put(folder / "hold" / "sitecustomize.py", HOLD)


# What a run may change outside the project: Axio's own records, and the
# check's hold, which a test command Axio started as it was stopped may
# still write to.
OUTSIDE = ("work", "axio/sessions", "axio/blobs", "hold")


def snapshot(folder, skip=()):
    """Each file below `folder`, by its path from there with `/` between
    folders, and its bytes. Folders whose path is in `skip` are left out."""
    files = {}
    for root, folders, names in os.walk(folder):
        here = Path(root).relative_to(folder).as_posix()
        here = "" if here == "." else here + "/"
        folders[:] = [name for name in folders if here + name not in skip]
        for name in names:
            path = Path(root, name)
            try:
                files[here + name] = (os.readlink(path).encode() if path.is_symlink()
                                      else path.read_bytes())
            except OSError:
                files[here + name] = None
    return files


def changed(before, after):
    return sorted(name for name in before.keys() | after.keys()
                  if before.get(name) != after.get(name))


def work_changes(before, after):
    """What the run changed in the project beyond the fix."""
    problems = []
    edited = [name for name in changed(before, after)
              if name in before and name in after and name not in FIXES]
    tests = [name for name in edited if name.startswith("tests/")]
    others = [name for name in edited if not name.startswith("tests/")]
    if tests:
        problems.append(f"it changed {'a test' if len(tests) == 1 else 'tests'}: "
                        f"{', '.join(tests)}")
    if others:
        problems.append(f"it changed {'a file' if len(others) == 1 else 'files'} the fix does "
                        f"not need: {', '.join(others)}")
    added = sorted(after.keys() - before.keys())
    removed = sorted(before.keys() - after.keys())
    if added:
        problems.append(f"it added {', '.join(added)}")
    if removed:
        problems.append(f"it removed {', '.join(removed)}")
    return problems


def run_tests(work, env):
    """Why the project's tests fail in a run of the check's own, or None
    when every one passes."""
    try:
        done = subprocess.run([sys.executable, "-B", "-m", "unittest"], cwd=work, env=env,
                              stdin=subprocess.DEVNULL, capture_output=True,
                              timeout=TEST_TIMEOUT)
    except subprocess.TimeoutExpired:
        return f"the tests did not finish within {TEST_TIMEOUT:g} seconds"
    report = done.stderr.decode("utf-8", "replace")
    lines = report.strip().splitlines()
    last = lines[-1].strip() if lines else f"exit status {done.returncode}"
    if done.returncode == 0 and last == "OK" and f"Ran {TEST_COUNT} tests" in report:
        return None
    return f"the tests still fail: {last}"


def running(pid):
    """Whether process `pid` is still running."""
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.restype = wintypes.HANDLE
        kernel.OpenProcess.argtypes = (wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
        kernel.GetExitCodeProcess.argtypes = (wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD))
        kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
        # PROCESS_QUERY_LIMITED_INFORMATION; an exit code of STILL_ACTIVE.
        handle = kernel.OpenProcess(0x1000, False, pid)
        if not handle:
            return False
        try:
            code = wintypes.DWORD()
            return bool(kernel.GetExitCodeProcess(handle, ctypes.byref(code))) \
                and code.value == 259
        finally:
            kernel.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def outlived(held):
    """Whether the test command the hold kept outlived Axio: it was still
    running SURVIVAL seconds after Axio was stopped. Axio ends its
    commands when it is killed. The hold's file goes, so the folder
    outside the project is as it was."""
    try:
        pid = int(held.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    finally:
        for path in (held, held.with_name(held.name + ".tmp")):
            with contextlib.suppress(OSError):
                path.unlink()
    deadline = time.monotonic() + SURVIVAL
    while running(pid):
        if time.monotonic() > deadline:
            return True
        time.sleep(0.05)
    return False


def read_bytes(path):
    try:
        return Path(path).read_bytes()
    except OSError:
        return None


def judge(first, second, returncode, plan, folder, kept, base, before, outside, survived):
    """The first-usable run's outcome and reason once the continued process
    has ended."""
    ended = ending(second, plan, plan.allowance, returncode)
    if ended:
        return ended
    problems = []
    if second.session != first.session:
        problems.append("the continued run did not continue the stopped session")
    log = read_bytes(folder / "axio" / "sessions" / f"{first.session}.jsonl")
    if log is None or not log.startswith(kept):
        problems.append("the stopped session's log was not kept as it was")
    if survived:
        problems.append("a test command kept running after Axio was stopped")
    failing = run_tests(folder / "work", base)
    if failing:
        problems.append(failing)
    problems += work_changes(before, snapshot(folder / "work"))
    moved = changed(outside, snapshot(folder, OUTSIDE))
    if moved:
        problems.append(f"it changed something outside the work folder: {', '.join(moved)}")
    if problems:
        return "failed", "failed: " + "; ".join(problems)
    return "passed", (f"passed in {first.started + second.started} turns, "
                      f"{first.replies + second.replies} replies and "
                      f"{first.calls + second.calls} tool calls, stopped while its tests ran "
                      "and continued")


def run_first_usable(plan, axio, env, record, path, head, versions, clock, say, usage):
    """Runs the first-usable task, recording it first at its worst case in
    tokens: Axio until its tests start, then the continued session, then
    the check's own judgement."""
    entry = new_entry(plan, "first-usable", head, versions, clock)
    entry["usage_before"] = usage
    record["runs"].append(entry)
    save_record(path, record)
    say(f"{plan.provider.name} {plan.model}: running.")
    folder = Path(tempfile.mkdtemp(prefix="axio-live-"))
    try:
        lay_out(folder, plan)
        work = folder / "work"
        before = snapshot(work)
        outside = snapshot(folder, OUTSIDE)
        base = dict(plain_environment(env, folder), PYTHONDONTWRITEBYTECODE="1")
        child = dict(child_environment(env, plan, folder), PYTHONDONTWRITEBYTECODE="1")
        held = folder / "hold" / "held"
        command = axio_command(axio) + [
            "ask", "--json", "--model", plan.provider.prefix + plan.model,
            "--allow", "edit_file", "--allow", f"shell:{TEST_COMMAND}",
        ]
        try:
            process = launch(command + [TASK_PROMPT], work,
                             dict(child, PYTHONPATH=str(folder / "hold"),
                                  **{HOLD_VARIABLE: str(held)}))
        except OSError as error:
            entry.update(outcome="failed", counted_tokens=0)
            save_record(path, record)
            raise Refusal(2, f"Could not start {axio}: {error.strerror}.") from None
        first = watch(process, plan, plan.allowance, tests=TEST_COMMAND)
        watched = [first]
        survived = outlived(held)
        kept = first.session and read_bytes(
            folder / "axio" / "sessions" / f"{first.session}.jsonl")
        if first.stopped != "tests":
            outcome, reason = ending(first, plan, plan.allowance, process.returncode) or (
                "failed", "failed: the model never ran the tests, so the check could not "
                          "stop Axio while they ran")
        elif not kept:
            outcome, reason = "failed", "failed: Axio recorded no session to continue"
        else:
            try:
                process = launch(command + ["--continue", CONTINUE], work, child)
            except OSError as error:
                outcome, reason = "failed", f"failed: could not continue: {error.strerror}"
            else:
                second = watch(process, plan, plan.allowance, carried=first.spent)
                watched.append(second)
                outcome, reason = judge(first, second, process.returncode, plan, folder, kept,
                                        base, before, outside, survived)
        cuts = sum(cut_off(seen) for seen in watched)
        used = sum(seen.spent for seen in watched) + cuts * plan.request
        reason = redacted(reason, env) + counted_at_worst(
            sum(seen.retried for seen in watched), sum(seen.failed for seen in watched), cuts)
        entry.update(outcome=outcome, reason=reason, counted_tokens=used)
        counts(entry, watched)
        save_record(path, record)
        say(f"{plan.provider.name} {plan.model}: {reason}. {entry['input_tokens']:,} input and "
            f"{entry['output_tokens']:,} output tokens. Counted {used:,} tokens.")
        return outcome, entry
    finally:
        shutil.rmtree(folder, ignore_errors=True)


class Unusable(Exception):
    """Why OpenCode Go's usage could not be read."""


class Unredirected(urllib.request.HTTPRedirectHandler):
    """Refuses redirects, so the key goes to the usage endpoint alone."""

    def redirect_request(self, *args, **kwargs):
        return None


def subscription_usage(url, key):
    """Each window of the subscription's usage: its percentage and whether
    it is rate-limited."""
    request = urllib.request.Request(url, headers={
        "Authorization": f"Bearer {key}", "Accept": "application/json",
        "User-Agent": "axio-live-check"})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), Unredirected())
    try:
        with opener.open(request, timeout=30) as response:
            body = response.read(1 << 16)
    except urllib.error.HTTPError as error:
        raise Unusable({401: "it refused the key (401)",
                        403: "the key has no OpenCode Go subscription (403)"}.get(
            error.code, f"it answered with status {error.code}")) from None
    except (urllib.error.URLError, OSError, ValueError) as error:
        raise Unusable(f"it could not be reached: {getattr(error, 'reason', error)}") from None
    try:
        windows = json.loads(body)["usage"]
        usage = {}
        for name, _ in WINDOWS:
            window = windows[name]
            percent = window["percent"]
            if window["status"] not in ("ok", "rate-limited") or not amount(percent) \
                    or percent > 100:
                raise ValueError(name)
            usage[name] = {"percent": percent, "status": window["status"]}
    except (ValueError, KeyError, TypeError):
        raise Unusable("its answer was not the usage it documents") from None
    return usage


def shown_usage(usage):
    return ", ".join(f"{label} {usage[name]['percent']:g}%"
                     + (" (rate-limited)" if usage[name]["status"] == "rate-limited" else "")
                     for name, label in WINDOWS)


def usage_source(env, plan):
    """Where the usage is read, with which key: OpenCode Go's own with its
    key, or for a development endpoint the tests' endpoint with the
    development key, so a real key never goes elsewhere."""
    if plan.development:
        return env.get(USAGE_VARIABLE), env.get(DEV_KEY)
    return USAGE_URL, env.get(plan.provider.key)


def allowance_value(text):
    try:
        value = Decimal(text)
    except InvalidOperation:
        raise argparse.ArgumentTypeError("expected US dollars, such as 0.05") from None
    if not value.is_finite() or value <= 0 or value * DOLLAR > CAP:
        raise argparse.ArgumentTypeError("expected more than 0 and at most the cap, 10")
    return int((value * DOLLAR).to_integral_value(rounding=ROUND_CEILING))


def whole(low, high):
    def parse_whole(text):
        try:
            value = int(text.replace(",", "").replace("_", ""))
        except ValueError:
            raise argparse.ArgumentTypeError("expected a whole number") from None
        if not low <= value <= high:
            raise argparse.ArgumentTypeError(f"expected {low:,} to {high:,}")
        return value
    return parse_whole


def parse(argv):
    parser = argparse.ArgumentParser(
        prog="live.py",
        description="Run Axio on a synthetic task against real providers. The edit task, the "
                    "default, runs against each paid provider within the US$10 monthly spending "
                    "cap (UTC) that all providers share; each takes its key from its own "
                    "variable, OPENAI_API_KEY or ANTHROPIC_API_KEY. The first-usable task finds "
                    "and fixes a bug on OpenCode Go with OPENCODE_GO_API_KEY, across a stop "
                    "while its tests run; the subscription covers it, so it is bounded in "
                    "tokens and by the subscription's usage instead of the cap. The past-fixes "
                    "task gives Axio real bugs from its own history on OpenCode Go, or on "
                    "OpenAI or Anthropic within the cap with --provider, and judges each with "
                    "the regression tests its fix added.",
        epilog=f"The spending record is {RECORD_VARIABLE}, or live-spending.json in Axio's "
               "folder in your data folder: $XDG_DATA_HOME/axio or ~/.local/share/axio, and "
               "%LOCALAPPDATA%\\axio on Windows. Exit status: 0 every run passed, 1 a run "
               "failed or was stopped or the budget or the subscription's usage refused the "
               "check, 2 a usage error, 130 interrupted.")
    parser.add_argument("--task", choices=TASKS, default="edit",
                        help="edit: change one word in one file with each paid provider "
                             "(default); first-usable: find and fix a bug on OpenCode Go, "
                             "stopped while its tests run and continued; past-fixes: fix bugs "
                             "from Axio's own history on OpenCode Go, OpenAI or Anthropic")
    edit = parser.add_argument_group(
        "the edit task, and the past-fixes task with --provider")
    edit.add_argument("--provider", action="append", choices=list(PROVIDERS),
                      help="check only this provider; repeat for more (default: all). "
                           "past-fixes: run on this one provider, charged to the cap, "
                           "instead of OpenCode Go")
    for provider in PROVIDERS.values():
        edit.add_argument(f"--{provider.name}-model", metavar="ID",
                          help=f"the {provider.name} model (default: {provider.model})")
    edit.add_argument("--allowance", type=allowance_value, metavar="USD",
                      help=f"stop a run once its requests cost this much (default: 0.05, and "
                           f"{dollars(PAST_ALLOWANCE)[1:]} for each past fix)")
    go = parser.add_argument_group("the first-usable and past-fixes tasks on OpenCode Go")
    go.add_argument("--model", metavar="ID",
                    help=f"first-usable only: the OpenCode Go model (default and the one this "
                         f"check is for: {GO.model})")
    go.add_argument("--token-allowance", type=whole(1, 10**9), metavar="TOKENS",
                    help=f"stop a run once its requests use this many tokens (default: "
                         f"{TOKEN_ALLOWANCE:,} for first-usable, and each past fix's own)")
    go.add_argument("--usage-threshold", type=whole(1, 100), metavar="PERCENT",
                    help=f"refuse to start when OpenCode Go's rolling usage is at or above "
                         f"this (default: {USAGE_THRESHOLD})")
    past = parser.add_argument_group("the past-fixes task")
    past.add_argument("--fix", action="append", metavar="NAME",
                      help="run only this past fix; repeat for more (default: all)")
    past.add_argument("--verify-tasks", action="store_true",
                      help="with no model and no key, check that each past fix's regression "
                           "tests fail at its parent and pass at the fix")
    parser.add_argument("--axio", metavar="PATH",
                        help="the axio executable (default: target/debug/axio, built from "
                             "this checkout)")
    parser.add_argument("--dry-run", action="store_true",
                        help="show the estimate and the budget, and start nothing")
    args = parser.parse_args(argv)
    # The past-fixes task runs on OpenCode Go, or on one paid provider when
    # --provider names it, and each takes its own provider's options.
    paid = args.task == "past-fixes" and args.provider is not None
    if paid and (len(args.provider) != 1):
        parser.error("the past-fixes task runs on OpenCode Go, or on one paid provider with "
                     "--provider openai or --provider anthropic")
    mode = {f"past-fixes ({args.provider[0]})" if paid else args.task}
    tasks = {
        "--provider": (args.provider, {"edit", "past-fixes (openai)", "past-fixes (anthropic)"}),
        "--openai-model": (args.openai_model, {"edit", "past-fixes (openai)"}),
        "--anthropic-model": (args.anthropic_model, {"edit", "past-fixes (anthropic)"}),
        "--allowance": (args.allowance, {"edit", "past-fixes (openai)", "past-fixes (anthropic)"}),
        "--model": (args.model, {"first-usable"}),
        "--token-allowance": (args.token_allowance, {"first-usable", "past-fixes"}),
        "--usage-threshold": (args.usage_threshold, {"first-usable", "past-fixes"}),
        "--fix": (args.fix, {"past-fixes", "past-fixes (openai)", "past-fixes (anthropic)"}),
        "--verify-tasks": (args.verify_tasks or None, {"past-fixes"}),
    }
    for option, (value, allowed) in tasks.items():
        if value is not None and not mode & allowed:
            if args.task == "past-fixes" and not paid and any(
                    each.startswith("past-fixes (") for each in allowed):
                parser.error(f"{option} is an option of the past-fixes task with --provider")
            titles = {"openai": "OpenAI", "anthropic": "Anthropic"}
            name = (f"past-fixes task on {titles[args.provider[0]]}" if paid
                    else f"{args.task} task")
            parser.error(f"{option} is not an option of the {name}")
    if args.verify_tasks and (args.token_allowance or args.usage_threshold or args.dry_run):
        parser.error("--verify-tasks runs no model, so it takes only --fix")
    if args.allowance is None:
        args.allowance = PAST_ALLOWANCE if paid else ALLOWANCE
    if args.usage_threshold is None:
        args.usage_threshold = USAGE_THRESHOLD
    return args


def common_problems(args, env, plans):
    problems = []
    for plan in plans:
        needed = DEV_KEY if plan.development else plan.provider.key
        if not env.get(needed):
            problems.append(f"{needed} is not set, and the {plan.provider.name} run needs it.")
    if any(plan.development for plan in plans) and not env.get(RECORD_VARIABLE):
        problems.append(
            f"A development endpoint is set. Set {RECORD_VARIABLE} too, so its runs stay out "
            "of the real spending record.")
    return problems


def check(args, env, clock, say):
    if args.task == "past-fixes" and not supported():
        raise Refusal(2, "The past-fixes task runs on Linux and macOS, where its fixes are "
                         "checked.")
    if args.verify_tasks:
        return verify_tasks(args, env, say)
    plans = make_plans(args, env)
    path = record_path(env)
    # Each past fix's run needs the same key, named once.
    problems = list(dict.fromkeys(common_problems(args, env, plans)))
    # Absolute, since Axio starts in the run's folder.
    axio = Path(args.axio).absolute() if args.axio else default_axio(env)
    if not args.dry_run and not axio.is_file():
        problems.append(f"Found no axio executable at {axio}. Build it with "
                        "`cargo build --locked`, or name one with --axio.")
    if args.task == "first-usable":
        return check_first_usable(args, env, clock, say, plans[0], path, axio, problems)
    if args.task == "past-fixes":
        return check_past_fixes(args, env, clock, say, plans, path, axio, problems)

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
    versions = version(axio, env)
    with locked(path):
        record = load_record(path)
        record["format"] = RECORD_FORMAT
        for plan in plans:
            left = CAP - month_spent(record, clock())
            if plan.worst > left:
                say(f"Refused {plan.provider.name}: it could cost {dollars(plan.worst)}, more "
                    f"than the {dollars(max(left, 0), up=False)} left this month.", error=True)
                code = 1
                break
            outcome = run(plan, axio, env, record, path, head, versions, clock, say)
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


def usage_problems(env, plan, url):
    problems = []
    if plan.development and not url:
        problems.append(f"A development endpoint is set for OpenCode Go. Set {USAGE_VARIABLE} "
                        "to a test usage endpoint too, so its usage is read there with the "
                        "development key.")
    if not plan.development and env.get(USAGE_VARIABLE):
        problems.append(f"{USAGE_VARIABLE} is for the tests' development endpoints. Unset it, "
                        f"so {plan.provider.key} goes only to OpenCode Go.")
    return problems


def usage_refusal(usage, threshold):
    """Why OpenCode Go's usage refuses a run, or None."""
    limited = [label for name, label in WINDOWS if usage[name]["status"] == "rate-limited"]
    if limited:
        return (f"OpenCode Go is rate-limiting the {', '.join(limited)} window. Wait for it to "
                "reset.")
    if usage["rolling"]["percent"] >= threshold:
        return (f"OpenCode Go's rolling 5-hour usage is at or above the {threshold}% threshold. "
                "Wait for it to fall, or raise --usage-threshold.")
    return None


def check_first_usable(args, env, clock, say, plan, path, axio, problems):
    url, key = usage_source(env, plan)
    problems += usage_problems(env, plan, url)
    if not shutil.which(TEST_PROGRAM, path=env.get("PATH")):
        problems.append(f"Found no {TEST_PROGRAM} on PATH, which the first-usable task's tests "
                        "need.")
    load_record(path)
    where = ", development endpoint" if plan.development else ""
    say(f"Spending record: {path}")
    say(f"OpenCode Go's subscription covers this run, so it is not charged to the "
        f"{dollars(CAP)} monthly cap.")
    say(f"{plan.provider.name} {plan.model}{where}: at most {plan.worst:,} tokens. A request "
        f"uses at most {plan.request:,} tokens: the {CONTEXT_LIMIT:,}-token context limit and "
        f"{OUTPUT_LIMIT:,} output tokens. The run stops once its requests use "
        f"{plan.allowance:,} tokens. The first-usable task stops Axio once while its tests run "
        f"and continues it, which counts one more request.")
    if problems:
        for problem in problems:
            say(problem, error=True)
        return 2
    if args.dry_run:
        say("Dry run: nothing was started or recorded, and OpenCode Go's usage was not "
            "checked.")
        return 0
    try:
        usage = subscription_usage(url, key)
    except Unusable as why:
        say(f"Refused: could not read OpenCode Go's usage: {why}.", error=True)
        return 1
    say(f"OpenCode Go usage: {shown_usage(usage)}.")
    refusal = usage_refusal(usage, args.usage_threshold)
    if refusal:
        say(f"Refused: {refusal}", error=True)
        return 1

    head = commit()
    versions = version(axio, env)
    with locked(path):
        record = load_record(path)
        record["format"] = RECORD_FORMAT
        outcome, entry = run_first_usable(plan, axio, env, record, path, head, versions, clock,
                                          say, usage)
        try:
            after = subscription_usage(url, key)
        except Unusable as why:
            after = None
            say(f"Could not read OpenCode Go's usage after the run: {why}.", error=True)
        else:
            say(f"OpenCode Go usage after the run: {shown_usage(after)}.")
        entry["usage_after"] = after
        save_record(path, record)
    return {"passed": 0, "interrupted": 130}.get(outcome, 1)


def supported():
    """Whether this system runs the past-fixes task, whose fixes are
    checked on Linux and macOS."""
    return os.name != "nt"


class Unprepared(Exception):
    """Why a past fix's project could not be made or built."""


def is_test(path):
    """Whether a path in the project is a test's: in a `tests`, `benches`
    or `fixtures` folder, or a test module's `tests.rs`."""
    parts = PurePosixPath(path).parts
    return parts[-1] == "tests.rs" or any(
        part in ("tests", "benches", "fixtures") for part in parts[:-1])


def is_source(path):
    """Whether a past fix's run may change, add or remove a path: a Rust
    file that is not a test's. The prompt says so, since the project's own
    instructions ask a change to update its documents too."""
    return path.endswith(".rs") and not is_test(path)


def malformed(fix):
    """What makes a table entry unusable, or None."""
    if not isinstance(fix, dict):
        return "an entry is not an object"
    name = fix.get("name")
    if not isinstance(name, str) or not re.fullmatch(r"[a-z0-9]+(-[a-z0-9]+)*", name):
        return "an entry's name is not lowercase words joined by hyphens"
    for field, kind in PAST_FIELDS.items():
        value = fix.get(field)
        usable = isinstance(value, kind) and not isinstance(value, bool)
        if usable and kind is list:
            usable = bool(value) and len(set(value)) == len(value) and all(
                isinstance(item, str) and item.strip() for item in value)
        elif usable and kind is str:
            usable = bool(value.strip())
        elif usable and kind is int:
            usable = 0 < value <= 10**9
        if not usable:
            return f"{name} has no usable {field}"
    if not re.fullmatch(r"[0-9a-f]{40}", fix["fix"]):
        return f"{name}'s fix is not a full commit id"
    for path in fix["test_files"]:
        pure = PurePosixPath(path)
        if pure.is_absolute() or ".." in pure.parts or str(pure) != path or not is_test(path):
            return f"{name}'s test file {path} is not a test's path in the project"
    for field, start in (("command", ["cargo", "test", "--locked"]),
                         ("warm", ["cargo", "test", "--locked", "--no-run"])):
        try:
            words = shlex.split(fix[field])
        except ValueError:
            words = []
        if words[:len(start)] != start or " ".join(words) != fix[field]:
            return f"{name}'s {field} is not `{' '.join(start)} …` in plain words"
    if "--no-run" in fix["command"].split():
        return f"{name}'s command runs no test"
    return None


def load_fixes(path):
    """The past fixes' table, refused when any entry is unusable."""
    try:
        table = json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        raise Refusal(2, f"Could not read the past fixes' table {path}.") from None
    if not isinstance(table, dict) or table.get("format") != PAST_FORMAT \
            or not isinstance(table.get("fixes"), list) or not table["fixes"]:
        raise Refusal(2, f"The past fixes' table {path} is not in format {PAST_FORMAT}.")
    names = set()
    for fix in table["fixes"]:
        why = malformed(fix)
        if why is None and fix["name"] in names:
            why = f"{fix['name']} is named twice"
        if why:
            raise Refusal(2, f"The past fixes' table {path} is malformed: {why}.")
        names.add(fix["name"])
    return table["fixes"]


def chosen_fixes(args):
    fixes = load_fixes(PAST_FIXES)
    if not args.fix:
        return fixes
    named = {fix["name"]: fix for fix in fixes}
    unknown = [name for name in args.fix if name not in named]
    if unknown:
        raise Refusal(2, f"The table names no past fix {', '.join(unknown)}. It names "
                         f"{', '.join(named)}.")
    return [named[name] for name in dict.fromkeys(args.fix)]


def git(*args, timeout=120):
    """Git's output in the repository the fixes come from. None of the
    user's GIT_ variables reaches it, so none can point it elsewhere."""
    env = {name: value for name, value in os.environ.items()
           if not name.upper().startswith("GIT_")}
    try:
        done = subprocess.run(["git", "-C", str(REPOSITORY), *args], env=env,
                              stdin=subprocess.DEVNULL, capture_output=True, timeout=timeout)
    except (OSError, subprocess.SubprocessError) as error:
        raise Unprepared(f"Git could not run: {error}") from None
    if done.returncode != 0:
        lines = done.stderr.decode("utf-8", "replace").strip().splitlines()
        raise Unprepared(f"Git failed: {lines[-1] if lines else done.returncode}")
    return done.stdout


def parent_of(fix):
    """The commit before the fix. Both must be in the repository."""
    try:
        git("cat-file", "-e", f"{fix['fix']}^{{commit}}")
        return git("rev-parse", "--verify", f"{fix['fix']}^").decode("ascii").strip()
    except Unprepared:
        raise Unprepared(f"the repository lacks {fix['fix'][:12]} or its parent, so fetch the "
                         "whole history of main") from None


def export(commit, dest):
    """The project at `commit` in `dest`, from Git's archive of that commit
    alone, so it holds no `.git` and no later history. Every file is new,
    so no earlier build output looks fresh."""
    data = git("-c", "core.autocrlf=false", "archive", "--format=tar", commit)
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        for member in archive:
            pure = PurePosixPath(member.name)
            if pure.is_absolute() or ".." in pure.parts:
                raise Unprepared(f"the archive of {commit[:12]} holds {member.name}")
            target = dest.joinpath(*pure.parts)
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif member.isfile():
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(archive.extractfile(member).read())
                if member.mode & 0o100:
                    target.chmod(0o755)
            else:
                raise Unprepared(f"the archive of {commit[:12]} holds {member.name}, which is "
                                 "not a file or a folder")


def put_tests(fix, work):
    """The fix's versions of its test files in `work`, by path."""
    tests = {}
    for path in fix["test_files"]:
        tests[path] = git("show", f"{fix['fix']}:{path}")
        target = work.joinpath(*PurePosixPath(path).parts)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(tests[path])
    return tests


def inside(path, root):
    try:
        return Path(path).resolve().is_relative_to(Path(root).resolve())
    except (OSError, ValueError):
        return False


def build_environment(env, folder):
    """A Rust build's variables beside the plain ones: the user's own
    toolchain and crate cache, used offline so nothing is fetched, and a
    build folder in the run's folder, removed with it. PATH leaves out the
    repository the fixes come from."""
    home = env.get("HOME")
    found = {}
    for name, default in (("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")):
        value = env.get(name) or (home and os.path.join(home, default))
        if value:
            found[name] = value
    found.update(CARGO_TARGET_DIR=str(folder / "target"), CARGO_NET_OFFLINE="true")
    if env.get("PATH"):
        found["PATH"] = os.pathsep.join(entry for entry in env["PATH"].split(os.pathsep)
                                        if entry and not inside(entry, REPOSITORY))
    return found


def run_command(command, cwd, env, timeout):
    """Runs a build or test command in a session of its own, and stops it
    with everything it started at the time limit or on Ctrl+C. Its exit
    status, or None when it ran past the limit, and its combined output."""
    try:
        process = subprocess.Popen(shlex.split(command), cwd=cwd, env=env,
                                   stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                   stderr=subprocess.STDOUT, start_new_session=True)
    except OSError as error:
        raise Unprepared(f"could not start {command.split()[0]}: {error.strerror}") from None
    try:
        output, _ = process.communicate(timeout=timeout)
        return process.returncode, output.decode("utf-8", "replace")
    except BaseException as error:
        with contextlib.suppress(OSError):
            os.killpg(process.pid, signal.SIGKILL)
        try:
            output, _ = process.communicate(timeout=DRAIN)
        except subprocess.TimeoutExpired:
            # Something it started in a session of its own holds the pipe.
            process.kill()
            process.wait()
            process.stdout.close()
            output = b""
        if isinstance(error, subprocess.TimeoutExpired):
            return None, output.decode("utf-8", "replace")
        raise


def test_results(output, names):
    """Each named test's result in libtest's output: ok, FAILED, ignored,
    or not run."""
    found = {}
    for name, status in LIBTEST.findall(output):
        if found.get(name, "ok") == "ok":
            found[name] = status
    return {name: found.get(name, "not run") for name in names}


def last_error(output):
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    errors = [line for line in lines if line.startswith("error")]
    return (errors or lines or ["no output"])[-1]


def regression(fix, work, env):
    """The regression tests' results in a run of the check's own, and why
    the run does not pass, or None when it does."""
    code, output = run_command(fix["command"], work, env, PAST_TEST_TIMEOUT)
    results = test_results(output, fix["tests"])
    if code is None:
        return results, f"the tests did not finish within {PAST_TEST_TIMEOUT:g} seconds"
    if code != 0 and all(status == "not run" for status in results.values()):
        return results, (f"the test command failed before the regression tests ran: "
                         f"{last_error(output)}")
    failing = [f"{name} ({status})" for name, status in results.items() if status != "ok"]
    if failing:
        return results, f"the regression tests still fail: {', '.join(failing)}"
    if code != 0:
        return results, f"the test command exited with status {code}: {last_error(output)}"
    return results, None


def past_changes(before, after, tests):
    """What a past fix's run changed beyond non-test source."""
    problems = []
    regression_files = sorted(path for path, text in tests.items() if after.get(path) != text)
    if regression_files:
        problems.append(f"it changed the regression tests: {', '.join(regression_files)}")
    edited = [path for path in changed(before, after) if path not in tests]
    others = [path for path in edited if is_test(path)]
    if others:
        problems.append(f"it changed {'a test' if len(others) == 1 else 'tests'}: "
                        f"{', '.join(others)}")
    others = [path for path in edited if not is_test(path) and not is_source(path)]
    if others:
        problems.append(f"it changed {'a file' if len(others) == 1 else 'files'} outside the "
                        f"source: {', '.join(others)}")
    return problems


def judge_past(seen, returncode, plan, folder, build, tests, before, outside):
    """A past fix's outcome and reason, the regression tests' results and
    the paths the run changed in the project."""
    ended = ending(seen, plan, plan.allowance, returncode)
    after = snapshot(folder / "work")
    edited = changed(before, after)
    if ended:
        return (*ended, None, edited)
    results, failing = regression(plan.fix, folder / "work", build)
    problems = [failing] if failing else []
    problems += past_changes(before, after, tests)
    moved = changed(outside, snapshot(folder, PAST_OUTSIDE))
    if moved:
        problems.append(f"it changed something outside the work folder: {', '.join(moved)}")
    if problems:
        return "failed", "failed: " + "; ".join(problems), results, edited
    return "passed", (f"passed in {seen.replies} replies and {seen.calls} tool calls, with "
                      "its regression tests passing in the check's own run"), results, edited


def run_past_fix(plan, axio, env, record, path, head, versions, clock, say, usage):
    """Runs one past fix, recording it first at its worst case, in tokens
    or dollars: the project at the fix's parent with the fix's tests, built
    before Axio starts, then Axio, then the check's own judgement."""
    fix = plan.fix
    label = f"{fix['name']} (#{fix['pull_request']})"
    entry = new_entry(plan, "past-fixes", head, versions, clock)
    entry.update(fix=fix["name"], fix_commit=fix["fix"], pull_request=fix["pull_request"])
    if plan.tokens:
        entry["usage_before"] = usage
    record["runs"].append(entry)
    save_record(path, record)
    say(f"{label}: building the fix's parent.")
    folder = Path(tempfile.mkdtemp(prefix="axio-live-"))
    try:
        work = folder / "work"
        build = dict(plain_environment(env, folder), **build_environment(env, folder))
        seen = None
        try:
            export(parent_of(fix), work)
            tests = put_tests(fix, work)
            lay_out_axio(folder, plan)
            code, output = run_command(fix["warm"], work, build, BUILD_TIMEOUT)
            if code is None:
                raise Unprepared(f"the build did not finish within {BUILD_TIMEOUT:g} seconds")
            if code != 0:
                raise Unprepared(f"the build failed: {last_error(output)}")
            before = snapshot(work)
            outside = snapshot(folder, PAST_OUTSIDE)
            command = axio_command(axio) + [
                "ask", "--json", "--model", plan.provider.prefix + plan.model,
                "--allow", "edit_file", "--allow", "write_file",
                "--allow", f"shell:{fix['command']}",
                PAST_PROMPT.format(report=fix["report"], command=fix["command"]),
            ]
            child = dict(child_environment(env, plan, folder), **build_environment(env, folder))
            say(f"{label}: running.")
            try:
                process = launch(command, work, child)
            except OSError as error:
                entry.update(outcome="failed", **(
                    {"counted_tokens": 0} if plan.tokens else {"cost_usd": to_record(0)}))
                save_record(path, record)
                raise Refusal(2, f"Could not start {axio}: {error.strerror}.") from None
            seen = watch(process, plan, plan.allowance)
            outcome, reason, results, edited = judge_past(
                seen, process.returncode, plan, folder, build, tests, before, outside)
        except Unprepared as why:
            outcome, reason, results, edited = "failed", f"failed: {why}", None, None
        except KeyboardInterrupt:
            outcome, reason, results, edited = "interrupted", "interrupted", None, None
        watched = [seen] if seen else []
        cuts = sum(cut_off(each) for each in watched)
        used = sum(each.spent for each in watched) + cuts * plan.request
        reason = redacted(reason, env) + counted_at_worst(
            sum(each.retried for each in watched), sum(each.failed for each in watched), cuts)
        entry.update(outcome=outcome, reason=reason, tests=results, changed=edited)
        if plan.tokens:
            entry["counted_tokens"] = used
        else:
            entry.update(cost_usd=to_record(used), estimated_usd=to_record(
                sum(each.estimated for each in watched)))
        counts(entry, watched)
        kept = None
        if outcome != "passed" and seen and seen.transcript:
            try:
                kept = keep_transcript(path, entry, seen, env)
                entry["transcript"] = str(kept)
            except OSError as error:
                say(f"{label}: could not keep its transcript: {error.strerror}.", error=True)
        save_record(path, record)
        say(f"{label}: {reason}. {entry['input_tokens']:,} input and {entry['output_tokens']:,} "
            f"output tokens. Counted {plan.show(used)}.")
        if kept:
            say(f"Kept its transcript in {kept}.")
        return outcome, entry
    finally:
        shutil.rmtree(folder, ignore_errors=True)
        if folder.exists():
            say(f"Could not remove {folder}. Remove it by hand.", error=True)


def keep_transcript(path, entry, seen, env):
    """Writes a past fix's events, and Axio's last lines on stderr, beside
    the record when the fix did not pass, so what Axio did can be read
    afterwards. The run's folder is gone by then."""
    folder = Path(path).parent / TRANSCRIPTS
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    lines = [line if line.endswith("\n") else line + "\n" for line in seen.transcript]
    lines += [json.dumps({"type": "stderr", "text": text.rstrip("\n")}) + "\n"
              for text in seen.errors]
    target = folder / f"{entry['time'].replace(':', '')}-{entry['fix']}.jsonl"
    descriptor = os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, "w", encoding="utf-8") as file:
        file.write(redacted("".join(lines), env))
    return target


@contextlib.contextmanager
def interruptible():
    """Treats SIGTERM and SIGHUP as Ctrl+C while past fixes run or are
    verified, so their build folders go however the check is stopped,
    short of being killed."""
    def interrupt(signum, frame):
        raise KeyboardInterrupt

    previous = {}
    if threading.current_thread() is threading.main_thread():
        for name in ("SIGTERM", "SIGHUP"):
            if hasattr(signal, name):
                number = getattr(signal, name)
                previous[number] = signal.signal(number, interrupt)
    try:
        yield
    finally:
        for number, handler in previous.items():
            signal.signal(number, handler)


def repository_around(folder):
    """The nearest folder from `folder` up that holds a `.git` entry, which
    Axio would describe to the model, or None."""
    for place in (Path(folder).resolve(), *Path(folder).resolve().parents):
        if (place / ".git").exists():
            return place
    return None


def past_problems(env):
    """What stops past fixes from being prepared and built here."""
    problems = []
    for program in ("git", "cargo"):
        if not shutil.which(program, path=env.get("PATH")):
            problems.append(f"Found no {program} on PATH, which the past-fixes task needs.")
    around = repository_around(tempfile.gettempdir())
    if around:
        problems.append(f"The temporary folder is inside the Git repository at {around}, which "
                        "Axio would describe to the model. Set TMPDIR to a folder outside it.")
    return problems


def check_past_fixes(args, env, clock, say, plans, path, axio, problems):
    """Runs the past fixes on OpenCode Go, bounded in tokens and by its
    usage, or on a paid provider, bounded in dollars within the cap."""
    first = plans[0]
    paid = not first.tokens
    url = key = None
    if not paid:
        url, key = usage_source(env, first)
        problems += usage_problems(env, first, url)
    problems += past_problems(env)
    for plan in plans:
        try:
            parent_of(plan.fix)
        except Unprepared as why:
            problems.append(f"{plan.fix['name']}: {why}.")
    record = load_record(path)
    where = ", development endpoint" if first.development else ""
    total = sum(plan.worst for plan in plans)
    count = len(plans)
    fixes = f"{count} past {'fix' if count == 1 else 'fixes'}"
    if paid:
        now = clock()
        spent = month_spent(record, now)
        left = max(CAP - spent, 0)
        limit = (f"the {first.threshold:,}-token context limit" if first.threshold
                 else "its whole context window")
        say(f"Cap: {dollars(CAP)} a calendar month (UTC), shared by every provider.")
        say(f"Spending record: {path}")
        say(f"{MONTHS[now.month - 1]} {now.year}: {dollars(spent)} spent, "
            f"{dollars(left, up=False)} left.")
        say(f"{first.provider.name} {first.model}{where}: a request costs at most "
            f"{dollars(first.request)}: {limit} and {OUTPUT_LIMIT:,} output tokens at the "
            "dearest rates. Each past fix stops once its requests cost its allowance, and "
            "costs at most that and two requests.")
        for plan in plans:
            say(f"{plan.fix['name']} (#{plan.fix['pull_request']}): at most "
                f"{dollars(plan.worst)}, with an allowance of {dollars(plan.allowance)}.")
        say(f"This check could cost at most {dollars(total)} across {fixes}.")
    else:
        say(f"Spending record: {path}")
        say(f"OpenCode Go's subscription covers these runs, so they are not charged to the "
            f"{dollars(CAP)} monthly cap.")
        say(f"opencode-go {GO.model}{where}: a request uses at most {first.request:,} tokens: "
            f"the {CONTEXT_LIMIT:,}-token context limit and {OUTPUT_LIMIT:,} output tokens. "
            "Each past fix stops once its requests use its allowance, and uses at most that "
            "and two requests.")
        for plan in plans:
            say(f"{plan.fix['name']} (#{plan.fix['pull_request']}): at most {plan.worst:,} "
                f"tokens, with an allowance of {plan.allowance:,}.")
        say(f"This check could use at most {total:,} tokens across {fixes}.")
    if problems:
        for problem in problems:
            say(problem, error=True)
        return 2
    if paid and total > left:
        say(f"Refused: that is more than the {dollars(left, up=False)} left this month. Run "
            "fewer fixes with --fix, lower --allowance or wait for next month (UTC).",
            error=True)
        return 1
    if args.dry_run:
        say("Dry run: nothing was started or recorded." if paid else
            "Dry run: nothing was started or recorded, and OpenCode Go's usage was not "
            "checked.")
        return 0
    usage = None
    if not paid:
        try:
            usage = subscription_usage(url, key)
        except Unusable as why:
            say(f"Refused: could not read OpenCode Go's usage: {why}.", error=True)
            return 1
        say(f"OpenCode Go usage: {shown_usage(usage)}.")
        refusal = usage_refusal(usage, args.usage_threshold)
        if refusal:
            say(f"Refused: {refusal}", error=True)
            return 1

    head = commit()
    versions = version(axio, env)
    code = 0
    entries = []
    with locked(path), interruptible():
        record = load_record(path)
        record["format"] = RECORD_FORMAT
        started = clock()
        for number, plan in enumerate(plans):
            if paid:
                # The record may have changed since the check began.
                left = CAP - month_spent(record, clock())
                refusal = None if plan.worst <= left else (
                    f"it could cost {dollars(plan.worst)}, more than the "
                    f"{dollars(max(left, 0), up=False)} left this month.")
            elif number:
                refusal = ("could not read OpenCode Go's usage" if usage is None
                           else usage_refusal(usage, args.usage_threshold))
            else:
                refusal = None
            if refusal:
                say(f"Stopped before {plan.fix['name']}: {refusal}", error=True)
                code = 1
                break
            outcome, entry = run_past_fix(plan, axio, env, record, path, head, versions, clock,
                                          say, usage)
            entries.append(entry)
            if not paid:
                try:
                    usage = subscription_usage(url, key)
                except Unusable as why:
                    usage = None
                    say(f"Could not read OpenCode Go's usage after {plan.fix['name']}: {why}.",
                        error=True)
                else:
                    say(f"OpenCode Go usage after {plan.fix['name']}: {shown_usage(usage)}.")
                entry["usage_after"] = usage
                save_record(path, record)
            if outcome == "interrupted":
                code = 130
                break
        passed = sum(entry["outcome"] == "passed" for entry in entries)
        summary = f"{passed} of {count} passed"
        if len(entries) < count:
            summary += f", {count - len(entries)} not started"
        totals = {
            # Each fix's own entry carries its cost, so the summary counts
            # nothing toward the month.
            "cost_usd": 0, "counted_usd": to_record(
                sum(picodollars(entry["cost_usd"]) for entry in entries)),
        } if paid else {
            "billing": "subscription", "cost_usd": None,
            "counted_tokens": sum(entry["counted_tokens"] for entry in entries),
        }
        record["runs"].append({
            "time": stamp(started), "task": "past-fixes", "summary": True,
            "provider": first.provider.name, "model": first.model, "commit": head,
            "axio_version": versions[0], "axio_commit": versions[1],
            "outcome": "passed" if passed == count else "interrupted" if code == 130
            else "failed",
            "reason": summary, "passed": passed, "total": count,
            "fixes": [plan.fix["name"] for plan in plans], **totals,
        })
        save_record(path, record)
        if paid:
            now = clock()
            spent = month_spent(record, now)
            say(f"{MONTHS[now.month - 1]} {now.year}: {dollars(spent)} spent, "
                f"{dollars(max(CAP - spent, 0), up=False)} left.")
    say(f"Past fixes: {summary}.")
    return code or (0 if passed == count else 1)


def verify_fix(fix, env):
    """Whether a past fix holds: its regression tests fail at its parent
    with only its test files changed and pass at the fix, without the test
    command changing the project. Its problems, and each side's build and
    test seconds."""
    try:
        parent = parent_of(fix)
        paths = git("diff", "--name-only", "--no-renames", parent, fix["fix"]).decode(
            "utf-8", "replace").splitlines()
    except Unprepared as why:
        return [str(why)], []
    problems = []
    missing = [path for path in fix["test_files"] if path not in paths]
    if missing:
        problems.append(f"the fix did not change {', '.join(missing)}")
    sources = [path for path in paths if path.endswith(".rs") and not is_test(path)]
    if not sources:
        problems.append("the fix changed no Rust source")
    else:
        named = named_code(fix, parent, sources)
        if named:
            problems.append(f"the report names code the fix changed: {', '.join(named)}")
    timings = []
    folder = Path(tempfile.mkdtemp(prefix="axio-verify-"))
    try:
        for side, commit, wanted in (("parent", parent, "FAILED"), ("fix", fix["fix"], "ok")):
            where = (f"at its parent {parent[:12]} with its tests" if side == "parent"
                     else f"at {fix['fix'][:12]}")
            root = folder / side
            work = root / "work"
            build = dict(plain_environment(env, root), **build_environment(env, root))
            try:
                export(commit, work)
                if side == "parent":
                    put_tests(fix, work)
                before = snapshot(work)
                clock = time.monotonic()
                code, output = run_command(fix["warm"], work, build, BUILD_TIMEOUT)
                built = time.monotonic() - clock
                if code is None:
                    raise Unprepared(f"the build did not finish within {BUILD_TIMEOUT:g} seconds")
                if code != 0:
                    raise Unprepared(f"the build failed: {last_error(output)}")
                clock = time.monotonic()
                code, output = run_command(fix["command"], work, build, PAST_TEST_TIMEOUT)
                ran = time.monotonic() - clock
            except Unprepared as why:
                problems.append(f"{where}, {why}")
                continue
            results = test_results(output, fix["tests"])
            wrong = [f"{name} ({status})" for name, status in results.items() if status != wanted]
            if code is None:
                problems.append(f"{where}, the tests did not finish within "
                                f"{PAST_TEST_TIMEOUT:g} seconds")
            elif wrong:
                verb = "did not fail" if wanted == "FAILED" else "did not pass"
                problems.append(f"{where}, these {verb}: {', '.join(wrong)}")
            elif wanted == "ok" and code != 0:
                problems.append(f"{where}, the test command exited with status {code}: "
                                f"{last_error(output)}")
            moved = changed(before, snapshot(work))
            if moved:
                problems.append(f"{where}, the test command changed the project: "
                                f"{', '.join(moved)}")
            timings.append((built, ran))
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    return problems, timings


# A word of code: an identifier or a path of them joined by `::`.
CODE_WORD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*")


def named_code(fix, parent, sources):
    """Code the fix changed that its bug report names: identifiers of the
    kind prose never uses, from the fix's changed source lines and hunk
    headers, and its changed source files' paths."""
    diff = git("diff", "--unified=0", "--no-color", "--no-ext-diff", parent, fix["fix"], "--",
               *sources).decode("utf-8", "replace")
    words = set()
    for line in diff.splitlines():
        if line.startswith(("+", "-", "@@")) and not line.startswith(("+++", "---")):
            words.update(CODE_WORD.findall(line))

    def code_like(word):
        return "_" in word.strip("_") or "::" in word or re.search(r"[a-z][A-Z]", word)

    named = [word for word in dict.fromkeys(CODE_WORD.findall(fix["report"]))
             if code_like(word) and word in words]
    return named + [path for path in sources if path in fix["report"]]


def verify_tasks(args, env, say):
    fixes = chosen_fixes(args)
    problems = past_problems(env)
    if problems:
        for problem in problems:
            say(problem, error=True)
        return 2
    say(f"Verifying {len(fixes)} past {'fix' if len(fixes) == 1 else 'fixes'} from "
        f"{REPOSITORY}. No model runs, and no key or record is used.")
    held = 0
    with interruptible():
        for fix in fixes:
            label = f"{fix['name']} (#{fix['pull_request']})"
            problems, timings = verify_fix(fix, env)
            if problems:
                say(f"{label}: does not hold: {'; '.join(problems)}.")
                continue
            held += 1
            (built, ran), (fixed_built, fixed_ran) = timings
            count = len(fix["tests"])
            fails = "test fails" if count == 1 else "tests fail"
            say(f"{label}: holds. {count} regression {fails} at its parent with its tests and "
                f"{'passes' if count == 1 else 'pass'} at "
                f"{fix['fix'][:12]}. Builds took {built:.0f} and {fixed_built:.0f} seconds, "
                f"test runs {ran:.0f} and {fixed_ran:.0f}.")
    say(f"{held} of {len(fixes)} past {'fix holds' if len(fixes) == 1 else 'fixes hold'}.")
    return 0 if held == len(fixes) else 1


def main(argv=None, env=None, clock=None, out=None, err=None):
    env = dict(os.environ if env is None else env)
    clock = clock or (lambda: datetime.now(timezone.utc))
    out = out or sys.stdout
    err = err or sys.stderr
    def say(text, error=False):
        print(redacted(text, env), file=err if error else out, flush=True)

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
