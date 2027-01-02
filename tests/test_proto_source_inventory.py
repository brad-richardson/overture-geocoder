"""Reconcile the December source review against the independent coverage run."""

from collections import Counter
import csv
from pathlib import Path


def test_address_sources_reconcile_by_country():
    root = Path(__file__).parents[1] / "benchmarks"
    release = "2026-12-16.0"
    with (root / "2026-12-31-address-coverage.csv").open() as f:
        reference = {row["country"]: int(row["total"]) for row in csv.DictReader(f)
                     if row["release"] == release}
    with (root / "2027-01-02-v2-address-sources.csv").open() as f:
        rows = list(csv.DictReader(f))
    counts = Counter()
    seen = set()
    for row in rows:
        assert row["release"] == release
        key = (row["country"], row["dataset"], row["license"])
        assert all(key) and key not in seen
        seen.add(key)
        assert int(row["input_rows"]) > 0
        counts[row["country"]] += int(row["input_rows"])
    assert len(seen) == 449
    assert counts == reference
