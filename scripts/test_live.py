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
OTHER_SECRET = "ghp-synthetic-other-secret-0123456789"
KEYS = (OPENAI_KEY, ANTHROPIC_KEY, DEV_KEY, OTHER_SECRET)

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
scenario = json.loads((here / "scenario.json").read_text(encoding="utf-8"))
runs = here / "runs"
runs.mkdir(exist_ok=True)
number = len(list(runs.glob("*.json")))
if "runs" in scenario:
    scenario = scenario["runs"][number]
seen = {"argv": sys.argv[1:], "env": dict(os.environ), "cwd": os.getcwd()}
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
    if "sleep" in step:
        time.sleep(step["sleep"])
(runs / f"{number}.finished").write_text("", encoding="utf-8")
sys.exit(scenario.get("exit", 0))
"""


def usage(step, usd):
    return {"line": {"type": "step.usage", "step": step, "purpose": "turn", "usage": None,
                     "cost": None if usd is None else {"usd": usd, "source": "estimate"}}}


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
            mock.patch.object(live, "axio_command", lambda path: [sys.executable, "-B", str(path)]),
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
            ANTHROPIC_API_KEY=ANTHROPIC_KEY, GITHUB_TOKEN=OTHER_SECRET, AXIO_MODEL="other",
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
        self.record.write_text('{"format": 2, "runs": []}', encoding="utf-8")
        code, out, err = self.check("--provider", "openai", *FIXTURE, steps=PASSING)
        self.assertEqual(code, 2)
        self.assertIn("format 2", err)
        self.assertIsNone(self.seen(0))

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


class Loopback:
    """Answers each request on 127.0.0.1 with the next reply for its path,
    as a chunked event stream, and records it. With no reply left, it
    answers nothing until the client closes. `DROP` closes the connection
    without an answer, as a provider that went away mid-request would."""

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


class EndToEnd(Folder):
    """The built axio against loopback servers as its development endpoints."""

    def setUp(self):
        super().setUp()
        self.axio = binary()
        if self.axio is None:
            self.skipTest("no built axio: run cargo build --locked")
        self.assertTrue(self.axio.is_file(), f"no axio at {self.axio}")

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


if __name__ == "__main__":
    unittest.main()
