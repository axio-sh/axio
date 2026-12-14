"""Decide whether a pull request changes only documentation (stub)."""

from typing import NamedTuple


class Change(NamedTuple):
    status: str
    old_mode: str
    new_mode: str
    path: str


class Unsure(Exception):
    pass


REPORT_STEP = "Report a documentation-only change"
RAN = ("Check repository privacy",)
SKIPPED = {}


def parse(raw):
    return []


def needs_full_ci(changes):
    return None


def merge_base(env, cwd):
    return None


def changed(base, cwd):
    return []


def markdown_reads(path, text):
    return []


def classify(env, cwd):
    pass


def report(env, cwd):
    pass
