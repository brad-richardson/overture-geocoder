# Monitoring the V2 prototype

## Check the live API

The [V2 endpoint monitor](../../.github/workflows/v2-monitor.yml) runs at
00:37, 06:37, 12:37 and 18:37 UTC and on manual dispatch. It makes four
ordinary requests to the separate V2 Worker per run. It needs no cloud
credentials, index download, build or deployment. Forks opt in by setting
the repository variable `V2_MONITOR_ORIGIN` to their own HTTPS origin.

Run the same check with Python 3 against a world index.

```sh
python3 scripts/proto_monitor.py https://geocoder-v2.bradr.dev
```

| Route | What must work |
| --- | --- |
| `/health` | Healthy with an index prefix |
| `/v2/autocomplete` | Rotterdam as a Dutch division in suggestion mode with one logical read |
| `/v2/search` | Keizersgracht 109 in the Netherlands as an address in submitted search mode |
| `/v2/reverse` | An Amsterdam address within 100 m of a fixed point |

The script checks for a consistent index across health, HTTP headers and
GeoJSON. It attempts each route once, with a 25-second socket timeout, no
redirects and a 128 KiB response limit. The job has a four-minute limit.
It reports client elapsed milliseconds, status and logical reads and exits
nonzero on failures. It omits URLs, response text and exception details.

Check failed runs in Actions. A `generation_mismatch` during an index change
can be transient. Rerun after the release pointer has settled. For an
`invalid_response`, check the fixed example against the active release before
changing the expectation. Compare recurring HTTP errors with the Worker
error counts. A 429 means the request hit the rate limit. These fixed
examples can warm caches and cannot establish global latency percentiles.

## Optional Worker counters

By default the prototype writes no Analytics Engine points. To opt in,
uncomment the three `analytics_engine_datasets` lines in the
[V2 Worker configuration](../../crates/geocoder-proto-worker/wrangler.toml)
for binding `V2_METRICS` and dataset `geocoder_v2`, then deploy the V2
Worker through the usual separate process. Leave observability and
`PROTOTYPE_DIAGNOSTICS` disabled. Removing the binding and redeploying stops
writes. The scheduled checks work either way.

The Worker attempts one point per response including errors. The only text
is a fixed endpoint label. No query, URL, ID, coordinates, IP, client
headers or exception details enter the dataset.

| Column | Meaning |
| --- | --- |
| `index1`, `blob1` | `health`, `autocomplete` (includes legacy suggestions), `search`, `reverse`, `division_reverse` (delegated), `id` or `other` |
| `double1` | HTTP status, including throttling and errors |
| `double2` | Worker elapsed milliseconds through response preparation |
| `double3` | Isolate Wasm linear memory in whole MiB, a high-water mark excluding JS memory |
| `double4` | Logical range reads, including cache hits |
| `double5` | R2 range GET attempts after caching and merging, including duplicates and failures |
| `double6` | Other R2 operations including table GETs, HEADs, retries and release pointer reads |
| `double7` | In-memory range hits |
| `double8` | Edge-cache range hits |

Use the [Analytics Engine SQL API](../../crates/geocoder-worker/README.md#telemetry)
with the V2 dataset. Group by status to separate 429s and 5xx errors from
successful requests. Weight by the sample interval when estimating totals.

```sql
SELECT blob1 AS endpoint, double1 AS status,
       SUM(_sample_interval) AS requests,
       SUM(_sample_interval * double2) / SUM(_sample_interval) AS mean_ms,
       MAX(double3) AS observed_peak_mib,
       SUM(_sample_interval * double4) AS logical_reads,
       SUM(_sample_interval * double5) AS r2_ranges,
       SUM(_sample_interval * double6) AS r2_other
FROM geocoder_v2
WHERE timestamp > NOW() - INTERVAL '1' DAY
GROUP BY endpoint, status
ORDER BY requests DESC
```

Use these counters for trends. A cold table load counts against the request
that starts it. Shared waiters can see latency without corresponding reads.
Calls made after response preparation and upstream V1 operations fall
outside the counters. Runtime termination can prevent a point entirely.
Check platform errors for those failures and bucket metrics for billing.
