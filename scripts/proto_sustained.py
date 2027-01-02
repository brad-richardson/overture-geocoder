"""Paced, mixed V2 fixture requests. Manual only, no client retries."""

import argparse
from collections import Counter, defaultdict
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from datetime import datetime, timezone
from itertools import cycle
import json
from math import ceil
from pathlib import Path
import random
import re
import sys
import time
from urllib.parse import urlencode

from scripts.proto_monitor import check, fetch, valid_origin
from scripts.proto_service_baseline import ERRORS, fixtures, validate


def varied_fixtures():
    """One pass over different public inputs. Check shape, not relevance."""
    root = Path(__file__).resolve().parents[1] / "benchmarks"
    rng = random.Random(317)

    def cases(name):
        return json.loads((root / f"{name}.json").read_text())["cases"]

    places = cases("forward-eval-cases-v2")
    divisions = cases("division-eval-cases-v1")
    addresses = rng.sample(cases("address-eval-cases-v1"), 36)
    prefixes = sorted({c["query"] for c in places + divisions if c["query_style"].endswith("typeahead")})
    for prefix in rng.sample(prefixes, 180):
        yield "varied", "autocomplete", dict(q=prefix, limit=5), None
    text = rng.sample([c for c in places if c["query_style"] in ("name_locality", "unique_name")], 12)
    cities = rng.sample([c for c in divisions if c["query_style"] == "div_name_country"], 12)
    for triple in zip(addresses[:12], text, cities):
        for case in triple:
            yield "varied", "search", dict(q=case["query"], limit=10), None
    for case in addresses[12:]:
        yield "varied", "reverse", dict(lat=case["expected_lat"], lon=case["expected_lon"],
                                       layer="address", radius=0.5, limit=1), None


def workload(varied=False):
    pools = defaultdict(list)
    for item in (varied_fixtures() if varied else fixtures()):
        pools[item[1]].append(item)
    streams = {key: cycle(items) for key, items in pools.items()}
    # 120 calls/minute. The quotas are 240 autocomplete and 60 other.
    for _ in range(12 if varied else 30):
        for route in ("search", "reverse", "search", "reverse", "search"):
            for _ in range(3):
                yield next(streams["autocomplete"])
            yield next(streams[route])


def sample(origin, version, item, get):
    group, route, params, case = item
    start = time.monotonic()
    status = 0
    try:
        status, headers, body = get(f"{origin}/v2/{route}?" + urlencode(params))
        elapsed = round((time.monotonic() - start) * 1000)
        if status != 200:
            raise ValueError
        reads, empty = validate(version, group, route, case, headers, body)
        site = re.fullmatch(r"[a-fA-F0-9]+-([A-Z]{3})", headers.get("CF-Ray", ""))
        return route, status, elapsed, reads, empty, site[1] if site else "unknown"
    except ERRORS:
        return route, status, None, 0, False, "unknown"


def report(rows):
    successes, errors, sites = defaultdict(list), Counter(), Counter()
    for route, status, elapsed, reads, empty, site in rows:
        if elapsed is None:
            errors[route, status] += 1
        else:
            successes[route].append((elapsed, reads, empty))
            sites[site] += 1
    for route, samples in sorted(successes.items()):
        elapsed, reads, empty = zip(*samples)
        times = sorted(elapsed)
        print(route, f"ok={len(times)}", f"empty={sum(empty)}", f"logical_reads={sum(reads)}",
              *(f"p{p}_ms={times[ceil(len(times) * p / 100) - 1]}" for p in (50, 95, 99)),
              f"max_ms={times[-1]}")
    for (route, status), count in sorted(errors.items()):
        print(route, f"failed={count}", f"status={status}")
    print("sites", *(f"{site}={n}" for site, n in sorted(sites.items())))


def run(origin, get=fetch, pause=time.sleep, *, varied=False):
    if not valid_origin(origin):
        print("invalid_origin")
        return 1
    origin = origin.rstrip("/")
    try:
        status, headers, body = get(origin + "/health")
        if status != 200:
            raise ValueError
        version, _ = check("health", headers, body)
    except ERRORS:
        print("health_failed")
        return 1
    rows, pending = [], set()
    print("start", datetime.now(timezone.utc).isoformat(), flush=True)
    start = time.monotonic()
    failures = 0
    peak = 0
    with ThreadPoolExecutor(max_workers=4) as pool:
        for item in workload(varied):
            # Wait for a free slot instead of accumulating a queue or catching up.
            if len(pending) == 4:
                wait(pending, return_when=FIRST_COMPLETED)
            done = {future for future in pending if future.done()}
            pending -= done
            completed = [future.result() for future in done]
            rows.extend(completed)
            failures += sum(row[2] is None for row in completed)
            if failures >= 3 or any(row[1] == 429 for row in completed):
                break
            pending.add(pool.submit(sample, origin, version, item, get))
            peak = max(peak, len(pending))
            pause(0.5)
        rows.extend(f.result() for f in pending)
    print("end", datetime.now(timezone.utc).isoformat(), f"calls={len(rows)}",
          f"seconds={time.monotonic() - start:.2f}", f"peak_pending={peak}")
    report(rows)
    return int(any(row[2] is None for row in rows))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("origin")
    parser.add_argument("--varied", action="store_true", help="240 distinct calls instead of 600 repeats")
    args = parser.parse_args()
    sys.exit(run(args.origin, varied=args.varied))
