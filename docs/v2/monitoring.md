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

## Worker counters

The experimental Worker binds `V2_METRICS` to the `geocoder_v2` Analytics
Engine dataset. Keep observability and `PROTOTYPE_DIAGNOSTICS` disabled.
Remove the binding and redeploy to stop writes. The availability monitor
works independently.

The Worker attempts one timestamped point per response. Only fixed labels
and numeric counters enter the dataset. No query text or hashes, request
URLs, client headers, IDs, IPs, coordinates or exception details are sent.
The rate limiters still use the client IP separately. These counters
can identify slow classes of requests and capacity problems. They cannot
tell you which exact search failed or whether a result was correct.
Use public fixtures or a volunteered example for reproductions.

| Column | Meaning |
| --- | --- |
| `index1`, `blob1` | `health`, `autocomplete` (includes legacy suggestions), `search`, `reverse`, `division_reverse` (delegated), `id` or `other` |
| `blob2` | Outcome (`strict`, `one_typo`, `ignored_locality`, `hit`, `empty`, `busy`, `timeout`, `cancelled`, `limited`, `error`, `other`) |
| `blob3` | First layer (address, street, division, poi, building, postcode, other) or blank |
| `blob4` | Search text class (`text` or `number` if any numeric character occurs, with `_spatial` for bbox, proximity or viewbox) or blank |
| `blob5` | `custom` for the V2 hostname or `workers_dev` for workers.dev including version previews |
| `double1` | HTTP status, including throttling and errors |
| `double2` | Worker elapsed milliseconds through response preparation |
| `double3` | Isolate Wasm linear memory in whole MiB, a high-water mark excluding JS memory |
| `double4` | Logical range reads, including cache hits |
| `double5` | R2 range GET attempts after caching and merging, including duplicates and failures |
| `double6` | Other R2 operations including table GETs, HEADs, retries and release pointer reads |
| `double7` | In-memory range hits |
| `double8` | Edge-cache range hits |
| `double9` | Feature count, zero for an empty collection and −1 without a collection |
| `double10` | Active submitted searches on this isolate at admission, including this search, or at arrival for other requests |
| `double11` | Milliseconds waiting for full search tables including failed waits, zero for warm or unrelated requests |

Use the [Analytics Engine SQL API](../../crates/geocoder-worker/README.md#telemetry)
with the V2 dataset. Group by status to separate 429s and 5xx errors from
successful requests. Weight by the sample interval when estimating totals.

```sql
SELECT blob1 AS endpoint, double1 AS status, blob2 AS outcome,
       SUM(_sample_interval) AS requests,
       SUM(_sample_interval * double2) / SUM(_sample_interval) AS mean_ms,
       quantileExactWeighted(0.95)(double2, _sample_interval) AS p95_ms,
       MAX(double10) AS active, MAX(double3) AS observed_peak_mib,
       SUM(_sample_interval * double4) AS logical_reads,
       SUM(_sample_interval * double5) AS r2_ranges,
       SUM(_sample_interval * double6) AS r2_other,
       SUM(_sample_interval * double8) AS edge_hits
FROM geocoder_v2
WHERE timestamp > NOW() - INTERVAL '1' DAY AND blob5 = 'custom'
GROUP BY endpoint, status, outcome
ORDER BY requests DESC
```

For slow searches, group by `blob4` and compare `double11` with elapsed
time. Inspect R2 reads alongside cache hits. For rising empty rates or
unexpected streets in numeric searches, group by `blob3` and replay the
address fixtures. Check `busy` against concurrent search counts and
`timeout` against R2 latency before adjusting limits. Low traffic can
make a single request dominate p95. Allow for ingestion delay. This query
is for investigation and does not page anyone.

Use these counters for trends. A cold table load counts against the request
that starts it. Shared waiters can see latency without corresponding reads.
Calls made after response preparation and upstream V1 operations fall
outside the counters. Runtime termination can prevent a point entirely.
Check platform errors for those failures and bucket metrics for billing.
