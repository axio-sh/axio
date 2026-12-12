"""Hosted measurements for the offline CLI."""

import statistics
import tempfile
from contextlib import contextmanager
from pathlib import Path


def distribution(samples):
    values = sorted(samples)
    return statistics.median(values), values[int(len(values) * 0.95)]


def cpu_percent(cpu_ns, wall_ns):
    return 100 * cpu_ns / wall_ns


@contextmanager
def fixture_directory(parent):
    with tempfile.TemporaryDirectory(dir=parent) as root:
        yield Path(root)
