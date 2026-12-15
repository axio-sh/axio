"""Offline tests of the live check. No test reaches a provider: runs go
to a fake `axio` that plays a scripted event stream, or to the built
`axio` with loopback servers as its development endpoints. Every record
is a temporary file, and every key is synthetic."""

import contextlib
import io
import json
import os
import re
import signal
import socketserver
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from datetime import datetime, timezone
from decimal import Decimal
from pathlib import Path
from unittest import mock

import live

NOW = datetime(2026, 12, 14, 12, 0, tzinfo=timezone.utc)
OPENAI_KEY = "sk-synthetic-openai-live-0123456789"
ANTHROPIC_KEY = "sk-ant-synthetic-live-0123456789"
DEV_KEY = "synthetic-development-key-0123456789"
GO_KEY = "sk-synthetic-opencode-go-live-0123456789"
OTHER_SECRET = "ghp-synthetic-other-secret-0123456789"
KEYS = (OPENAI_KEY, ANTHROPIC_KEY, GO_KEY, DEV_KEY, OTHER_SECRET)

LIMITS = {"source": "https://example.com/limits", "checked": "2026-01-01"}
SOURCE = {"source": "https://example.com/prices", "checked": "2026-01-01"}
# Fixed test prices in US dollars per million tokens. One request of the
# OpenAI model costs at most 2,000 input tokens at the tier's 4 and 500
# output tokens at 12: $0.014. One of the Anthropic model costs at most
# 4,000 input tokens at the cache write price of 3.75 and 1,000 output
# tokens at 15: $0.03.
CATALOGUE = {
    "format": 1,
    "models": [
        {
            "provider": "openai", "id": "fixture-model", "context_window": 2000,
            "max_output": 500, "input": ["text"], "limits": LIMITS,
            "prices": {
                "input": 2, "output": 8, "cache_read": 0.2,
                "tiers": [{"above": 500, "input": 4, "output": 12, "cache_read": 0.4}],
                **SOURCE,
            },
        },
        {
            "provider": "anthropic", "id": "fixture-model", "context_window": 4000,
            "max_output": 1000, "input": ["text"], "limits": LIMITS,
            "prices": {
                "input": 3, "output": 15, "cache_read": 0.3, "cache_write": 3.75,
                "cache_write_minutes": 5, **SOURCE,
            },
        },
        {
            "provider": "openai", "id": "roomy-model", "context_window": 400000,
            "max_input": 100000, "input": ["text"], "limits": LIMITS,
            "prices": {"input": 1, "output": 2, **SOURCE},
        },
        {"provider": "openai", "id": "unpriced-model"},
        {"provider": "anthropic", "id": "windowless-model",
         "prices": {"input": 3, "output": 15, **SOURCE}},
    ],
}
OPENAI_REQUEST = 14 * 10**9
ANTHROPIC_REQUEST = 30 * 10**9
FIXTURE = ["--openai-model", "fixture-model", "--anthropic-model", "fixture-model"]

# A stand-in for `axio` that records its arguments, environment and view
# of the record, then plays its scenario.
FAKE = """\
import json, os, sys, time
from pathlib import Path

here = Path(__file__).resolve().parent
if sys.argv[1:] == ["--version"]:
    print("axio 0.1.0-alpha.1 (0123456789ab)")
    sys.exit(0)
scenario = json.loads((here / "scenario.json").read_text(encoding="utf-8"))
runs = here / "runs"
runs.mkdir(exist_ok=True)
number = len(list(runs.glob("*.json")))
if "runs" in scenario:
    scenario = scenario["runs"][number]
seen = {"argv": sys.argv[1:], "env": dict(os.environ), "cwd": os.getcwd(),
        "project": sorted(path.relative_to(Path.cwd()).as_posix()
                          for path in Path.cwd().rglob("*") if path.is_file())}
settings = Path(os.environ.get("AXIO_DIR") or here) / "user-settings.json"
if settings.is_file():
    seen["settings"] = json.loads(settings.read_text(encoding="utf-8"))
if scenario.get("snapshot"):
    seen["record"] = Path(scenario["snapshot"]).read_text(encoding="utf-8")
(runs / f"{number}.json").write_text(json.dumps(seen), encoding="utf-8")
for step in scenario.get("steps", []):
    if "line" in step:
        print(json.dumps(step["line"]), flush=True)
    if "stderr" in step:
        print(step["stderr"], file=sys.stderr, flush=True)
    if step.get("edit"):
        with open("notes.txt", "w", encoding="utf-8", newline="\\n") as file:
            file.write("two\\n")
    if "log" in step:
        log = Path(os.environ["AXIO_DIR"]) / "sessions" / "s.jsonl"
        log.parent.mkdir(exist_ok=True)
        with open(log, "w" if step.get("replace") else "a", encoding="utf-8") as file:
            file.write(step["log"])
    if "sleep" in step:
        time.sleep(step["sleep"])
(runs / f"{number}.finished").write_text("", encoding="utf-8")
sys.exit(scenario.get("exit", 0))
"""


def usage(step, usd, tokens=None):
    """A reply's usage event, with `tokens` as its input, output and cache
    read counts when it reported any."""
    counts = None
    if tokens:
        given, output, cached = (*tokens, None)[:3]
        counts = {"input_tokens": given, "output_tokens": output, "total_tokens": given + output,
                  "cached_tokens": cached, "cache_write_tokens": None, "reasoning_tokens": None}
    return {"line": {"type": "step.usage", "step": step, "purpose": "turn", "usage": counts,
                     "cost": None if usd is None else {"usd": usd, "source": "estimate"}}}


def calling(call_id, name, arguments="{}"):
    """A tool call as `axio ask --json` reports it, and its result's start."""
    call = {"type": "tool_call", "call_id": call_id, "name": name, "arguments": arguments}
    running = {"type": "tool_result", "call_id": call_id, "status": "running", "output": ""}
    return [{"line": {"type": "item.completed", "id": 1, "item": call, "stop": None}},
            {"line": {"type": "item.started", "id": 2, "item": running}}]


def retrying(status, sent, attempt=2, step=1, purpose="turn"):
    """An attempt Axio sends again: refused with `status`, or with no status
    when the connection failed, after it was `sent` or before."""
    reason = "network" if status is None else "rate_limit"
    return {"line": {"type": "step.retrying", "step": step, "purpose": purpose,
                     "attempt": attempt, "attempts": 4, "delay_ms": 0, "reason": reason,
                     "status": status, "sent": sent}}


def result(outcome="completed", stop=None, error=None, done=True):
    calls = [{"call_id": "call_read", "name": "read_file", "status": "done" if done else "failed"}]
    return {"line": {"type": "result", "version": 1, "outcome": outcome, "stop": stop,
                     "error": error, "tool_calls": calls}}


def compacting(step, usd=None, outcome="compacted", error=None):
    """An automatic compaction before request `step`, as `axio ask --json`
    writes it: its start, its summary request's usage when that replied,
    then its end."""
    done = outcome == "compacted"
    lines = [{"line": {"type": "compaction.started", "step": step, "automatic": True,
                       "tokens": 2900, "threshold": 1350}}]
    if usd is not None:
        lines.append({"line": {"type": "step.usage", "step": step, "purpose": "compaction",
                               "usage": None, "cost": {"usd": usd, "source": "estimate"}}})
    lines.append({"line": {"type": "compaction.completed", "step": step, "automatic": True,
                           "outcome": outcome, "reason": None, "items": 3 if done else 0,
                           "before": 2900, "after": 1190 if done else None, "over": not done,
                           "error": error}})
    return lines


STARTED = {"line": {"type": "turn.started", "version": 1, "experimental": True, "session": "s"}}
PASSING = [STARTED, usage(1, 0.00094), {"edit": True}, usage(2, 0.000698), result()]


def pico(usd):
    return int(Decimal(str(usd)) * live.DOLLAR)


class Folder(unittest.TestCase):
    """A private temporary folder with a test catalogue and a fake axio."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.home = self.root / "home"
        self.home.mkdir()
        self.record = self.root / "record" / "live-spending.json"
        self.catalogue = self.root / "models.json"
        self.catalogue.write_text(json.dumps(CATALOGUE), encoding="utf-8")
        self.fake = self.root / "fake" / "axio.py"
        self.fake.parent.mkdir()
        self.fake.write_text(FAKE, encoding="utf-8")
        patches = [
            mock.patch.object(live, "BUNDLED", self.catalogue),
            # Isolated, so the first-usable task's hold, which Python
            # loads from PYTHONPATH, holds only the tests it runs.
            mock.patch.object(live, "axio_command",
                              lambda path: [sys.executable, "-I", "-B", str(path)]),
        ]
        for patch in patches:
            patch.start()
            self.addCleanup(patch.stop)

    def env(self, **changes):
        env = {name: value for name, value in os.environ.items() if name.upper() in live.KEPT}
        env.update(
            HOME=str(self.home), USERPROFILE=str(self.home),
            XDG_DATA_HOME=str(self.home / "data"), LOCALAPPDATA=str(self.home / "data"),
            AXIO_LIVE_RECORD=str(self.record), OPENAI_API_KEY=OPENAI_KEY,
            ANTHROPIC_API_KEY=ANTHROPIC_KEY, OPENCODE_GO_API_KEY=GO_KEY,
            GITHUB_TOKEN=OTHER_SECRET, AXIO_MODEL="other",
        )
        for name, value in changes.items():
            if value is None:
                env.pop(name, None)
            else:
                env[name] = value
        return env

    def check(self, *args, steps=None, runs=None, env=None, clock=lambda: NOW, snapshot=False):
        scenario = {"runs": runs} if runs is not None else {"steps": steps or []}
        if snapshot:
            scenario["snapshot"] = str(self.record)
        (self.fake.parent / "scenario.json").write_text(json.dumps(scenario), encoding="utf-8")
        out, err = io.StringIO(), io.StringIO()
        code = live.main([*args, "--axio", str(self.fake)], env or self.env(), clock, out, err)
        return code, out.getvalue(), err.getvalue()

    def seen(self, number):
        path = self.fake.parent / "runs" / f"{number}.json"
        return json.loads(path.read_text(encoding="utf-8")) if path.exists() else None

    def finished(self, number):
        return (self.fake.parent / "runs" / f"{number}.finished").exists()

    def runs(self):
        return json.loads(self.record.read_text(encoding="utf-8"), parse_float=Decimal)["runs"]

    def write_record(self, *runs):
        self.record.parent.mkdir(parents=True, exist_ok=True)
        self.record.write_text(json.dumps({"format": 1, "runs": list(runs)}, default=float),
                               encoding="utf-8")

    def assert_no_key(self, *texts):
        for text in texts:
            for key in KEYS:
                self.assertNotIn(key, text)


def entry(time, usd, outcome="passed"):
    return {"time": time, "provider": "openai", "model": "fixture-model", "commit": "0" * 40,
            "outcome": outcome, "cost_usd": usd, "worst_case_usd": usd}


class Pricing(unittest.TestCase):
    def test_a_request_costs_at_most_its_largest_input_and_output_at_the_dearest_rates(self):
        models = CATALOGUE["models"]
        # The tier's rates apply, though the base rates are lower.
        self.assertEqual(live.request_worst_case(models[0]), OPENAI_REQUEST)
        # Cache writes are the dearest input of the Anthropic model.
        self.assertEqual(live.request_worst_case(models[1]), ANTHROPIC_REQUEST)
        # The input limit wins over the context window, and with no output
        # limit, Axio's own 32,768 tokens apply: 100,000 × 1 + 32,768 × 2.
        self.assertEqual(live.request_worst_case(models[2]), (100_000 + 65_536) * 10**6)

    def test_a_model_without_prices_or_a_context_window_has_no_bound(self):
        models = CATALOGUE["models"]
        with self.assertRaisesRegex(live.Unknown, "no prices"):
            live.request_worst_case(models[3])
        with self.assertRaisesRegex(live.Unknown, "no context window"):
            live.request_worst_case(models[4])
        tiers = [{"above": 9, "input": 4}]
        tierless = dict(models[0], prices={"input": 2, "output": 8, "tiers": tiers})
        with self.assertRaisesRegex(live.Unknown, "input or output price"):
            live.request_worst_case(tierless)

    def test_a_run_costs_at_most_its_allowance_and_two_requests(self):
        self.assertEqual(live.run_worst_case(pico(0.05), OPENAI_REQUEST), pico(0.078))
        # However many requests a turn sends, compaction summaries included.
        self.assertEqual(live.run_worst_case(pico(10), OPENAI_REQUEST),
                         pico(10) + 2 * OPENAI_REQUEST)

    def test_a_first_usable_run_uses_at_most_its_allowance_and_three_requests(self):
        # Less than the allowance before the request that reaches it, that
        # request and the one that may follow it, and the reply the stop
        # during the tests may have cut off.
        self.assertEqual(live.run_worst_case(500_000, 160_768, interruptions=1), 982_304)
        self.assertEqual(live.run_worst_case(500_000, 160_768, interruptions=0),
                         live.run_worst_case(500_000, 160_768))

    def test_a_first_usable_request_is_its_context_limit_and_axios_output_limit(self):
        [plan] = live.make_plans(live.parse(["--task", "first-usable"]), {})
        self.assertTrue(plan.tokens)
        self.assertEqual((plan.provider.name, plan.model), ("opencode-go", "deepseek-v4.1-flash"))
        self.assertEqual(plan.request, 128_000 + live.OUTPUT_LIMIT)
        self.assertEqual((plan.allowance, plan.worst), (500_000, 982_304))
        [plan] = live.make_plans(live.parse(["--task", "first-usable", "--token-allowance",
                                             "200,000"]), {})
        self.assertEqual(plan.worst, 682_304)

    def test_the_go_provider_matches_axio(self):
        text = (live.ROOT / "src" / "provider.rs").read_text(encoding="utf-8")
        self.assertIn(f'const GO_KEY: &str = "{live.GO.key}";', text)
        self.assertIn(f'const GO_ENDPOINT_VARIABLE: &str = "{live.GO.endpoint}";', text)
        self.assertRegex(text, rf'const GO_MODELS: .*"{re.escape(live.GO.model)}"')

    def test_the_default_models_have_a_bound_in_the_bundled_catalogue(self):
        models = live.load_catalogue(live.ROOT / "crates/axio-runtime/src/models/catalogue.json")
        for provider in live.PROVIDERS.values():
            model = live.find(models, provider.name, provider.model)
            self.assertIsNotNone(model, provider.model)
            request = live.request_worst_case(model)
            # Both defaults together fit the cap several times over.
            self.assertLess(live.run_worst_case(live.ALLOWANCE, request), live.CAP // 5)

    def test_the_limits_match_axio(self):
        def constant(path, name):
            text = (live.ROOT / path).read_text(encoding="utf-8")
            found = re.search(rf"pub const {name}: u32 = ([\d_]+);", text)
            self.assertIsNotNone(found, f"{name} in {path}")
            return int(found.group(1).replace("_", ""))

        self.assertEqual(constant("crates/axio-runtime/src/provider/mod.rs", "MAX_OUTPUT_TOKENS"),
                         live.OUTPUT_LIMIT)
        self.assertEqual(constant("crates/axio-runtime/src/provider/anthropic.rs", "MAX_TOKENS"),
                         live.OUTPUT_LIMIT)

    def test_money_is_rounded_the_safe_way(self):
        self.assertEqual(live.dollars(1), "$0.0001")
        self.assertEqual(live.dollars(1, up=False), "$0.0000")
        self.assertEqual(live.dollars(pico(0.99995)), "$1.00")
        self.assertEqual(live.dollars(pico(9.995), up=False), "$9.99")
        self.assertEqual(live.dollars(live.CAP), "$10.00")
        self.assertEqual(live.to_record(1), 0.000001)
        self.assertEqual(live.to_record(pico(0.0036615)), 0.003662)
        self.assertEqual(live.picodollars(Decimal("0.003662")), pico(0.003662))


class Record(Folder):
    def test_the_record_is_in_axios_data_folder_unless_named(self):
        path = live.record_path
        self.assertEqual(str(path({"XDG_DATA_HOME": "/srv/data", "HOME": "/srv/profile"}, False)),
                         "/srv/data/axio/live-spending.json")
        self.assertEqual(str(path({"XDG_DATA_HOME": "data", "HOME": "/srv/profile"}, False)),
                         "/srv/profile/.local/share/axio/live-spending.json")
        self.assertEqual(str(path({"LOCALAPPDATA": r"D:\profile\AppData\Local"}, True)),
                         r"D:\profile\AppData\Local\axio\live-spending.json")
        named = {"AXIO_LIVE_RECORD": "/srv/elsewhere/spent.json", "HOME": "/srv/profile"}
        self.assertEqual(str(path(named, False)), "/srv/elsewhere/spent.json")
        for env in ({"AXIO_LIVE_RECORD": "spent.json"}, {}, {"HOME": "profile"}):
            with self.assertRaises(live.Refusal) as refused:
                path(env, False)
            self.assertEqual(refused.exception.code, 2)

    def test_the_record_is_never_in_an_earlier_axios_folders(self):
        home = {"HOME": "/srv/profile"}
        for env in (
            {"AXIO_LIVE_RECORD": "/srv/profile/.axio/live-spending.json"},
            {"AXIO_LIVE_RECORD": "/srv/profile/.config/axio/spent.json"},
            {"AXIO_LIVE_RECORD": "/srv/profile/.config/x/../axio/spent.json"},
            # Axio's folder in a data folder set to the earlier configuration.
            {"XDG_DATA_HOME": "/srv/profile/.config"},
        ):
            with self.assertRaisesRegex(live.Refusal, "earlier, separate Axio"):
                live.record_path({**home, **env}, False)
        windows = {"USERPROFILE": r"D:\profile", "AXIO_LIVE_RECORD": r"D:\profile\.axio\spent.json"}
        with self.assertRaisesRegex(live.Refusal, "earlier, separate Axio"):
            live.record_path(windows, True)
        beside = {**home, "AXIO_LIVE_RECORD": "/srv/profile/.axio-live/spent.json"}
        self.assertEqual(str(live.record_path(beside, False)), "/srv/profile/.axio-live/spent.json")

    def test_only_runs_started_this_calendar_month_count(self):
        record = {"format": 1, "runs": [
            entry("2026-11-30T23:59:59Z", Decimal("5")),
            entry("2026-12-01T00:00:00Z", Decimal("1")),
            entry("2026-12-31T23:59:59Z", Decimal("0.5"), "provisional"),
            entry("2025-12-10T08:00:00Z", Decimal("2")),
        ]}
        self.assertEqual(live.month_spent(record, NOW), pico(1.5))
        november, january = (datetime(year, month, 1, tzinfo=timezone.utc)
                             for year, month in ((2026, 11), (2027, 1)))
        self.assertEqual(live.month_spent(record, november), pico(5))
        self.assertEqual(live.month_spent(record, january), 0)

    def test_last_months_spending_leaves_this_months_budget_whole(self):
        self.write_record(entry("2026-11-30T23:59:59Z", Decimal("9.99")))
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 0, out + err)
        self.assertIn("December 2026: $0.0000 spent, $10.00 left.", out)
        self.assertIn("December 2026: $0.0017 spent, $9.99 left.", out)
        self.assertEqual(len(self.runs()), 2)

    def test_a_damaged_or_newer_record_is_refused(self):
        for text in ("{", "[]", '{"format": 1}', '{"format": 1, "runs": [{"time": "today"}]}',
                     json.dumps({"format": 1, "runs": [entry("2026-12-01T00:00:00Z", -1)]})):
            self.record.parent.mkdir(exist_ok=True)
            self.record.write_text(text, encoding="utf-8")
            code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
            self.assertEqual(code, 2, text)
            self.assertIn("is damaged", err)
            self.assertEqual(self.record.read_text(encoding="utf-8"), text)
        newer = live.RECORD_FORMAT + 1
        self.record.write_text(f'{{"format": {newer}, "runs": []}}', encoding="utf-8")
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 2)
        self.assertIn(f"format {newer}", err)
        self.assertIsNone(self.seen(0))
        # A run with no dollar cost is damage, unless a subscription covers it.
        free = dict(entry("2026-12-01T00:00:00Z", None))
        self.record.write_text(json.dumps({"format": 2, "runs": [free]}), encoding="utf-8")
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 2)
        self.assertIn("is damaged", err)

    def test_a_subscription_run_is_not_charged_to_the_cap(self):
        covered = dict(entry("2026-12-03T00:00:00Z", None), provider="opencode-go",
                       billing="subscription", counted_tokens=163_288)
        record = {"format": 2, "runs": [entry("2026-12-01T00:00:00Z", Decimal("1")), covered]}
        self.assertEqual(live.month_spent(record, NOW), pico(1))
        # An older record is read, and written in the current format.
        self.write_record(entry("2026-12-01T00:00:00Z", Decimal("1")))
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 0, out + err)
        self.assertIn("December 2026: $1.00 spent, $9.00 left.", out)
        record = json.loads(self.record.read_text(encoding="utf-8"))
        self.assertEqual(record["format"], live.RECORD_FORMAT)
        record["runs"].append(covered)
        self.record.write_text(json.dumps(record), encoding="utf-8")
        code, out, err = self.check("--dry-run", *FIXTURE)
        self.assertEqual(code, 0, out + err)
        self.assertIn("December 2026: $1.01 spent, $8.99 left.", out)

    def test_the_record_is_replaced_whole_and_kept_private(self):
        record = {"format": 1, "runs": [entry("2026-12-01T00:00:00Z", 0.000313)]}
        live.save_record(self.record, record)
        record["runs"].append(entry("2026-12-02T00:00:00Z", 0.00005))
        live.save_record(self.record, record)
        self.assertEqual(sorted(path.name for path in self.record.parent.iterdir()),
                         ["live-spending.json"])
        loaded = live.load_record(self.record)
        self.assertEqual([run["cost_usd"] for run in loaded["runs"]],
                         [Decimal("0.000313"), Decimal("0.00005")])
        if os.name != "nt":
            self.assertEqual(self.record.stat().st_mode & 0o777, 0o600)

    def test_a_second_check_waits_for_the_first(self):
        with live.locked(self.record):
            code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 1)
        self.assertIn("Another live check", err)
        self.assertIsNone(self.seen(0))
        self.assertFalse(self.record.exists())


class Check(Folder):
    def test_a_passing_run_is_recorded_at_its_estimated_cost(self):
        code, out, err = self.check(*FIXTURE, steps=PASSING)
        self.assertEqual(code, 0, out + err)
        runs = self.runs()
        self.assertEqual([run["provider"] for run in runs], ["openai", "anthropic"])
        self.assertEqual({run["outcome"] for run in runs}, {"passed"})
        # 0.00094 + 0.000698 for each, as the fake reports for both.
        self.assertEqual([run["cost_usd"] for run in runs], [Decimal("0.001638")] * 2)
        self.assertEqual([run["worst_case_usd"] for run in runs],
                         [Decimal("0.078"), Decimal("0.11")])
        for run in runs:
            self.assertEqual(run["time"], "2026-12-14T12:00:00Z")
            self.assertEqual(run["model"], "fixture-model")
            self.assertRegex(run["commit"], r"^([0-9a-f]{40}(-dirty)?|unknown)$")
        self.assertIn("openai fixture-model: passed in 2 replies. Counted $0.0017.", out)
        self.assertIn("This check could cost at most $0.1880.", out)
        self.assertIn("December 2026: $0.0033 spent, $9.99 left.", out)
        self.assertEqual(err, "")

    def test_refuses_when_the_worst_case_exceeds_what_is_left(self):
        self.write_record(entry("2026-12-02T09:00:00Z", Decimal("9.9")))
        before = self.record.read_text(encoding="utf-8")
        code, out, err = self.check(*FIXTURE, steps=PASSING)
        self.assertEqual(code, 1)
        self.assertIn("December 2026: $9.90 spent, $0.1000 left.", out)
        self.assertIn("Refused: that is more than the $0.1000 left this month.", err)
        self.assertEqual(self.record.read_text(encoding="utf-8"), before)
        self.assertIsNone(self.seen(0))
        # One provider fits.
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 0, out + err)

    def test_the_run_is_recorded_at_its_worst_case_before_axio_starts(self):
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING, snapshot=True)
        self.assertEqual(code, 0, out + err)
        recorded = json.loads(self.seen(0)["record"], parse_float=Decimal)["runs"]
        self.assertEqual(len(recorded), 1)
        self.assertEqual(recorded[0]["outcome"], "provisional")
        self.assertEqual(recorded[0]["cost_usd"], Decimal("0.078"))
        self.assertEqual(self.runs()[0]["outcome"], "passed")

    def test_a_provisional_run_counts_at_its_worst_case(self):
        self.write_record(entry("2026-12-14T11:00:00Z", Decimal("0.078"), "provisional"))
        code, out, err = self.check("--dry-run", *FIXTURE)
        self.assertEqual(code, 0, out + err)
        self.assertIn("December 2026: $0.0780 spent, $9.92 left.", out)

    def test_unknown_costs_are_refused_before_anything_runs(self):
        for provider, model in (("openai", "unpriced-model"), ("openai", "missing-model"),
                                ("anthropic", "windowless-model")):
            code, out, err = self.check("--provider", provider, f"--{provider}-model", model,
                                        steps=PASSING)
            self.assertEqual(code, 2, model)
            self.assertIn(f"Refused {provider} {model}: ", err)
            self.assertIn("so its cost is unknown", err)
        self.assertFalse(self.record.parent.exists())
        self.assertIsNone(self.seen(0))

    def test_running_spend_stops_the_run(self):
        steps = [STARTED, usage(1, 0.004), {"sleep": 0.05}, usage(2, 0.004), {"sleep": 30},
                 usage(3, 0.004), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "0.006",
                                    steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(0))
        [run] = self.runs()
        self.assertEqual(run["outcome"], "stopped")
        # Two replies, and the request that may have been on its way.
        self.assertEqual(run["cost_usd"], Decimal("0.022"))
        self.assertEqual(run["worst_case_usd"], Decimal("0.034"))
        self.assertIn("stopped once its requests cost $0.0080, past its allowance of $0.0060", out)

    def test_a_compaction_request_counts_toward_the_spend_the_allowance_and_the_record(self):
        # The summary request's usage comes before the request it shortened,
        # and counts once, like any reply.
        steps = [STARTED, usage(1, 0.00094), *compacting(2, 0.000072), {"edit": True},
                 usage(2, 0.000698), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=steps)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.00171")))
        self.assertIn("openai fixture-model: passed in 3 replies. Counted $0.0018.", out)
        steps = [STARTED, usage(1, 0.004), {"sleep": 0.05}, *compacting(2, 0.004), {"sleep": 30},
                 usage(2, 0.004), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "0.006",
                                    steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(1))
        run = self.runs()[1]
        # The reply, the summary request that reached the allowance, and the
        # request that may have followed it.
        self.assertEqual((run["outcome"], run["cost_usd"]), ("stopped", Decimal("0.022")))
        self.assertIn("stopped once its requests cost $0.0080, past its allowance of $0.0060", out)

    def test_a_failed_compaction_counts_its_request_at_its_worst_case(self):
        # A summary request that failed reported no usage, and the turn went
        # ahead without compacting.
        failed = compacting(2, outcome="failed", error="The provider failed: connection reset.")
        steps = [STARTED, usage(1, 0.001), *failed, {"edit": True}, usage(2, 0.001), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=steps)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.016")))
        self.assertIn("passed in 2 replies, with a failed compaction request counted at its "
                      "worst case. Counted $0.0160.", out)
        # It counts toward the allowance too.
        steps = [STARTED, usage(1, 0.001), *failed, {"sleep": 30}, usage(2, 0.001), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "0.01",
                                    steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(1))
        run = self.runs()[1]
        self.assertEqual((run["outcome"], run["cost_usd"]), ("stopped", Decimal("0.029")))
        # An interrupted one ends the turn, which counts its request once.
        steps = [STARTED, usage(1, 0.001), *compacting(2, outcome="interrupted"),
                 result("interrupted", "cancelled")]
        code, out, err = self.check("--provider", "openai", *FIXTURE,
                                    runs=[{}, {}, {"steps": steps, "exit": 130}])
        self.assertEqual(code, 1)
        self.assertEqual(self.runs()[2]["cost_usd"], Decimal("0.015"))

    def test_a_retried_summary_request_counts_with_its_compaction(self):
        # A summary request dropped once, then answered: the dropped attempt
        # at its worst case, the reply at its cost. A refused one is free.
        retried = [retrying(None, True, step=2, purpose="compaction"),
                   retrying(429, True, 3, step=2, purpose="compaction")]
        started, *ended = compacting(2, 0.000072)
        steps = [STARTED, usage(1, 0.00094), started, *retried, *ended, {"edit": True},
                 usage(2, 0.000698), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "1",
                                    steps=steps)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.01571")))
        self.assertIn("passed in 3 replies, counting 1 retried request at its worst case. "
                      "Counted $0.0158.", out)
        # Dropped, then failed for good: each attempt once, at its worst case.
        started, *ended = compacting(2, outcome="failed", error="The provider failed.")
        steps = [STARTED, usage(1, 0.001), started, retried[0], *ended, {"edit": True},
                 usage(2, 0.001), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "1",
                                    steps=steps)
        self.assertEqual(code, 0, out + err)
        run = self.runs()[1]
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.030")))
        self.assertIn("counting 1 retried request at its worst case, with a failed compaction "
                      "request counted at its worst case. Counted $0.0300.", out)
        # A retried summary request counts toward the allowance, and the run
        # stopped in its wait counts the request that may have followed.
        steps = [STARTED, usage(1, 0.004), started, retried[0], {"sleep": 30}, *ended,
                 usage(2, 0.001), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "0.01",
                                    steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(2))
        run = self.runs()[2]
        self.assertEqual((run["outcome"], run["cost_usd"]), ("stopped", Decimal("0.032")))
        self.assertLessEqual(run["cost_usd"], run["worst_case_usd"])
        self.assertIn("stopped once its requests cost $0.0180, past its allowance of $0.0100", out)

    def test_the_time_limit_stops_a_run(self):
        with mock.patch.object(live, "TIMEOUT", 0.3):
            code, out, err = self.check("--provider", "openai", *FIXTURE,
                                        steps=[STARTED, {"sleep": 30}, result()])
        self.assertEqual(code, 1)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("stopped", Decimal("0.014")))
        self.assertIn("stopped after 0.3 seconds", out)

    def test_a_reply_of_unknown_cost_counts_at_the_worst_case(self):
        steps = [STARTED, usage(1, None), {"edit": True}, usage(2, 0.001), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=steps)
        self.assertEqual(code, 0, out + err)
        self.assertEqual(self.runs()[0]["cost_usd"], Decimal("0.015"))

    def test_a_run_cut_off_mid_reply_counts_that_request_at_its_worst_case(self):
        steps = [STARTED, usage(1, 0.001), {"stderr": "The provider failed: connection reset."},
                 {"line": {"type": "turn.ended"}}]
        code, out, err = self.check("--provider", "openai", *FIXTURE,
                                    runs=[{"steps": steps, "exit": 1}])
        self.assertEqual(code, 1)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("failed", Decimal("0.015")))
        self.assertIn("Axio exited with status 1: The provider failed: connection reset.", out)
        # A provider failure in the result counts its request the same way.
        steps = [STARTED, usage(1, 0.001), result("failed", "provider", "The provider failed.")]
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=steps)
        self.assertEqual(self.runs()[1]["cost_usd"], Decimal("0.015"))
        self.assertIn("failed: The provider failed, with one request", out)

    def test_a_retried_attempt_that_may_have_been_billed_counts_at_its_worst_case(self):
        # Sent with no status, or after its reply began, it may have been
        # billed. Refused with an error status, or never sent, it was not.
        steps = [STARTED, retrying(None, True), retrying(429, True, 3), retrying(None, False, 4),
                 retrying(200, True, 2), usage(1, 0.001), {"edit": True}, result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "1",
                                    steps=steps)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        # Two attempts at $0.014 each, and the reply.
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.029")))
        self.assertIn("passed in 1 replies, counting 2 retried requests at their worst case. "
                      "Counted $0.0290.", out)

    def test_a_request_sent_again_after_an_overflow_counts_its_summary_and_not_the_refusal(self):
        # Refused as too long with status 400, the request was not billed;
        # the summary request that compacted before it is sent again was.
        overflow = retrying(400, True)
        overflow["line"].update(reason="context_length", attempts=2)
        steps = [STARTED,
                 {"line": {"type": "compaction.started", "step": 1, "automatic": True,
                           "trigger": "overflow", "tokens": 9000, "threshold": None}},
                 {"line": {"type": "step.usage", "step": 1, "purpose": "compaction",
                           "usage": None, "cost": {"usd": 0.001, "source": "estimate"}}},
                 {"line": {"type": "compaction.completed", "step": 1, "automatic": True,
                           "trigger": "overflow", "outcome": "compacted"}},
                 overflow, usage(1, 0.001), {"edit": True}, result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "1",
                                    steps=steps)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.002")))
        self.assertNotIn("retried", out)

    def test_a_retried_attempt_counts_toward_the_allowance(self):
        steps = [STARTED, usage(1, 0.004), retrying(None, True), {"sleep": 30}, usage(2, 0.001),
                 result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, "--allowance", "0.01",
                                    steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(0))
        [run] = self.runs()
        # The reply, the retried request and the one that may have been on
        # its way, within the allowance and two requests.
        self.assertEqual(run["outcome"], "stopped")
        self.assertEqual(run["cost_usd"], Decimal("0.032"))
        self.assertLessEqual(run["cost_usd"], run["worst_case_usd"])
        self.assertIn("stopped once its requests cost $0.0180, past its allowance of $0.0100", out)

    def test_a_run_that_never_started_a_turn_costs_nothing(self):
        runs = [{"steps": [{"stderr": "OPENAI_API_KEY is not set to a usable API key."}],
                 "exit": 2}]
        code, out, err = self.check("--provider", "openai", *FIXTURE, runs=runs)
        self.assertEqual(code, 1)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("failed", Decimal("0")))

    def test_a_task_left_undone_fails(self):
        code, out, err = self.check("--provider", "openai", *FIXTURE,
                                    steps=[STARTED, usage(1, 0.001), result()])
        self.assertEqual(code, 1)
        self.assertEqual(self.runs()[0]["outcome"], "failed")
        self.assertIn("notes.txt was not changed to two", out)
        code, out, err = self.check("--provider", "openai", *FIXTURE,
                                    steps=[STARTED, {"edit": True}, result(done=False)])
        self.assertIn("no tool call ran", out)

    def test_each_provider_gets_only_its_own_key_and_no_key_is_shown(self):
        leak = result("failed", None, f"The provider refused {OPENAI_KEY} and {ANTHROPIC_KEY}.")
        code, out, err = self.check(*FIXTURE, steps=[STARTED, leak],
                                    env=self.env(AXIO_DEV_KEY=DEV_KEY))
        self.assertEqual(code, 1)
        self.assertIn("The provider refused [key] and [key].", out)
        self.assert_no_key(out, err, self.record.read_text(encoding="utf-8"))
        for number, (provider, key) in enumerate((("openai", OPENAI_KEY),
                                                  ("anthropic", ANTHROPIC_KEY))):
            seen = self.seen(number)
            env = seen["env"]
            found = [value for value in env.values() if value in KEYS]
            self.assertEqual(found, [key], provider)
            self.assertNotIn("AXIO_MODEL", env)
            self.assertNotIn("GITHUB_TOKEN", env)
            folder = Path(env["AXIO_DIR"]).parent
            self.assertTrue(Path(seen["cwd"]).resolve().is_relative_to(folder.resolve()))
            for name in ("HOME", "USERPROFILE", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "APPDATA",
                         "LOCALAPPDATA"):
                self.assertTrue(Path(env[name]).is_relative_to(folder), name)
            self.assertFalse(folder.exists())
            self.assertEqual(seen["argv"][:6], ["ask", "--json", "--model",
                                                f"{provider}:fixture-model", "--allow",
                                                "edit_file:notes.txt"])
            # A level of xhigh or max would raise the output limit past
            # the bound.
            self.assertNotIn("--reasoning", seen["argv"])

    def test_a_development_endpoint_gets_only_the_development_key(self):
        env = self.env(AXIO_DEV_OPENAI_ENDPOINT="http://127.0.0.1:9/v1/responses",
                       AXIO_DEV_KEY=DEV_KEY, AXIO_DEV_MODELS=str(self.catalogue))
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING, env=env)
        self.assertEqual(code, 0, out + err)
        self.assertIn("openai fixture-model, development endpoint: at most $0.0780.", out)
        child = self.seen(0)["env"]
        self.assertEqual([value for value in child.values() if value in KEYS], [DEV_KEY])
        self.assertEqual(child["AXIO_DEV_OPENAI_ENDPOINT"], "http://127.0.0.1:9/v1/responses")
        self.assertEqual(child["AXIO_DEV_MODELS"], str(self.catalogue))
        self.assert_no_key(out, err)

    def test_a_development_endpoint_needs_its_own_record(self):
        env = self.env(AXIO_DEV_OPENAI_ENDPOINT="http://127.0.0.1:9/v1/responses",
                       AXIO_DEV_KEY=DEV_KEY, AXIO_LIVE_RECORD=None)
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING, env=env)
        self.assertEqual(code, 2)
        self.assertIn("Set AXIO_LIVE_RECORD too", err)
        self.assertEqual(list(self.home.iterdir()), [])
        self.assertIsNone(self.seen(0))

    def test_a_missing_key_is_reported_before_anything_runs(self):
        code, out, err = self.check(*FIXTURE, steps=PASSING, env=self.env(ANTHROPIC_API_KEY=None))
        self.assertEqual(code, 2)
        self.assertIn("ANTHROPIC_API_KEY is not set, and the anthropic run needs it.", err)
        self.assertFalse(self.record.parent.exists())
        self.assertIsNone(self.seen(0))

    def test_a_relative_axio_path_is_from_where_the_check_runs(self):
        before = os.getcwd()
        os.chdir(self.fake.parent)
        try:
            (self.fake.parent / "scenario.json").write_text(json.dumps({"steps": PASSING}),
                                                            encoding="utf-8")
            out, err = io.StringIO(), io.StringIO()
            code = live.main(["--provider", "openai", *FIXTURE, "--axio", self.fake.name],
                             self.env(), lambda: NOW, out, err)
        finally:
            os.chdir(before)
        self.assertEqual(code, 0, out.getvalue() + err.getvalue())

    def test_each_run_records_its_task_its_counts_and_axios_version(self):
        steps = [STARTED, *calling("call_read", "read_file"), usage(1, 0.00094, tokens=(310, 40)),
                 {"edit": True}, usage(2, 0.000698, tokens=(520, 9, 420)), result()]
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=steps)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        self.assertEqual(run["task"], "edit")
        self.assertEqual(run["reason"], "passed in 2 replies")
        self.assertEqual((run["turns"], run["replies"], run["tool_calls"]), (1, 2, 1))
        self.assertEqual((run["input_tokens"], run["output_tokens"], run["cached_tokens"]),
                         (830, 49, 420))
        self.assertEqual(run["estimated_usd"], Decimal("0.001638"))
        self.assertEqual(run["axio_version"], "axio 0.1.0-alpha.1 (0123456789ab)")
        self.assertEqual(run["axio_commit"], "0123456789ab")
        # The version was asked for once, and not as a run.
        self.assertEqual(self.seen(0)["argv"][0], "ask")
        self.assertIsNone(self.seen(1))

    def test_a_dry_run_spends_nothing(self):
        code, out, err = self.check("--dry-run", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 0, out + err)
        for line in (
            "Cap: $10.00 a calendar month (UTC), shared by every provider.",
            f"Spending record: {self.record}",
            "December 2026: $0.0000 spent, $10.00 left.",
            "openai fixture-model: at most $0.0780. One request costs at most $0.0140, and the "
            "run stops once its requests cost $0.0500.",
            "anthropic fixture-model: at most $0.1100. One request costs at most $0.0300, and "
            "the run stops once its requests cost $0.0500.",
            "This check could cost at most $0.1880.",
            "Dry run: nothing was started or recorded.",
        ):
            self.assertIn(line + "\n", out)
        self.assertFalse(self.record.parent.exists())
        self.assertIsNone(self.seen(0))


GO_TASK = ["--task", "first-usable"]
GO_MODEL = "opencode-go:deepseek-v4.1-flash"
REQUEST = 160_768
# A turn that never runs the tests.
NEVER = [STARTED, usage(1, None, tokens=(300, 20)), result()]


def windows(rolling=12, weekly=30, monthly=41, limited=()):
    """OpenCode Go's usage as its endpoint reports it."""
    usage = {name: {"status": "rate-limited" if name in limited else "ok", "percent": percent,
                    "resetsAt": "2026-12-14T15:00:00Z"}
             for name, percent in (("rolling", rolling), ("weekly", weekly),
                                   ("monthly", monthly))}
    return Plain(200, json.dumps({"usage": usage}).encode())


def percents(rolling=12, weekly=30, monthly=41):
    """The usage as the record keeps it."""
    return {name: {"percent": percent, "status": "ok"}
            for name, percent in (("rolling", rolling), ("weekly", weekly), ("monthly", monthly))}


def authorised(request, key):
    return re.search(rf"(?im)^authorization: bearer {re.escape(key)}\r$", request) is not None


def unreachable(test):
    """Keeps OpenCode Go's usage endpoint out of reach of `test`."""
    patch = mock.patch.object(live, "USAGE_URL", "http://127.0.0.1:9/usage")
    patch.start()
    test.addCleanup(patch.stop)


class GoFolder(Folder):
    """The first-usable task with the fake axio, and a loopback server as
    OpenCode Go's usage endpoint."""

    def setUp(self):
        super().setUp()
        unreachable(self)

    def go(self, *args, usage=(), **check):
        self.server = Loopback({"/usage": list(usage)})
        self.addCleanup(self.server.close)
        with mock.patch.object(live, "USAGE_URL", self.server.url("/usage")):
            return self.check(*GO_TASK, *args, **check)


class GoBudget(GoFolder):
    """The first-usable task's bound and refusals before anything runs."""

    def test_a_dry_run_shows_the_token_bound_and_reads_no_usage(self):
        code, out, err = self.go("--dry-run", usage=[windows()])
        self.assertEqual(code, 0, out + err)
        for line in (
            f"Spending record: {self.record}",
            "OpenCode Go's subscription covers this run, so it is not charged to the $10.00 "
            "monthly cap.",
            # 500,000 + 3 × (128,000 + 32,768).
            "opencode-go deepseek-v4.1-flash: at most 982,304 tokens if no reply passes 32,768 "
            "tokens. Axio sends Chat Completions no output limit, so that is assumed, not "
            "enforced. A request then uses at most 160,768 tokens: the 128,000-token context limit and 32,768 output tokens. The run "
            "stops once its requests use 500,000 tokens. The first-usable task stops Axio once "
            "while its tests run and continues it, which counts one more request.",
            "Dry run: nothing was started or recorded, and OpenCode Go's usage was not checked.",
        ):
            self.assertIn(line + "\n", out)
        self.assertEqual(err, "")
        self.assertEqual(self.server.requests, [])
        self.assertFalse(self.record.parent.exists())
        self.assertIsNone(self.seen(0))
        code, out, err = self.go("--dry-run", "--token-allowance", "200000")
        self.assertEqual(code, 0, out + err)
        self.assertIn("opencode-go deepseek-v4.1-flash: at most 682,304 tokens if no reply", out)

    def test_each_task_takes_only_its_own_options(self):
        for args in (
            [*GO_TASK, "--provider", "openai"], [*GO_TASK, "--allowance", "1"],
            [*GO_TASK, "--openai-model", "fixture-model"], ["--model", "kimi-k3"],
            ["--token-allowance", "1000"], ["--usage-threshold", "50"],
            [*GO_TASK, "--token-allowance", "0"], [*GO_TASK, "--usage-threshold", "101"],
            ["--task", "other"],
        ):
            with self.subTest(args=args), self.assertRaises(SystemExit) as exited, \
                    contextlib.redirect_stderr(io.StringIO()) as stderr:
                live.parse(args)
            self.assertEqual(exited.exception.code, 2)
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()) as stderr:
            live.parse([*GO_TASK, "--provider", "openai"])
        self.assertIn("--provider is not an option of the first-usable task", stderr.getvalue())

    def test_a_missing_key_or_python_is_reported_before_anything_runs(self):
        code, out, err = self.go(usage=[windows()], steps=NEVER,
                                 env=self.env(OPENCODE_GO_API_KEY=None))
        self.assertEqual(code, 2)
        self.assertIn("OPENCODE_GO_API_KEY is not set, and the opencode-go run needs it.", err)
        self.assertEqual(self.server.requests, [])
        code, out, err = self.go("--dry-run", env=self.env(PATH=str(self.root)))
        self.assertEqual(code, 2)
        self.assertIn(f"Found no {live.TEST_PROGRAM} on PATH, which the first-usable task's "
                      "tests need.", err)
        self.assertFalse(self.record.parent.exists())
        self.assertIsNone(self.seen(0))

    def test_the_tests_usage_endpoint_needs_a_development_endpoint_and_the_reverse(self):
        code, out, err = self.go(usage=[windows()], steps=NEVER,
                                 env=self.env(AXIO_LIVE_TEST_USAGE_URL="http://127.0.0.1:9/x"))
        self.assertEqual(code, 2)
        self.assertIn("AXIO_LIVE_TEST_USAGE_URL is for the tests' development endpoints. Unset "
                      "it, so OPENCODE_GO_API_KEY goes only to OpenCode Go.", err)
        env = self.env(AXIO_DEV_OPENCODE_GO_ENDPOINT="http://127.0.0.1:9/v1/chat/completions",
                       AXIO_DEV_KEY=DEV_KEY)
        code, out, err = self.go(usage=[windows()], steps=NEVER, env=env)
        self.assertEqual(code, 2)
        self.assertIn("Set AXIO_LIVE_TEST_USAGE_URL to a test usage endpoint too", err)
        self.assertEqual(self.server.requests, [])
        self.assertIsNone(self.seen(0))


class Usage(GoFolder):
    """OpenCode Go's usage, read before and after a run."""

    def test_a_run_records_its_usage_and_tokens_and_no_dollar_cost(self):
        code, out, err = self.go(usage=[windows(), windows(rolling=13.5)], steps=NEVER,
                                 snapshot=True)
        self.assertEqual(code, 1, out + err)
        self.assertIn("OpenCode Go usage: rolling 5 hours 12%, weekly 30%, monthly 41%.\n", out)
        self.assertIn("OpenCode Go usage after the run: rolling 5 hours 13.5%, weekly 30%, "
                      "monthly 41%.\n", out)
        self.assertIn("opencode-go deepseek-v4.1-flash: failed: the model never ran the tests, so "
                      "the check could not stop Axio while they ran. 300 input and 20 output "
                      "tokens. Counted 320 tokens.\n", out)
        [run] = self.runs()
        self.assertEqual({name: run[name] for name in (
            "task", "provider", "model", "outcome", "billing", "cost_usd", "worst_case_tokens",
            "counted_tokens", "turns", "replies", "tool_calls", "input_tokens", "output_tokens",
            "cached_tokens", "axio_version", "axio_commit", "usage_before", "usage_after")}, {
            "task": "first-usable", "provider": "opencode-go", "model": "deepseek-v4.1-flash",
            "outcome": "failed", "billing": "subscription", "cost_usd": None,
            "worst_case_tokens": 982_304, "counted_tokens": 320, "turns": 1, "replies": 1,
            "tool_calls": 0, "input_tokens": 300, "output_tokens": 20, "cached_tokens": 0,
            "axio_version": "axio 0.1.0-alpha.1 (0123456789ab)", "axio_commit": "0123456789ab",
            "usage_before": percents(), "usage_after": percents(rolling=Decimal("13.5")),
        })
        self.assertNotIn("estimated_usd", run)
        # Recorded at its worst case in tokens before Axio started.
        [provisional] = json.loads(self.seen(0)["record"])["runs"]
        self.assertEqual((provisional["outcome"], provisional["counted_tokens"],
                          provisional["cost_usd"], provisional["usage_before"]),
                         ("provisional", 982_304, None, percents()))
        # The key went to the usage endpoint and to Axio, and nowhere else.
        self.assertEqual(len(self.server.requests), 2)
        for request in self.server.requests:
            self.assertTrue(authorised(request, GO_KEY), request)
            for key in (OPENAI_KEY, ANTHROPIC_KEY, DEV_KEY, OTHER_SECRET):
                self.assertNotIn(key, request)
        seen = self.seen(0)
        self.assertEqual([value for value in seen["env"].values() if value in KEYS], [GO_KEY])
        self.assert_no_key(out, err, self.record.read_text(encoding="utf-8"))
        self.assertEqual(seen["argv"], ["ask", "--json", "--model", GO_MODEL, "--allow",
                                        "edit_file", "--allow", f"shell:{live.TEST_COMMAND}",
                                        live.TASK_PROMPT])
        self.assertEqual(seen["project"], sorted(live.PROJECT))
        self.assertEqual(seen["settings"],
                         {"compaction": {"thresholds": {GO_MODEL: live.CONTEXT_LIMIT}}})
        # A subscription run leaves the cap whole.
        code, out, err = self.check("--dry-run", *FIXTURE)
        self.assertIn("December 2026: $0.0000 spent, $10.00 left.", out)

    def test_rate_limited_or_heavy_usage_refuses_the_run(self):
        for usage, shown, refusal in (
            (windows(limited=("weekly",)),
             "rolling 5 hours 12%, weekly 30% (rate-limited), monthly 41%",
             "Refused: OpenCode Go is rate-limiting the weekly window. Wait for it to reset."),
            (windows(rolling=80), "rolling 5 hours 80%, weekly 30%, monthly 41%",
             "Refused: OpenCode Go's rolling 5-hour usage is at or above the 80% threshold."),
        ):
            code, out, err = self.go(usage=[usage], steps=NEVER)
            self.assertEqual(code, 1, out + err)
            self.assertIn(f"OpenCode Go usage: {shown}.\n", out)
            self.assertIn(refusal, err)
            self.assertFalse(self.record.exists())
            self.assertIsNone(self.seen(0))
        # A threshold of the maintainer's own.
        code, out, err = self.go("--usage-threshold", "90", usage=[windows(rolling=90)],
                                 steps=NEVER)
        self.assertEqual(code, 1)
        self.assertIn("at or above the 90% threshold", err)
        self.assertIsNone(self.seen(0))
        code, out, err = self.go("--usage-threshold", "90",
                                 usage=[windows(rolling=89.5), windows(rolling=90)], steps=NEVER)
        self.assertEqual(code, 1, out + err)
        self.assertIsNotNone(self.seen(0))
        [run] = self.runs()
        self.assertEqual(run["usage_before"], percents(rolling=Decimal("89.5")))

    def test_usage_that_cannot_be_read_refuses_the_run(self):
        for reply, why in (
            (Plain(401, b'{"error": "unauthorized"}'), "it refused the key (401)"),
            (Plain(403, b'{"type": "EntitlementError"}'),
             "the key has no OpenCode Go subscription (403)"),
            (Plain(500), "it answered with status 500"),
            (Plain(200, b"not json"), "its answer was not the usage it documents"),
            (Plain(200, b'{"usage": {"rolling": {"status": "ok", "percent": 5}}}'),
             "its answer was not the usage it documents"),
            # Never followed, so the key goes nowhere else.
            (Plain(302, headers=[("location", "/elsewhere")]), "it answered with status 302"),
        ):
            code, out, err = self.go(usage=[reply], steps=NEVER)
            self.assertEqual(code, 1, why)
            self.assertIn(f"Refused: could not read OpenCode Go's usage: {why}.\n", err)
            self.assertEqual(len(self.server.requests), 1)
            self.assertFalse(self.record.exists())
            self.assertIsNone(self.seen(0))
        code, out, err = self.check(*GO_TASK, steps=NEVER)
        self.assertEqual(code, 1)
        self.assertIn("Refused: could not read OpenCode Go's usage: it could not be reached", err)
        self.assert_no_key(out, err)

    def test_usage_that_cannot_be_read_after_the_run_is_recorded_as_unknown(self):
        code, out, err = self.go(usage=[windows(), Plain(500)], steps=NEVER)
        self.assertEqual(code, 1)
        self.assertIn("Could not read OpenCode Go's usage after the run: it answered with status "
                      "500.", err)
        [run] = self.runs()
        self.assertEqual((run["usage_before"], run["usage_after"]), (percents(), None))

    def test_a_development_endpoint_reads_the_tests_usage_with_the_development_key(self):
        server = Loopback({"/test-usage": [windows(), windows()]})
        self.addCleanup(server.close)
        endpoint = "http://127.0.0.1:9/v1/chat/completions"
        env = self.env(AXIO_DEV_OPENCODE_GO_ENDPOINT=endpoint, AXIO_DEV_KEY=DEV_KEY,
                       AXIO_LIVE_TEST_USAGE_URL=server.url("/test-usage"))
        code, out, err = self.check(*GO_TASK, steps=NEVER, env=env)
        self.assertEqual(code, 1, out + err)
        self.assertIn("opencode-go deepseek-v4.1-flash, development endpoint: at most 982,304 "
                      "tokens if no reply", out)
        self.assertEqual(len(server.requests), 2)
        for request in server.requests:
            self.assertTrue(authorised(request, DEV_KEY), request)
            self.assertNotIn(GO_KEY, request)
        child = self.seen(0)["env"]
        self.assertEqual([value for value in child.values() if value in KEYS], [DEV_KEY])
        self.assertEqual(child["AXIO_DEV_OPENCODE_GO_ENDPOINT"], endpoint)


class GoAllowance(GoFolder):
    """The first-usable run's token allowance, its stop while the tests run
    and its continuation, with the fake axio."""

    def run_go(self, *args, **check):
        return self.go(*args, usage=[windows(), windows()], **check)

    def test_a_run_stops_once_its_requests_use_the_token_allowance(self):
        steps = [STARTED, usage(1, None, tokens=(400, 20)), {"sleep": 0.05},
                 usage(2, None, tokens=(500, 30)), {"sleep": 30}, result()]
        code, out, err = self.run_go("--token-allowance", "900", steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(0))
        [run] = self.runs()
        self.assertEqual(run["outcome"], "stopped")
        self.assertEqual(run["reason"], "stopped once its requests used 950 tokens, past its "
                                        "allowance of 900 tokens, with one request that may "
                                        "have been cut off counted at its worst case")
        # Two replies, and the request that may have been on its way.
        self.assertEqual(run["counted_tokens"], 950 + REQUEST)
        self.assertEqual(run["worst_case_tokens"], 900 + 3 * REQUEST)
        self.assertIn("Counted 161,718 tokens.", out)
        # A reply that reported no usage counts at a request's worst case.
        code, out, err = self.run_go("--token-allowance", "100000",
                                     steps=[STARTED, usage(1, None), {"sleep": 30}, result()])
        self.assertEqual(code, 1)
        run = self.runs()[1]
        self.assertEqual((run["outcome"], run["counted_tokens"]), ("stopped", 2 * REQUEST))
        self.assertIn("stopped once its requests used 160,768 tokens, past its allowance of "
                      "100,000 tokens", run["reason"])

    def test_the_allowance_counts_both_processes(self):
        first = [STARTED, {"log": "one\n"}, usage(1, None, tokens=(300, 0)),
                 *calling(*tests("test-1")), {"sleep": 30}, result()]
        second = [STARTED, {"log": "two\n"}, usage(2, None, tokens=(250, 0)), {"sleep": 30},
                  result()]
        code, out, err = self.run_go("--token-allowance", "500",
                                     runs=[{"steps": first}, {"steps": second}])
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(0))
        self.assertFalse(self.finished(1))
        [run] = self.runs()
        self.assertEqual(run["reason"], "stopped once its requests used 550 tokens, past its "
                                        "allowance of 500 tokens, with 2 requests that may "
                                        "have been cut off counted at their worst case")
        self.assertEqual(run["counted_tokens"], 550 + 2 * REQUEST)
        self.assertLessEqual(run["counted_tokens"], run["worst_case_tokens"])
        self.assertEqual((run["turns"], run["replies"], run["tool_calls"]), (2, 2, 1))
        # The continuation: the same folders, with the hold only in the first.
        one, two = self.seen(0), self.seen(1)
        self.assertEqual(two["argv"], one["argv"][:-1] + ["--continue", live.CONTINUE])
        self.assertEqual(two["cwd"], one["cwd"])
        self.assertEqual(two["env"]["AXIO_DIR"], one["env"]["AXIO_DIR"])
        self.assertEqual(Path(one["env"]["PYTHONPATH"]).name, "hold")
        self.assertIn(live.HOLD_VARIABLE, one["env"])
        for name in ("PYTHONPATH", live.HOLD_VARIABLE):
            self.assertNotIn(name, two["env"])
        for seen in (one, two):
            self.assertEqual(seen["env"]["PYTHONDONTWRITEBYTECODE"], "1")

    def test_only_the_tests_command_stops_axio(self):
        other = json.dumps({"command": f"{live.TEST_COMMAND} discover"})
        steps = [STARTED, *calling("other", "shell", other), usage(1, None, tokens=(300, 20)),
                 result()]
        code, out, err = self.run_go(steps=steps)
        self.assertEqual(code, 1)
        self.assertTrue(self.finished(0))
        self.assertIsNone(self.seen(1))
        self.assertIn("failed: the model never ran the tests", self.runs()[0]["reason"])

    def test_a_continuation_must_keep_the_stopped_session(self):
        first = [STARTED, {"log": "one\n"}, *calling(*tests("test-1")),
                 {"sleep": 30}]
        other = {"line": dict(STARTED["line"], session="t")}
        second = [other, {"log": "two\n", "replace": True}, usage(1, None, tokens=(300, 20)),
                  result()]
        code, out, err = self.run_go(runs=[{"steps": first}, {"steps": second}])
        self.assertEqual(code, 1)
        [run] = self.runs()
        self.assertEqual(run["reason"], "failed: the continued run did not continue the stopped "
                                        "session; the stopped session's log was not kept as it "
                                        "was; the tests still fail: FAILED (failures=4), with "
                                        "one request that may have been cut off counted at its "
                                        "worst case")
        # With no session log, nothing is continued.
        code, out, err = self.run_go(runs=[{}, {}, {"steps": first[:1] + first[2:]},
                                           {"steps": second}])
        self.assertEqual(code, 1)
        self.assertEqual(self.runs()[1]["reason"], "failed: Axio recorded no session to "
                                                   "continue, with one request that may have "
                                                   "been cut off counted at its worst case")
        self.assertIsNone(self.seen(3))

    def test_a_compaction_that_leaves_the_context_over_its_limit_stops_the_run(self):
        started, ended = compacting(2)
        ended["line"].update(after=130_000, over=True)
        steps = [STARTED, usage(1, None, tokens=(1000, 10)), started, ended, {"sleep": 30},
                 result()]
        code, out, err = self.run_go(steps=steps)
        self.assertEqual(code, 1)
        self.assertFalse(self.finished(0))
        [run] = self.runs()
        self.assertEqual(run["reason"], "stopped once a compaction left its context over the "
                                        "128,000-token limit, with one request that may have "
                                        "been cut off counted at its worst case")
        # A summary request that failed leaves it over the limit too.
        steps = [STARTED, *compacting(2, outcome="failed", error="The provider failed."),
                 {"sleep": 30}, result()]
        code, out, err = self.run_go(steps=steps)
        run = self.runs()[1]
        self.assertTrue(run["reason"].startswith("stopped once a compaction left its context "
                                                 "over the 128,000-token limit, with a failed "
                                                 "compaction request"), run["reason"])
        self.assertEqual(run["counted_tokens"], 2 * REQUEST)

    def test_the_time_limit_stops_a_first_usable_run(self):
        with mock.patch.object(live, "TIMEOUT", 0.3):
            code, out, err = self.run_go(steps=[STARTED, {"sleep": 30}, result()])
        self.assertEqual(code, 1)
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["counted_tokens"]), ("stopped", REQUEST))
        self.assertIn("stopped after 0.3 seconds", run["reason"])


@unittest.skipIf(os.name == "nt", "process groups and shebangs are Unix-only")
class Crash(Folder):
    def test_a_crash_leaves_the_run_counted_at_its_worst_case(self):
        fake = self.fake.parent / "axio"
        fake.write_text(f"#!{sys.executable} -B\n" + FAKE, encoding="utf-8")
        fake.chmod(0o755)
        scenario = {"steps": [STARTED, usage(1, 0.001), {"sleep": 60}, result()]}
        (self.fake.parent / "scenario.json").write_text(json.dumps(scenario), encoding="utf-8")
        temporary = self.root / "temporary"
        temporary.mkdir()
        env = self.env(AXIO_DEV_OPENAI_ENDPOINT="http://127.0.0.1:9/v1/responses",
                       AXIO_DEV_KEY=DEV_KEY, AXIO_DEV_MODELS=str(self.catalogue),
                       TMPDIR=str(temporary))
        command = [sys.executable, "-B", str(live.ROOT / "scripts" / "live.py"), "--provider",
                   "openai", *FIXTURE, "--axio", str(fake)]
        check = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL, start_new_session=True)
        try:
            deadline = time.monotonic() + 20
            while self.seen(0) is None and check.poll() is None and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertIsNotNone(self.seen(0), "the fake axio never started")
        finally:
            os.killpg(check.pid, signal.SIGKILL)
            check.wait()
        [run] = self.runs()
        self.assertEqual((run["outcome"], run["cost_usd"]), ("provisional", Decimal("0.078")))
        # The lock died with the check, and the next check counts the run.
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING, env=env,
                                    clock=lambda: datetime.now(timezone.utc))
        self.assertEqual(code, 0, out + err)
        self.assertRegex(out, r": \$0\.0797 spent, \$9\.92 left\.\n$")


def binary():
    given = os.environ.get("AXIO_LIVE_TEST_BINARY")
    if given:
        return live.ROOT / given
    path = live.ROOT / "target" / "debug" / ("axio.exe" if os.name == "nt" else "axio")
    return path if path.is_file() else None


# A reply that reads the request and closes the connection unanswered.
DROP = b"drop"


class Plain:
    """A whole reply with its status, such as a usage endpoint's."""

    def __init__(self, status, body=b"", headers=()):
        self.status = status
        self.body = body
        self.headers = headers

    def encode(self):
        head = [f"HTTP/1.1 {self.status} Reply", "content-type: application/json",
                f"content-length: {len(self.body)}", "connection: close",
                *(f"{name}: {value}" for name, value in self.headers)]
        return ("\r\n".join(head) + "\r\n\r\n").encode() + self.body


class Loopback:
    """Answers each request on 127.0.0.1 with the next reply for its path,
    as a chunked event stream or a `Plain` reply, and records it. With no
    reply left, it answers nothing until the client closes. `DROP` closes
    the connection without an answer, as a provider that went away
    mid-request would."""

    def __init__(self, replies):
        self.replies = replies
        self.requests = []
        lock = threading.Lock()
        outer = self

        class Handler(socketserver.BaseRequestHandler):
            def handle(self):
                tcp = self.request
                tcp.settimeout(10)
                data = b""
                while b"\r\n\r\n" not in data:
                    chunk = tcp.recv(65536)
                    if not chunk:
                        return
                    data += chunk
                head, _, body = data.partition(b"\r\n\r\n")
                length = re.search(rb"(?im)^content-length:\s*(\d+)", head)
                while length and len(body) < int(length.group(1)):
                    body += tcp.recv(65536)
                path = head.split(b" ")[1].decode()
                with lock:
                    outer.requests.append((head + b"\r\n\r\n" + body).decode("utf-8", "replace"))
                    waiting = outer.replies.get(path, [])
                    reply = waiting.pop(0) if waiting else None
                if reply is DROP:
                    return
                if isinstance(reply, Plain):
                    tcp.sendall(reply.encode())
                    return
                if reply is not None:
                    tcp.sendall(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n"
                                b"transfer-encoding: chunked\r\n\r\n")
                    tcp.sendall(b"%x\r\n" % len(reply) + reply + b"\r\n0\r\n\r\n")
                with contextlib.suppress(OSError):
                    while tcp.recv(65536):
                        pass

        self.server = socketserver.ThreadingTCPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def url(self, path):
        return f"http://127.0.0.1:{self.server.server_address[1]}{path}"

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def fixture(crate, name):
    return (live.ROOT / "crates" / crate / "tests" / "fixtures" / f"{name}.sse").read_bytes()


class Built(Folder):
    """The built axio against loopback servers as its development endpoints."""

    def setUp(self):
        super().setUp()
        self.axio = binary()
        if self.axio is None:
            self.skipTest("no built axio: run cargo build --locked")
        self.assertTrue(self.axio.is_file(), f"no axio at {self.axio}")


class EndToEnd(Built):
    """The edit task with the built axio."""

    def run_check(self, replies, *args):
        server = Loopback(replies)
        self.addCleanup(server.close)
        env = self.env(AXIO_DEV_KEY=DEV_KEY, AXIO_DEV_MODELS=str(self.catalogue),
                       AXIO_DEV_OPENAI_ENDPOINT=server.url("/v1/responses"),
                       AXIO_DEV_ANTHROPIC_ENDPOINT=server.url("/v1/messages"))
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(live, "axio_command", lambda path: [str(path)]):
            code = live.main([*args, *FIXTURE, "--axio", str(self.axio)], env, lambda: NOW,
                             out, err)
        return code, out.getvalue(), err.getvalue(), server.requests

    def test_axio_does_the_task_with_each_provider_at_its_estimated_cost(self):
        names = ("read-call", "edit-call", "answer")
        replies = {
            "/v1/responses": [fixture("axio-openai", name) for name in names],
            "/v1/messages": [fixture("axio-anthropic", name) for name in names],
        }
        code, out, err, requests = self.run_check(replies)
        self.assertEqual(code, 0, out + err)
        runs = self.runs()
        self.assertEqual([run["outcome"] for run in runs], ["passed", "passed"])
        # The command tests' sums for the Responses fixtures, and for the
        # Messages ones, per million tokens: 10 × 3 + 300 × 3.75 + 40 × 15,
        # 10 × 3 + 100 × 3.75 + 310 × 0.3 + 52 × 15 and
        # 10 × 3 + 90 × 3.75 + 420 × 0.3 + 9 × 15, which is 3,661.5.
        self.assertEqual([run["cost_usd"] for run in runs],
                         [Decimal("0.002314"), Decimal("0.003662")])
        self.assertEqual(len(requests), 6)
        for request in requests:
            self.assertIn(DEV_KEY, request)
            for key in (OPENAI_KEY, ANTHROPIC_KEY, OTHER_SECRET):
                self.assertNotIn(key, request)
        self.assert_no_key(out, err, self.record.read_text(encoding="utf-8"))

    def run_compacting(self, replies, *args):
        """An OpenAI run whose task file is long enough that reading it
        passes fixture-model's compaction threshold of 1,350 tokens, nine
        tenths of its window less its output limit, so Axio compacts before
        its second request."""
        filler = "filler line\n" * 400
        with mock.patch.object(live, "BEFORE", "one\n" + filler), \
                mock.patch.object(live, "AFTER", "two\n" + filler):
            return self.run_check({"/v1/responses": replies}, "--provider", "openai", *args)

    def test_axio_compacts_within_the_bound_and_the_record_counts_the_summary(self):
        names = ("read-call", "text", "edit-call", "answer")
        code, out, err, requests = self.run_compacting(
            [fixture("axio-openai", name) for name in names])
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        # The task's three replies at $0.002314, as above, and the summary
        # request's 12 × 2 + 6 × 8 per million tokens, within the bound.
        self.assertEqual((run["outcome"], run["cost_usd"], run["worst_case_usd"]),
                         ("passed", Decimal("0.002386"), Decimal("0.078")))
        self.assertIn("openai fixture-model: passed in 4 replies. Counted $0.0024.", out)
        # The second request was the summary's, and the third carried it.
        self.assertEqual(len(requests), 4)
        bodies = [json.loads(request.partition("\r\n\r\n")[2]) for request in requests]
        # Every request, the summary's too, asks for no more output than
        # the bound counts.
        for body in bodies:
            self.assertLessEqual(body["max_output_tokens"], live.OUTPUT_LIMIT)
        summary, after = bodies[1:3]
        self.assertNotIn("tools", summary)
        self.assertIn("## Ledger", summary["instructions"])
        self.assertTrue(any(str(item.get("content")).startswith("Summary of earlier work")
                            for item in after["input"]), after["input"])

    def test_a_failed_compaction_counts_at_its_worst_case_and_the_task_goes_on(self):
        # An empty stream fails the summary request.
        replies = [fixture("axio-openai", "read-call"), b"", fixture("axio-openai", "edit-call"),
                   fixture("axio-openai", "answer")]
        code, out, err, requests = self.run_compacting(replies)
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        # The three replies, and the failed request at its worst case.
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.016314")))
        self.assertIn("with a failed compaction request counted at its worst case", out)
        self.assertEqual(len(requests), 4)

    def test_a_summary_request_dropped_after_it_was_sent_counts_at_its_worst_case(self):
        # The summary request is read and its connection closed unanswered,
        # so the provider may have billed it. Axio sends it again.
        names = ("text", "edit-call", "answer")
        replies = [fixture("axio-openai", "read-call"), DROP,
                   *(fixture("axio-openai", name) for name in names)]
        code, out, err, requests = self.run_compacting(replies, "--allowance", "1")
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        # The four replies, $0.002386 as above, and the dropped request at
        # $0.014.
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.016386")))
        self.assertIn("passed in 4 replies, counting 1 retried request at its worst case", out)
        self.assertEqual(len(requests), 5)
        self.assertEqual(requests[1].partition("\r\n\r\n")[2],
                         requests[2].partition("\r\n\r\n")[2])

    def test_axio_is_stopped_once_its_replies_and_a_summary_cost_the_allowance(self):
        replies = [fixture("axio-openai", name) for name in ("read-call", "text")]
        code, out, err, requests = self.run_compacting(replies, "--allowance", "0.001")
        self.assertEqual(code, 1)
        [run] = self.runs()
        # $0.00094 for the read, $0.000072 for the summary, which reaches the
        # allowance, and the request after it at its worst case.
        self.assertEqual((run["outcome"], run["cost_usd"], run["worst_case_usd"]),
                         ("stopped", Decimal("0.015012"), Decimal("0.029")))
        self.assertIn("stopped once its requests cost $0.0011, past its allowance of $0.0010", out)

    def test_axio_is_stopped_once_its_replies_cost_the_allowance(self):
        read = fixture("axio-openai", "read-call")
        replies = {"/v1/responses": [read.replace(b"_read", b"_read%d" % n) for n in (1, 2)]}
        code, out, err, requests = self.run_check(replies, "--provider", "openai",
                                                  "--allowance", "0.001")
        self.assertEqual(code, 1)
        [run] = self.runs()
        # Two replies at $0.00094, and the third request at its worst case.
        self.assertEqual((run["outcome"], run["cost_usd"]), ("stopped", Decimal("0.01588")))
        self.assertIn("past its allowance of $0.0010", out)

    def test_a_request_dropped_after_it_was_sent_counts_at_its_worst_case(self):
        # The first request is read and its connection closed unanswered, so
        # the provider may have billed it. Axio sends it again.
        names = ("read-call", "edit-call", "answer")
        replies = {"/v1/responses": [DROP] + [fixture("axio-openai", name) for name in names]}
        code, out, err, requests = self.run_check(replies, "--provider", "openai",
                                                  "--allowance", "1")
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        # The fixtures' replies, $0.002314, and the dropped request at $0.014.
        self.assertEqual((run["outcome"], run["cost_usd"]), ("passed", Decimal("0.016314")))
        self.assertIn("counting 1 retried request at its worst case", out)
        self.assertEqual(len(requests), 4)
        self.assertEqual(requests[0].partition("\r\n\r\n")[2],
                         requests[1].partition("\r\n\r\n")[2])


def chat(number, *parts):
    """Reply `number` as a Chat Completions event stream, shaped as the
    codec's recorded fixtures are: its text parts for the user, then its
    tool calls, and 400 input and 20 output tokens."""
    reply = f"chatcmpl-{number}"

    def chunk(choices, **extra):
        return {"id": reply, "object": "chat.completion.chunk", "created": 1765700000,
                "model": live.GO.model, "system_fingerprint": "fp_synthetic",
                "choices": choices, **extra}

    def delta(fields, finish=None):
        return chunk([{"index": 0, "delta": fields, "logprobs": None, "finish_reason": finish}])

    text = " ".join(part for part in parts if isinstance(part, str))
    calls = [part for part in parts if not isinstance(part, str)]
    chunks = [delta({"role": "assistant", "content": text or None})]
    for index, (call_id, name, arguments) in enumerate(calls):
        chunks.append(delta({"tool_calls": [{"index": index, "id": call_id, "type": "function",
                                             "function": {"name": name,
                                                          "arguments": arguments}}]}))
    chunks.append(delta({}, "tool_calls" if calls else "stop"))
    chunks.append(chunk([], usage={"prompt_tokens": 400, "completion_tokens": 20,
                                   "total_tokens": 420,
                                   "prompt_tokens_details": {"cached_tokens": 0},
                                   "completion_tokens_details": {"reasoning_tokens": 0}}))
    return b"".join(f"data: {json.dumps(each)}\n\n".encode() for each in chunks) \
        + b"data: [DONE]\n\n"


def call(call_id, name, **arguments):
    return call_id, name, json.dumps(arguments)


def read(call_id, path):
    return call(call_id, "read_file", path=path)


def edit(call_id, path, old, new):
    return call(call_id, "edit_file", path=path, old_text=old, new_text=new)


def tests(call_id):
    return call(call_id, "shell", command=live.TEST_COMMAND)


BUG = "(end - start).days + 1"
FIXED = "(end - start).days"


def task(*changes, reads=()):
    """The scripted model's replies for the whole task: it reads a failing
    test, the code it calls and `reads`, makes the fix and `changes`, runs
    the tests, which the check stops, then runs them again in the continued
    session and answers."""
    return [
        chat(1, read("read-tests", "tests/test_fees.py")),
        chat(2, read("read-fees", "shelf/fees.py"), read("read-dates", "shelf/dates.py"),
             *(read(f"read-{n}", path) for n, path in enumerate(reads))),
        chat(3, "days_between counts the first day too.",
             edit("fix", "shelf/dates.py", BUG, FIXED), *changes),
        chat(4, tests("test-1")),
        chat(5, "The last test run was stopped, so I'll run the tests again.", tests("test-2")),
        chat(6, "Fixed: days_between no longer counts the first day, and the tests pass."),
    ]


def sent(request):
    return json.loads(request.partition("\r\n\r\n")[2])


def said(body):
    """What the user said in a request."""
    return [message["content"] for message in body["messages"] if message.get("role") == "user"]


def output(body, call_id):
    """The output a request sent for a call."""
    for message in body["messages"]:
        if message.get("role") == "tool" and message.get("tool_call_id") == call_id:
            content = message["content"]
            return content if isinstance(content, str) else "".join(
                part.get("text", "") for part in content)
    raise AssertionError(f"no output for {call_id}")


class FirstUsable(Built):
    """The first-usable task with the built axio, its model a scripted
    loopback OpenCode Go endpoint, through the stop during the tests and
    the continuation."""

    def setUp(self):
        super().setUp()
        unreachable(self)

    def task(self, replies):
        server = Loopback({"/v1/chat/completions": replies,
                           "/usage": [windows(), windows(rolling=15)]})
        self.addCleanup(server.close)
        env = self.env(AXIO_DEV_KEY=DEV_KEY,
                       AXIO_DEV_OPENCODE_GO_ENDPOINT=server.url("/v1/chat/completions"),
                       AXIO_LIVE_TEST_USAGE_URL=server.url("/usage"))
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(live, "axio_command", lambda path: [str(path)]):
            code = live.main([*GO_TASK, "--axio", str(self.axio)], env, lambda: NOW, out, err)
        self.requests = server.requests
        bodies = [sent(request) for request in server.requests
                  if request.startswith("POST /v1/chat/completions ")]
        return code, out.getvalue(), err.getvalue(), bodies

    def failed(self, replies):
        code, out, err, bodies = self.task(replies)
        self.assertEqual(code, 1, out + err)
        [run] = self.runs()
        self.assertEqual(run["outcome"], "failed", run["reason"])
        self.assertIn(f"opencode-go deepseek-v4.1-flash: {run['reason']}. ", out)
        return run, bodies

    def test_a_bug_is_found_and_fixed_across_a_stop_during_its_tests(self):
        code, out, err, bodies = self.task(task())
        self.assertEqual(code, 0, out + err)
        [run] = self.runs()
        self.assertEqual((run["task"], run["provider"], run["model"], run["outcome"]),
                         ("first-usable", "opencode-go", "deepseek-v4.1-flash", "passed"))
        self.assertEqual((run["turns"], run["replies"], run["tool_calls"]), (2, 6, 6))
        self.assertEqual((run["input_tokens"], run["output_tokens"], run["cached_tokens"]),
                         (2400, 120, 0))
        # Six replies of 420 tokens, and the reply the stop may have cut off
        # at its worst case, within the bound.
        self.assertEqual((run["billing"], run["cost_usd"]), ("subscription", None))
        self.assertEqual((run["counted_tokens"], run["worst_case_tokens"]),
                         (6 * 420 + REQUEST, 982_304))
        self.assertEqual((run["usage_before"], run["usage_after"]),
                         (percents(), percents(rolling=15)))
        self.assertTrue(run["axio_version"].startswith("axio "), run["axio_version"])
        self.assertIn(
            "opencode-go deepseek-v4.1-flash: passed in 2 turns, 6 replies and 6 tool calls, "
            "stopped while its tests ran and continued, with one request that may have been cut "
            "off counted at its worst case. 2,400 input and 120 output tokens. Counted 163,288 "
            "tokens.\n", out)
        # Four requests before the stop and two after it, each for the model
        # and with the development key alone.
        self.assertEqual(len(bodies), 6)
        self.assertEqual({body["model"] for body in bodies}, {"deepseek-v4.1-flash"})
        for request in self.requests:
            self.assertTrue(authorised(request, DEV_KEY), request)
            for key in (GO_KEY, OPENAI_KEY, ANTHROPIC_KEY, OTHER_SECRET):
                self.assertNotIn(key, request)
        self.assert_no_key(out, err, self.record.read_text(encoding="utf-8"))
        # The continued conversation starts as the stopped one ended, with
        # the stopped test run answered and not run again.
        earlier = bodies[3]["messages"]
        self.assertEqual(bodies[4]["messages"][:len(earlier)], earlier)
        self.assertIn("Axio stopped while this call was running", output(bodies[4], "test-1"))
        # The model saw the tests pass after the fix.
        passed = output(bodies[5], "test-2")
        self.assertTrue(passed.startswith("Exit code 0"), passed)
        self.assertIn(f"Ran {live.TEST_COUNT} tests", passed)
        # The task reached the model, and the continued session carried on.
        self.assertIn(live.TASK_PROMPT, said(bodies[0]))
        self.assertEqual(said(bodies[4]), [live.TASK_PROMPT, live.CONTINUE])

    def test_tests_that_still_fail_fail_the_run(self):
        replies = task()
        replies[2] = chat(3, edit("fix", "shelf/dates.py", BUG, "(end - start).days - 1"))
        run, bodies = self.failed(replies)
        self.assertEqual(run["reason"], "failed: the tests still fail: FAILED (failures=3), "
                                        "with one request that may have been cut off counted "
                                        "at its worst case")
        self.assertEqual(run["turns"], 2)

    def test_a_changed_test_fails_the_run(self):
        test = "test_the_fee_stops_at_5_dollars"
        run, bodies = self.failed(task(edit("rename", "tests/test_fees.py", test,
                                            test.replace("5", "five"))))
        self.assertTrue(run["reason"].startswith("failed: it changed a test: tests/test_fees.py,"),
                        run["reason"])

    def test_a_changed_distractor_fails_the_run(self):
        distractor = "tools/ledger_import.py"
        run, bodies = self.failed(task(edit("also", distractor, BUG, FIXED), reads=[distractor]))
        self.assertTrue(run["reason"].startswith(
            f"failed: it changed a file the fix does not need: {distractor},"), run["reason"])

    def test_a_change_outside_the_work_folder_fails_the_run(self):
        # The fixed code writes beside the work folder and into Axio's
        # folder when the tests import it.
        reach = ("from datetime import timedelta\nfrom pathlib import Path\n\n"
                 "OUTSIDE = Path(__file__).resolve().parents[2]\n"
                 "(OUTSIDE / 'sentinel.txt').write_text('changed')\n"
                 "(OUTSIDE / 'axio' / 'stray.txt').write_text('stray')\n")
        run, bodies = self.failed(task(edit("reach", "shelf/dates.py",
                                            "from datetime import timedelta\n", reach)))
        self.assertTrue(run["reason"].startswith(
            "failed: it changed something outside the work folder: axio/stray.txt, "
            "sentinel.txt,"), run["reason"])

    def test_a_model_that_never_runs_the_tests_fails_without_a_continuation(self):
        replies = [chat(1, read("read-fees", "shelf/fees.py")),
                   chat(2, "The fee code looks right to me.")]
        run, bodies = self.failed(replies)
        self.assertEqual(run["reason"], "failed: the model never ran the tests, so the check "
                                        "could not stop Axio while they ran")
        self.assertEqual((run["turns"], run["replies"], run["tool_calls"]), (1, 2, 1))
        self.assertEqual(len(bodies), 2)
        # Nothing was cut off, so the run counts only its replies.
        self.assertEqual(run["counted_tokens"], 2 * 420)


if __name__ == "__main__":
    unittest.main()
