"""Summarize aggregate V2 telemetry for GitHub Actions. No third-party packages."""

import json
import os
import re
import sys
import urllib.error
import urllib.request
from collections import defaultdict
from datetime import datetime, timedelta, timezone
from http.client import HTTPException

from scripts.proto_monitor import NoRedirect

# Each group is a route and UTC hour. Weight counts and successful latency
# by sampling interval, but insist on enough actual observations for alerts.
SQL = """
SELECT blob1 AS endpoint, toStartOfHour(timestamp) AS hour,
 count() AS points, sum(_sample_interval) AS requests,
 sum(if(double1 = 200, 1, 0)) AS successes,
 quantileExactWeighted(0.95)(double2, if(double1 = 200, _sample_interval, 0)) AS p95,
 sum(if(double1 >= 500, 1, 0)) AS failures,
 sum(if(double1 >= 500, _sample_interval, 0)) AS errors,
 sum(if(double1 = 429, _sample_interval, 0)) AS limited,
 sum(if(blob2 = 'empty', _sample_interval, 0)) AS empty,
 sum(if(blob2 = 'busy', _sample_interval, 0)) AS busy,
 sum(if(blob2 = 'timeout', _sample_interval, 0)) AS timeouts,
 max(double3) AS peak, max(double10) AS active,
 sum(_sample_interval * (double5 + double6)) AS r2,
 sum(_sample_interval * double8) AS edge
FROM geocoder_v2
WHERE timestamp >= toStartOfHour(NOW()) - INTERVAL '24' HOUR AND blob5 = 'custom'
 AND blob1 IN ('autocomplete','search','reverse','division_reverse','id','health')
GROUP BY endpoint, hour ORDER BY hour DESC, endpoint FORMAT JSON
"""
LATENCY_MS = {"autocomplete": 1500, "search": 10000, "reverse": 5000,
              "id": 5000, "division_reverse": 5000, "health": 1000}
R2_PER_REQUEST = {"autocomplete": 5, "search": 100, "reverse": 30}
COLUMNS = ("points", "requests", "successes", "p95", "failures", "errors", "limited",
           "empty", "busy", "timeouts", "peak", "active", "r2", "edge")


def query():
    account = os.environ["CLOUDFLARE_ACCOUNT_ID"]
    token = os.environ["CLOUDFLARE_API_TOKEN"]
    if not re.fullmatch("[0-9a-fA-F]{32}", account) or not token:
        raise ValueError
    url = f"https://api.cloudflare.com/client/v4/accounts/{account}/analytics_engine/sql"
    request = urllib.request.Request(url, data=SQL.encode(), headers={"Authorization": "Bearer " + token})
    with urllib.request.build_opener(NoRedirect()).open(request, timeout=30) as response:
        return json.load(response)["data"]


def signals(endpoint, row):
    if row["successes"] >= 20 and row["p95"] >= LATENCY_MS[endpoint]:
        yield "slow p95"
    if row["points"] >= 20:
        if row["failures"] >= 3 and row["errors"] >= 0.05 * row["requests"]:
            yield "high 5xx rate"
        if endpoint in R2_PER_REQUEST and row["r2"] >= R2_PER_REQUEST[endpoint] * row["requests"]:
            yield "high R2 operations per request"
    if row["peak"] >= 110:
        yield "high Wasm memory"
    if row["r2"] >= 100_000:
        yield "high R2 volume"


def report(data, now):
    # Never reflect free-form response text or arbitrary dataset labels into Markdown.
    current = now.replace(minute=0, second=0, microsecond=0)
    hour = timedelta(hours=1)
    history = defaultdict(set)
    rows = []
    for item in data:
        endpoint = item["endpoint"]
        if endpoint not in LATENCY_MS:
            raise ValueError
        when = datetime.strptime(item["hour"], "%Y-%m-%d %H:%M:%S").replace(tzinfo=timezone.utc)
        row = {key: int(item[key]) for key in COLUMNS}
        if min(row.values()) < 0 or not row["requests"]:
            raise ValueError
        # Include an overlap across six-hour runs. The partial hour is display only.
        if current - 8 * hour <= when < current:
            for signal in signals(endpoint, row):
                history[endpoint, signal].add(when)
        rows.append((when, endpoint, row))

    alerts = [f"{endpoint} — {signal}" for (endpoint, signal), times in sorted(history.items())
              if any(t - hour in times for t in times)]
    if not any(current - 12 * hour <= t <= current for t, _, _ in rows):
        alerts.append("No recent V2 telemetry. Check the binding and scheduled probes.")
    print("## V2 traffic · UTC")
    print("Hourly estimates on the custom hostname. The current hour is partial. "
          "Points are observed samples. P95 covers HTTP 200 responses only.\n")
    if alerts:
        print("**Investigate**\n")
        for alert in alerts:
            print(f"- {alert}")
    else:
        print("No sustained threshold exceeded. Sparse traffic can hide regressions.")
    print("\n| Hour | Route | Points | Requests | p95 ms | 5xx | Busy | Timeout | 429 | Empty "
          "| R2 ops | Edge hits | Active max | Wasm MiB |")
    print("|---|---|" + "---:|" * 12)
    for when, endpoint, row in rows:
        p95 = str(row["p95"]) if row["successes"] else "—"
        counters = " | ".join(str(row[k]) for k in (
            "errors", "busy", "timeouts", "limited", "empty", "r2", "edge", "active", "peak"))
        print(f"| {when:%m-%d %H} | {endpoint} | {row['points']} | {row['requests']} | {p95} | {counters} |")
    return int(bool(alerts))


def main():
    try:
        return report(query(), datetime.now(timezone.utc))
    except urllib.error.HTTPError as error:
        print(f"V2 analytics unavailable (HTTP {error.code}). Check Analytics Engine read access.")
    except (OSError, HTTPException, LookupError, ValueError, TypeError, OverflowError, RecursionError):
        print("V2 analytics unavailable. Check the account, dataset and SQL response.")
    return 1


if __name__ == "__main__":
    sys.exit(main())
