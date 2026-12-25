# Overture Geocoder

An administrative gazetteer and experimental forward/reverse geocoder built on [Overture Maps](https://overturemaps.org/) data, powered by **Rust**, **Cloudflare Workers**, and **R2**. Production coverage is divisions-first. The supported production API is `/search`, `/reverse`, and `/id/:gers_id`. Development and publication of the unified Places/address v2 API is paused; its contract is documented in `docs/api-v2.md` and its implementation is preserved at git tag `v2-paused-2026-09`; production `/v2` paths return 404.

## Features

- **Global Coverage**: 450K+ cities, neighborhoods, and administrative areas worldwide.
- **Serverless Architecture**: Runs entirely on Cloudflare Workers with zero persistent server management.
- **Cost-Effective**: Uses SQLite shards stored in R2 to bypass database storage limits and minimize costs.
- **Fast Search**: Full-Text Search (FTS5) with prefix matching for autocomplete.
- **Reverse Geocoding**: Routes from requested coordinates when one country bbox is unambiguous, then performs bbox-based hierarchical lookup over countries, regions, counties, and populated localities. Ambiguous country bboxes conservatively fall back to the global reverse shard; IP location never decides a geometric ambiguity. Results remain bbox-confidence estimates, with exact polygon containment left as future work.
- **GERS ID Lookup**: Resolve any Overture GERS ID to its bounding box via UUID-prefix-sharded parquet index.
- **Zero Egress**: Client-side libraries can fetch full geometry directly from Overture's S3 buckets.

## API

Base URL: `https://geocoder.bradr.dev`

The supported production endpoints are documented below. The paused unified
`/v2/forward`, `/v2/reverse`, and `/v2/ids/:id` contract remains preserved in
[docs/api-v2.md](docs/api-v2.md), but those routes are not currently served.
There is no batch endpoint.

### Forward Geocoding (Search)

Forward shards include countries, regions, counties, local-admin divisions,
and localities. Counties and local-admin divisions are kept in their
country/region shards rather than the globally loaded `HEAD` shard.

**Endpoint:** `GET /search`

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `q` | string | required | Search query (e.g., "Boston", "New York") |
| `limit` | int | 10 | Max results to return (1-40) |
| `autocomplete` | bool | true | Enable prefix matching for the last token |
| `lat`, `lon` | float | none | Prefer results near this point (both needed); replaces the coordinates of the caller's IP address |
| `ip_location` | bool | true | Use the approximate location of the caller's IP address to rank results and pick shards |
| `format` | string | json | Response format: `json` or `geojson` |
| `debug` | bool | false | Include debug info (shards loaded, user location) |

**Example:**
```bash
curl "https://geocoder.bradr.dev/search?q=boston&limit=1"
```

**Response:**
```json
{
  "results": [
    {
      "gers_id": "...",
      "name": "Boston",
      "type": "locality",
      "lat": 42.3601,
      "lon": -71.0589,
      "bbox": [ ... ],
      "importance": 0.85,
      "country": "US",
      "region": "US-MA"
    }
  ]
}
```

**Searching without the caller's location:** with `ip_location=false` the
location Cloudflare derives from the IP address (country, region, coordinates)
is not read for the search: not for ranking, not for the choice of shards, and
not in the `debug` output. The answer is then the same from everywhere. `lat`
and `lon` still count, because the caller sent them. The IP address itself is
still used for the rate limit, and request telemetry still stores the country,
network number, and Cloudflare location, without the query or the IP address
(see [Telemetry](crates/geocoder-worker/README.md#telemetry)).

### Reverse Geocoding

**Endpoint:** `GET /reverse`

| Parameter | Type | Default | Description |
|-----------|------|---------|-------------|
| `lat` | float | required | Latitude (-90 to 90); used for reverse lookup and country-shard routing |
| `lon` | float | required | Longitude (-180 to 180) |
| `format` | string | json | Response format: `json` or `geojson` |
| `debug` | bool | false | For JSON responses, include bounded country-routing diagnostics |

**Example:**
```bash
curl "https://geocoder.bradr.dev/reverse?lat=42.3601&lon=-71.0589"
```

With `debug=true`, `debug.country_routing` reports the bbox decision, final
country-shard/global-fallback outcome, candidate count, at most eight sorted
candidate shard IDs, and the selected country when one was selected. Requested
coordinates own this decision; the caller's IP country is not a substitute for
missing or ambiguous geometric evidence.

### GERS ID Lookup

**Endpoint:** `GET /id/:gers_id`

Resolves any indexed Overture ID to its bounding box. Format-v3 indexes also
return a release-pinned locator for the source GeoParquet file.

**Example:**
```bash
curl "https://geocoder.bradr.dev/id/08b2a100-d664-7fff-0200-a44bcea04b76"
```

**Response:**
```json
{
  "id": "08b2a100-d664-7fff-0200-a44bcea04b76",
  "bbox": {
    "xmin": -71.06,
    "ymin": 42.35,
    "xmax": -71.05,
    "ymax": 42.36
  },
  "feature_type": "place",
  "theme": "places",
  "filename": "part-00001-example-c000.zstd.parquet",
  "last_seen_release": "2026-06-17.0",
  "registry_member": true,
  "exists_in_current_release": true,
  "overture_path": "release/2026-06-17.0/theme=places/type=place/part-00001-example-c000.zstd.parquet"
}
```

The locator fields are additive. Earlier format-v1 shards continue returning
only `id` and `bbox`. Format v3 stores compact source-file and historical-
release IDs in each shard and expands them through one content-addressed
dictionary per shard set. A registry record with no current `path` returns
null type/filename/path fields and `exists_in_current_release: false`.

## Architecture

This project uses a **sharded architecture** to handle global datasets within the constraints of serverless edge computing.

1.  **Data Ingestion**: DuckDB extracts division data from Overture Maps' S3 buckets (Parquet format).
2.  **Shard Generation**:
    *   `scripts/build_shards.py` partitions divisions by country/region into optimized **SQLite databases** with FTS5 indexes.
    *   `scripts/build_id_index.py` builds a **UUID-prefix-sharded parquet index** mapping every GERS ID to its bounding box and optional source-file locator. Streams from Overture's registry and release themes via DuckDB, stages partitioned parquet to R2, then merges into sorted uncompressed shards.
3.  **Storage**: All shards are uploaded to **Cloudflare R2** (`geocoder-shards` bucket), versioned by date.
4.  **Runtime**: The **Rust Worker** (`crates/geocoder-worker`) dynamically fetches shards from R2, caches at the edge via the Cache API, and queries them for each request.

```mermaid
graph LR
    User[Client] --> Worker[Rust Worker]
    Worker --> Cache[Edge Cache]
    Cache --> R2[R2 Bucket]
    R2 --> SQLite[SQLite Shards]
    R2 --> Parquet[Parquet ID Index]
```

## Paused Places search experiment

The completed architecture spike selected a compact, range-readable spatial
binary plus a small packed global head for Places/POI search. The implementation
and evidence remain in the repository, but further processing and production
serving are paused pending a concrete downstream owner and migration plan. See the
[Places search spike decision](docs/places-search-spike.md) for the experiments,
measured tradeoffs, rejected designs, and next implementation gate.

On 2026-12-21 search work was reopened as an experiment with a different index
layout, on branch `v2/local-iteration`. It is not part of the production API.

## Performance

Measured 2026-06-12 against production from a single US-East client
(`scripts/benchmark_latency.py`, paced under the 60 req/min rate limit;
"cold" targets low-traffic shards likely absent from the edge cache,
"warm" repeats the same requests):

| endpoint | warm p50 | warm p95 | cold p50 |
|---|---|---|---|
| `/search` | 156ms | 4,822ms* | 274ms |
| `/reverse` | 36ms | 689ms | 192ms |
| `/id/{gers_id}` | 119ms | 5,749ms* | 465ms |

\* tail samples are first-touch loads of multi-MB shards on a fresh
isolate or evicted edge cache; warm-isolate requests typically answer
in 30-160ms. Run-to-run p50s vary roughly 2x with colo and cache state.

Result quality vs other open geocoders on the
[geocoder-tester](https://github.com/geocoders/geocoder-tester) global
city cases (`scripts/benchmark_geocoders.py`, 2026-06-11):

| | Overture | Nominatim | Photon |
|---|---|---|---|
| Top-1 name match | **80%** | 67% | 67% |
| p50 latency | 77ms | 65ms | 479ms |

Reproduce with:

```bash
python scripts/benchmark_latency.py --output run.json --compare benchmarks/2026-06-11-baseline.json
python scripts/benchmark_geocoders.py --limit 40 --warmup 1
```

## Development

### Prerequisites

*   Rust (latest stable)
*   Node.js & npm
*   Cloudflare Wrangler (`npm install -g wrangler`)
*   DuckDB + Python `duckdb` package (for data scripts)

### Running the tests

```bash
pytest tests/          # the whole pipeline suite, ~26s
```

Needs `pytest-xdist`. `pytest.ini` turns on `-n auto --dist worksteal`, which is
where the speed comes from — the suite is CPU-bound, so it went from 155s serial
to 26s on a 20-core box, and to ~45s at the 4-vCPU width of a hosted runner.

| Command | What it runs | Wall time |
| --- | --- | --- |
| `pytest tests/` | everything (**what CI runs**) | ~26s |
| `pytest tests/ -m "not slow"` | drops 11 multi-second tests | ~12s |
| `pytest tests/ -n0` | everything, serially | ~155s |

Use `-n0` when you want `--pdb`, live `-s` output, or an ordered failure log.

`-m "not slow"` is a **local triage shortcut, not a gate**. CI applies no `-m`
filter and always runs the entire suite, so nothing guarding a frozen contract,
evidence hash, spec pin or fail-closed gate can be skipped on a gating run. Do
not add a marker filter to CI.

The Rust side is `cd crates && cargo test`. It is ~96% compilation: 13s to build
from cold against 0.5s to execute.

### Build & Run Worker

```bash
cd crates/geocoder-worker
wrangler dev
```

### Generate Test Data

```bash
# Build US shards for local testing
./scripts/download_divisions.sh
python scripts/build_shards.py --countries US
```

### Deployment

Deploy the worker to Cloudflare:

```bash
cd crates/geocoder-worker
wrangler deploy
```

## GitHub Actions

### `Deploy Rust Worker`
Automatically deploys the worker to Cloudflare when CI passes on `main`.

### `Rebuild R2 Shards`
A scheduled workflow (monthly, 25th) that rebuilds all data from the latest Overture release. Runs two parallel jobs:

*   **Forward + Reverse shards**: Downloads divisions, builds SQLite shards, uploads to R2.
*   **ID Index**: Streams the Overture registry + release themes, builds UUID-prefix-sharded parquet, uploads to R2.

**Manual Trigger Inputs:**
*   `build_type`: `forward`, `reverse`, or `both`
*   `build_id_index`: Toggle ID index build (default: true)
*   `countries`: Comma-separated list (e.g., `US,CA`) to limit forward/reverse build
*   `confirm`: Type `REBUILD` to confirm

## License

MIT
