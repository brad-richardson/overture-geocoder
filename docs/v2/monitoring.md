# Monitoring the V2 prototype

## Read the dashboard

Open the latest [V2 endpoint monitor run](https://github.com/brad-richardson/overture-geocoder/actions/workflows/v2-monitor.yml)
and read its job summaries. The workflow runs at 00:37, 06:37, 12:37 and
18:37 UTC and on manual dispatch. The dashboard shows the last 24 complete
UTC hours and the partial current hour for the custom hostname. Hours
without data have no row. Counts are sampling-weighted estimates except
for Points, which counts observations. Busy and Timeout are included in
5xx. R2 ops include metadata and range attempts, including retries.
The Wasm high-water mark excludes JS. Compare with platform errors and
bucket usage before making capacity or billing decisions.

A threshold breach fails the dashboard job and puts the reason above
the table. Delivery depends on GitHub Actions notification preferences.
There is no separate paging service. A failed public probe or required
fixture fails the independent monitor job on that run. Both summaries
are visible to repository readers. They contain fixed labels and numbers.

For a traffic alert, the same route must exceed the same threshold in
two consecutive complete hours within the last eight complete hours.
The overlap catches problems spanning scheduled runs. An ongoing problem
can fail successive runs. These starting thresholds are investigation
triggers. Tune them after collecting representative traffic.

| Signal | Trigger in each hour |
| --- | --- |
| Successful response p95 | At least 1.5 s for autocomplete, 10 s for search, 1 s for health or 5 s otherwise. Requires 20 observed successes. |
| 5xx including busy and timeout | At least 5% of estimated requests with at least three observed failures and 20 observed requests |
| Mean R2 operations | At least 5 for autocomplete, 100 for search or 30 for reverse. Requires 20 observed requests. |
| R2 volume | At least 100,000 operations for one route |
| Wasm memory | At least 110 MiB |

A failed SQL query or no telemetry in the current and previous twelve
UTC hours also fails the dashboard. Check the most recent public probes
and binding before assuming an outage. Low traffic can mask load issues.
Queries are read-only and aggregate in Analytics Engine. Only the dashboard
step on the original repository's main branch uses its existing
`CLOUDFLARE_ACCOUNT_ID` and `CLOUDFLARE_API_TOKEN`. To run locally with
Analytics Engine read access, use `python3 -m scripts.proto_dashboard`.

## Check the live API

The public job makes four availability probes followed by thirteen requests
for [world regressions](../../scripts/proto_regressions.py). It needs no
cloud credentials, index download, build or deployment. Forks opt in by
setting the repository variable `V2_MONITOR_ORIGIN` to their own HTTPS
origin. The dashboard stays disabled on forks.

Run the same check with Python 3 against a world index.

```sh
python3 scripts/proto_monitor.py https://geocoder-v2.bradr.dev
python3 -m scripts.proto_regressions https://geocoder-v2.bradr.dev
```

| Route | What must work |
| --- | --- |
| `/health` | Healthy with an index prefix |
| `/v2/autocomplete` | Rotterdam as a Dutch division in suggestion mode with one logical read |
| `/v2/search` | Keizersgracht 109 in the Netherlands as an address in submitted search mode |
| `/v2/reverse` | An Amsterdam address within 100 m of a fixed point |

The script checks for a consistent index across health, HTTP headers and
GeoJSON. It attempts each route once, with a 25-second socket timeout, no
redirects and a 128 KiB response limit. The combined job has a nine-minute limit.
It reports client elapsed milliseconds, status and logical reads and exits
nonzero on failures. It omits URLs, response text and exception details.

World verification replays the same twelve cases on the downloaded candidate
before writing its verification receipt. Eleven checks require the expected
first result or empty collection. They cover an accented prefix, Japanese
text, a locality, a street, US and Taiwan numbers, a bounded POI and a
hard exclusion. Positive cases check location as well as layer and text.
The [landmark checks](../plans/2027-01-02-v2-landmarks.md) require the
Opera House and Tour Eiffel POIs at their sites and the unfiltered English
tower query to find the building. English POI-only relevance remains
advisory, marked `known_miss`. HTTP and contract failures still fail the run.
These examples supplement the [1,690-case build comparison](../plans/2027-01-02-v2-quality.md).

Check failed runs in Actions. A `generation_mismatch` during an index change
can be transient. Rerun after the release pointer has settled. For an
`invalid_response`, check the fixed example against the active release before
changing the expectation. Compare recurring HTTP errors with the Worker
error counts. A 429 means the request hit the rate limit. These fixed
examples can warm caches and cannot establish global latency percentiles.

## Measure first and repeat passes

Select **Run workflow** on the V2 endpoint monitor and enable **baseline**,
or run the same script from another network.

```sh
python3 -m scripts.proto_service_baseline https://geocoder-v2.bradr.dev
```

This optional step runs before the usual checks on manual dispatch only.
After health it makes two serial passes of 22 fixed public fixtures each,
with no retries. Each fetch opens a connection. Times include network
setup. Existing caches can be warm on the first pass, and repeats can hit
different isolates. Compare like sites and index versions. Only the
three-letter edge site codes are retained from CF-Ray.

Each group reports successful requests, empty responses, median and
maximum client milliseconds and total logical reads. **Hard** tracks two
historically expensive misses. They may gain results after an update.
**Control** must still return the correct Brazilian house first. Check
the [initial comparison](../plans/2027-01-02-v2-search-baseline.md)
before tightening budgets. Failed requests are reported separately,
fail the job and never improve the reported latency. A 429 stops the run.
Use the dashboard for R2 attempts, memory and traffic percentiles.

## Measure mixed traffic

Run either profile manually against your V2 deployment. Keep the time
windows separate from each other and from other probes. Use the same
Worker revision and index for comparisons and record the three-letter
edge sites and UTC times. List the current pins separately because the
probe deliberately omits raw response values.

```sh
python3 -m scripts.proto_sustained https://geocoder-v2.bradr.dev
python3 -m scripts.proto_sustained https://geocoder-v2.bradr.dev --varied
```

Both profiles send a health check then up to two requests per second,
with 75% autocomplete, 15% submitted search and 10% address reverse.
Each request opens a fresh connection. The client allows four in flight
and slows down when full. It stops scheduling after observing a 429 or
three failures and drains outstanding requests. It never retries.

- Default cycles through the baseline fixtures for 600 calls in about
  five minutes. It validates the same control results.
- `--varied` makes 240 distinct calls in about two minutes using seed
  317 and the repository's public address, division and POI fixtures.
  It samples 180 prefixes, 12 each of address, division and place queries,
  and 24 other address points. It checks the envelope and counts empty
  responses. This is a timing test. Use the world comparison for relevance.

Times use nearest-rank percentiles over successful validated calls only.
Failures are reported separately and set a nonzero exit status. A failed
status 200 means a validation failure. The pending count includes network
time and differs from simultaneous submitted searches on an isolate.
Use the [January measurements](../plans/2027-01-02-v2-traffic.md) and
Worker counters below to compare warmth, storage operations and memory.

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
| `blob4` | Search text class (`text` or `number` if any numeric character occurs, with `_spatial` for bbox, proximity, lat/lon or viewbox) or blank |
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
