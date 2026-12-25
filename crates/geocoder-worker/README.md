# geocoder-worker

Cloudflare Worker for Overture geocoding using R2-stored SQLite shards.

SQLite WASM queries use rusqlite 0.38+, which natively supports
`wasm32-unknown-unknown`. See the repository root `README.md` for the full
public API reference and `SPEC.md` for architecture details.

## Features

- Production routing (`/search`, `/reverse`, `/id/:gers_id`, `/health`, `/`),
  with HEAD request support on all endpoints
- `/v2` paths return 404 before rate limiting or any R2 read (the paused v2
  implementation was removed; it is preserved at tag `v2-paused-2026-09`)
- STAC catalog loading from R2 with version fallback
- Forward shard selection: HEAD + location shards (coordinates or
  CF-IPCountry/CF-Region-Code headers; none of the headers with
  `ip_location=false`)
- Reverse geocoding: coordinate-routed country shards (bbox containment)
  with IP-country and HEAD fallbacks
- GERS ID lookup via range reads against UUID-prefix-sharded parquet
- Edge caching (Cache API): catalog/collection JSON, SQLite shards,
  parquet footers and row groups (id-index TTL bounded for patch runs)
- In-isolate memo caches for opened shards and small JSON
- Rate limiting (60 req/min per IP) and privacy-safe request timing
  (`Server-Timing`; fixed endpoint-class messages are live-tail only because
  persistent Workers Logs are disabled in production)
- Privacy-preserving telemetry (Workers Analytics Engine, dataset
  `geocoder_requests`): one data point per request with fixed labels and
  cache/R2 counters only. See [Telemetry](#telemetry)

## Development

```bash
# Check native compilation
cargo check -p geocoder-worker

# Build for WASM (requires wasm32 target)
rustup target add wasm32-unknown-unknown
cargo build -p geocoder-worker --target wasm32-unknown-unknown

# Run with wrangler (builds and serves locally)
cd crates/geocoder-worker
npx wrangler dev

# Deploy
npx wrangler deploy
```

## Prerequisites

1. R2 bucket named `geocoder-shards`
2. Shards built and uploaded by the `Rebuild R2 Shards` workflow
   (`scripts/build_shards.py` + `scripts/build_id_index.py`)
3. STAC catalog at `catalog.json` in the bucket root

## API

See the root `README.md` for the authoritative endpoint reference.
Summary:

- `GET /search?q=<text>&limit=<n>&autocomplete=<bool>&format=json|geojson`
  — forward geocode; optional `lat`/`lon` override the IP-derived location
  bias; `ip_location=false` searches without the IP-derived location
- `GET /reverse?lat=<f>&lon=<f>&format=json|geojson` — reverse geocode
  (bbox-based containment over countries, regions, counties, and populated
  localities)
- `GET /id/:gers_id` — resolve a GERS ID to its bounding box
- `GET /health` — verifies the catalog loads and a version exists

`docs/api-v2.md` documents the paused v2 contract. Those routes return 404;
the implementation lives at tag `v2-paused-2026-09`.

## Telemetry

Each request writes one Analytics Engine data point (`src/telemetry.rs` holds
the column layout). It contains the endpoint class, method class, a client
class derived from the `User-Agent` (`browser`, `script`, `bot`, `monitor`,
`other`, `none`), country, Cloudflare location, network ASN, HTTP status,
total time, and counts/bytes of shard deserializes, edge-cache hits, and R2
reads. It never contains query text, coordinates, GERS IDs, paths, IP
addresses, or raw user agents. With `ip_location=false`, country, Cloudflare
location, and ASN are left out (`XX`, `unknown`, `0`). Preview/smoke Workers have no binding and write
nothing.

The Workers clock only advances on I/O, so CPU per phase cannot be timed
in-process; shard deserialize counts and bytes are the CPU proxy.

Query it with the Analytics Engine SQL API (token needs Account Analytics
read):

```bash
curl -sS "https://api.cloudflare.com/client/v4/accounts/$CLOUDFLARE_ACCOUNT_ID/analytics_engine/sql" \
  -H "Authorization: Bearer $CLOUDFLARE_API_TOKEN" \
  --data "SELECT blob1 AS endpoint, blob3 AS client,
            SUM(_sample_interval) AS requests,
            SUM(_sample_interval * double2) / SUM(_sample_interval) AS mean_ms,
            SUM(_sample_interval * double4) AS shard_deserializes,
            SUM(_sample_interval * double5) AS deserialized_bytes,
            SUM(_sample_interval * double8) AS r2_reads
          FROM geocoder_requests
          WHERE timestamp > NOW() - INTERVAL '1' DAY
          GROUP BY endpoint, client ORDER BY requests DESC"
```

## Architecture

The worker:
1. Fetches the STAC catalog from R2 to discover available versions/shards
2. Selects HEAD (global prominent places) + location shards
3. Fetches SQLite databases from R2 (edge- and isolate-cached)
4. Opens each database in-memory using rusqlite
5. Executes FTS5 queries against each shard
6. Merges, deduplicates, and ranks (match quality + static importance +
   BM25 tiebreak, with location bias)
7. Returns results as JSON or GeoJSON
