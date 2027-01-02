# Overture Geocoder v2 (prototype)

V2 lives on `main` alongside V1. Its [experimental API](../api/README.md)
runs on a separate Worker at `https://geocoder-v2.bradr.dev`. The prototype
deployment may lag this checkout.
See [division lookup and hard filters](../plans/2027-01-01-v2-division-filters.md) and the [costs and coexistence plan](../plans/2027-01-01-v2-coexistence.md).

## What it is

A geocoder built only from [Overture Maps](https://overturemaps.org/) data.
It supports four kinds of queries.

- **Autocomplete** suggests divisions, major roads and selected places as you type.
- **Search** finds places from text such as "herengracht 114 amsterdam",
  "rijksmuseum" or "main st stoneham ma".
- **Reverse** finds a nearby address, street, place or building.
- **ID lookup** returns an Overture ID's bounding box and, when available,
  a matching record.

The world profile covers places, streets, named buildings, addresses, divisions (countries
down to neighborhoods) and natural features, in one index. The index is a
set of flat files in object storage (Cloudflare R2). A Cloudflare Worker
answers a query with a handful of range reads of those files. There is no
database server.

## How v1 and v2 relate

| | v1 | v2 |
|---|---|---|
| State | production, at `geocoder.bradr.dev` | prototype at `geocoder-v2.bradr.dev` |
| Covers | division search and containment, all-theme ID locator | features listed above |
| Routes | `/search`, `/reverse`, `/id/:gers_id` | `/v2/autocomplete`, `/v2/search`, `/v2/reverse`, `/v2/id/:id` |
| Answer shape | its own JSON | GeoJSON with a `geocoding` block, close to what Pelias and Photon return |
| Storage | SQLite shards in R2 | flat index files in R2 |

V1 stays supported and unchanged. The optional V2 ID route reads V1's
public locator. Omit Worker variable `V1_ORIGIN` to disable that and the
comparison proxy. Locally use `--id-index ''` to disable all ID requests.
For a verified single-release pair, set `V1_ID_PIN` to
`<V2 prefix without trailing slash>@<V1 build version>` or use
`--id-version <V1 build version>` locally. Without a matching pin and explicit
current ID, expect a locator with null geometry. Leave the mixed V10 unpaired.

## Filtering a query

- Use `/v2/search?q=Cambridge&types=locality&bbox=-71.2,42.3,-71,42.5` for localities in the box. `types` selects division subtypes.
- Use `layer=street,poi` to select feature layers. Search also accepts `address`, `building`, `division` and `postcode`.
- Search and reverse both enforce `bbox=west,south,east,north` on returned points. Search `viewbox` still provides soft ranking. A returned division may have a separate feature bbox for zooming.
- Use `/v2/reverse?lat=42.292&lon=-71.036&layer=division` for the V1 administrative hierarchy at the original point. This uses the configured Worker `V1_ORIGIN` or the local CLI's optional `--division-origin`. Omit the origin for standalone point search and reverse.

## Releases

The checked-in Worker configuration serves the public API with diagnostics
off. For the research UI, comparison proxy and tuning routes, run
`wrangler dev --local --var PROTOTYPE_DIAGNOSTICS:1` from
`crates/geocoder-proto-worker` with a local index. The public Worker needs
both rate limiter bindings. See the [request limits](../api/README.md#request-limits).
The optional V1 calls for ID and division reverse have a five-second
deadline including the response body. An unavailable upstream returns 502.

The **V2 world release** workflow is manual. It defaults to building,
staging and verifying a candidate in `geocoder-v2-proto`. Activation and
rollback require the `v2-switch` environment reviewer. The Worker is pinned
to the verified `INDEX_PREFIX` while `FOLLOW_V2_RELEASE=0`. Changing the
release pointer only affects Workers deployed with following enabled.

The [second planet run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53124746993)
verified all 30 staged files on a fresh runner. Their hashes matched the
[first run](https://github.com/brad-richardson/overture-geocoder/actions/runs/53094621670).
Deployment of the V2 Worker is separate from V1 CI and release jobs.

## Earlier deployment and V10 benchmarks

Details, sample answers and limits are in
[`docs/plans/2026-12-24-v2-what-works-today.md`](../plans/2026-12-24-v2-what-works-today.md).

| Route | State |
|---|---|
| `/v2/forward?q=` | live on the prototype Worker, world index |
| `/v2/search?q=` | live on the prototype Worker, same search in the contract's shape |
| `/v2/reverse?lat=&lon=` | live on the prototype Worker |
| `/v2/id/:id` | live on the prototype Worker, for ids v1 knows |

Share of test queries whose first answer is right, on the world index, run
locally with the same search code as the Worker:

| Set | First answer right |
|---|---|
| Addresses | 0.968 |
| Addresses as people write them | 0.947 |
| Divisions | 0.967 |
| A feature in a named place | 0.950 |
| Places | 0.894 (0.974 in the first ten) |

The sets are in `benchmarks/`. They were made by this project, not by a
third party.

## Run it

For the box below, use Linux, Rust, Python 3.11 with `duckdb==2.0.1`,
GNU time and about 20 GB of disk. The build reads a public Overture
release. It needs network access for data and DuckDB extensions.

```bash
# 1. Build the tools and run the unit tests
cd crates
cargo build --release --locked -p geocoder-proto -p geocoder-local
cargo test --release --locked -p geocoder-proto -p geocoder-local
cd ..

# 2. Build an index of one box (here: the western Netherlands)
#    arguments: release, xmin ymin xmax ymax, work folder
THREADS=4 MEMORY=6GB scripts/proto_build_from_release.sh \
  2026-12-16.0 4.2 51.8 5.4 52.6 /path/to/work

# 3. Serve it
crates/target/release/geocoder-local --index /path/to/work/index \
  --listen 127.0.0.1:8790 --id-index ''

# 4. Ask
curl "http://127.0.0.1:8790/v2/search?q=herengracht+114+amsterdam&limit=1&autocomplete=false"
curl "http://127.0.0.1:8790/v2/reverse?lat=52.37608&lon=4.88855"
```

Overture keeps about two releases online. If `2026-12-16.0` is gone, use
the current release id.

## Test it

```bash
python scripts/proto_trial_checks.py http://127.0.0.1:8790   # named checks for the box above
python scripts/proto_route_smoke.py http://127.0.0.1:8790 --id-disabled
```

The same build and checks run on a standard GitHub runner in
`.github/workflows/v2-trial-build.yml` in about seven minutes.

## Local world trial

Use `requests` and the `zstd` CLI in addition to the regional prerequisites.
The full trial is expensive. Use a new directory under an existing parent,
substantially more disk than the box, and an available loopback port 8790.
Previous forward trials started with about 85 GiB free and ran for hours.
The world path uses the trial's fixed DuckDB limits and release binaries.
It does not upload or deploy.

```bash
SNAPPY_RECORDS=1 WITH_REVERSE=1 scripts/proto_build_from_release.sh \
  2026-12-16.0 --world /path/to/new-work
```

Without these switches the world path builds plain forward records only.
The box always includes reverse and accepts `SNAPPY_RECORDS=1`. The combined
trial covers addresses with both street and number. The separate
`addresses-all` trial covers partial points too. The opt-in
`integrated-reverse` profile of the world trial workflow runs the same
combined experiment with compression. Existing profiles retain their defaults.
The world checks write per-case read and rank diagnostics to
`forward-report.json` inside the work directory. Cases costing at least
100 reads also log their zero-based fixture position, rank and read
diagnostics so they can be investigated after the runner is discarded.

For cheaper checks, stream a built index through the codec without writing
a second copy or run the large-file reader fixture (requires the wasm32
target, Node and cached Cargo dependencies).

```bash
cargo run --manifest-path crates/Cargo.toml --release --locked -p geocoder-proto --example record_sizing -- /path/to/index
cargo test --manifest-path crates/Cargo.toml --locked -p geocoder-proto --test reverse_large -- --ignored
```

## Limits and known gaps

- **Prototype.** Routes, fields and ranking can change without notice.
- [World forward builds](../plans/2026-12-31-v2-integrated-forward.md)
  and [world address reverse builds](../plans/2026-12-31-v2-world-addresses.md)
  succeeded separately on standard runners. The combined build and upload passed.
  Pointer activation and rollback still need world validation.
- **Deploying needs your own Cloudflare account**, an R2 bucket and keys.
  Nothing in the repository holds keys.
- **Slow queries.** A query that finds little takes seconds on the live
  prototype (median 4.3 s, 95th percentile 8.3 s over 40 such queries).
  Common queries are much faster.
- Joined street names have a fallback that can add work on misses.
- **A street is one point**, so "nearest street" is nearest to that point,
  not to the road's line.
- **Address ids** mostly answer 404 today, because the addresses and the id
  index come from different Overture releases.
- **Reverse and id are live but only spot-checked there**, not measured on a set.
- **Data gaps are Overture's.** A place Overture does not have, v2 does not
  find.
- The Worker is 32-bit (wasm32). Some faults show only there, not in local
  runs.

## Data and licenses

The code is MIT (`LICENSE`). The data is not: see
[`DATA-LICENSES.md`](DATA-LICENSES.md) before you store or republish
answers.

## More

- Contract draft: `docs/plans/2026-12-24-v2-contract-draft.md`
- What v2 carries over from v1: `docs/plans/2026-12-24-v2-carries-v1-forward.md`
- Tie rules that make builds repeatable: `docs/plans/2026-12-24-v2-tie-rules.md`
- Read counts and live cost: `docs/plans/2026-12-24-v2-reads-of-queries-that-find-little.md`
