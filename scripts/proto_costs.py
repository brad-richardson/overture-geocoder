"""Offline V2 budget scenarios. See docs/v2/costs.md for sources and assumptions."""

import argparse
import math
from typing import NamedTuple

MILLION = 1_000_000
# USD per million operations, requests or CPU milliseconds.
CLASS_A, CLASS_B = 4.50, 0.36
REQUESTS, CPU = 0.30, 0.02
# December world manifest and estimated staging/verification operations.
INDEX_GB = 64_487_214_815 / 1e9
WRITES, READS = 7_739, 7_800


class Load(NamedTuple):
    ops: float
    cpu_ms: float

    def per_thousand(self):
        return (REQUESTS + CLASS_B * self.ops + CPU * self.cpu_ms) / 1000


# Weighted R2 attempts per request for the 24 hours ending Jan 2 14:48 UTC.
# CPU figures are assumptions. The telemetry has elapsed time only.
AUTOCOMPLETE = Load(103 / 129, 5)
SEARCH = Load(9552 / 420, 50)
REVERSE = Load(268 / 88, 20)


def blend(autocomplete=AUTOCOMPLETE, search=SEARCH, reverse=REVERSE):
    return Load(*(0.75 * a + 0.15 * s + 0.10 * r for a, s, r in zip(autocomplete, search, reverse)))


def monthly(daily, load, *, copy_days=60, storage_rate=0.0185, builds=1, included=True):
    """30 days in USD. Round R2 totals by class once for the whole month."""
    requests = daily * 30
    reads = requests * load.ops + builds * READS
    return {
        "plan": 5 if included else 0,
        "requests": REQUESTS * max(0, requests / MILLION - (10 if included else 0)),
        "cpu": CPU * max(0, requests * load.cpu_ms / MILLION - (30 if included else 0)),
        "storage": storage_rate * max(0, math.ceil(INDEX_GB * copy_days / 30) - (10 if included else 0)),
        "writes": CLASS_A * max(0, math.ceil(builds * WRITES / MILLION) - (1 if included else 0)),
        "reads": CLASS_B * max(0, math.ceil(reads / MILLION) - (10 if included else 0)),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--daily", type=int, nargs="+", default=[10_000, 100_000, 1_000_000])
    parser.add_argument("--copy-days", type=int, default=60, help="sum of daily peak generations over 30 days")
    parser.add_argument("--storage-rate", type=float, default=0.0185, help="USD per GB-month")
    parser.add_argument("--builds", type=int, default=1, help="stage and verify cycles, set copy-days separately")
    parser.add_argument("--ops", type=float, help="custom mean R2 attempts per request")
    parser.add_argument("--cpu-ms", type=float, help="custom mean CPU ms per request")
    args = parser.parse_args()
    loads = {
        "autocomplete": AUTOCOMPLETE, "search": SEARCH, "reverse": REVERSE,
        "blend": blend(),
        "search-heavy": Load((103 + 9552 + 268) / 637, (129 * 5 + 420 * 50 + 88 * 20) / 637),
        "stress": blend(Load(3, 5), Load(169, 200), Load(9, 20)),
    }
    if args.ops is not None or args.cpu_ms is not None:
        loads = {"custom": Load(blend().ops if args.ops is None else args.ops,
                                blend().cpu_ms if args.cpu_ms is None else args.cpu_ms)}
    for value in [*args.daily, args.copy_days, args.storage_rate, args.builds, *loads.get("custom", ())]:
        if value < 0 or not math.isfinite(value):
            parser.error("expected finite nonnegative values")

    print("USD for 30 days. Dedicated includes $5 and full allowances. Shared assumes allowances spent.")
    print("scenario       ops/req CPU_ms/req $/1k traffic     req/day  dedicated     shared")
    for name, load in loads.items():
        for daily in args.daily:
            costs = [sum(monthly(daily, load, copy_days=args.copy_days, storage_rate=args.storage_rate,
                                 builds=args.builds, included=flag).values()) for flag in (True, False)]
            print(f"{name:14} {load.ops:7.2f} {load.cpu_ms:10.2f} {load.per_thousand():12.5f} "
                  f"{daily:11,} {costs[0]:10.2f} {costs[1]:10.2f}")


if __name__ == "__main__":
    main()
