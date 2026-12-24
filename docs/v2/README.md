# Overture Geocoder v2 (prototype)

Draft for review. Not published, no service promised.

## What it is

A geocoder built only from [Overture Maps](https://overturemaps.org/) data.
It answers three questions:

- **Search**: text to a place. "herengracht 114 amsterdam", "rijksmuseum",
  "main st stoneham ma".
- **Reverse**: a coordinate to the nearest address, street, place or
  building.
- **Id**: an Overture (GERS) id to its record.

It covers places, streets, named buildings, addresses, divisions (countries
down to neighborhoods) and natural features, in one index. The index is a
set of flat files in object storage (Cloudflare R2). A Cloudflare Worker
answers a query with a handful of range reads of those files. There is no
database server.

## How v1 and v2 relate

| | v1 | v2 |
|---|---|---|
| State | production, at `geocoder.bradr.dev` | prototype, on a draft branch |
| Covers | divisions only | everything listed above |
| Routes | `/search`, `/reverse`, `/id/:gers_id` | `/v2/search`, `/v2/reverse`, `/v2/id/:id` |
| Answer shape | its own JSON | GeoJSON with a `geocoding` block, close to what Pelias and Photon return |
| Storage | SQLite shards in R2 | flat index files in R2 |

v1 stays supported and unchanged. v2 reads v1's public `/id/` route for id
lookups and writes nothing of v1's. The top-level `README.md` describes v1.

## What works today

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

You need Rust, Python 3.11 with `duckdb==2.0.1`, and about 20 GB of disk.
No account and no key: the build reads Overture's public release.

```bash
# 1. Build the tools and run the unit tests
cd crates
cargo build --release --locked -p geocoder-proto -p geocoder-local
cargo test --release --locked -p geocoder-proto --lib
cd ..

# 2. Build an index of one box (here: the western Netherlands)
#    arguments: release, xmin ymin xmax ymax, work folder
THREADS=4 MEMORY=6GB scripts/proto_build_from_release.sh \
  2026-12-16.0 4.2 51.8 5.4 52.6 /path/to/work

# 3. Serve it
crates/target/release/geocoder-local --index /path/to/work/index \
  --listen 127.0.0.1:8790

# 4. Ask
curl "http://127.0.0.1:8790/v2/search?q=herengracht+114+amsterdam&limit=1"
curl "http://127.0.0.1:8790/v2/reverse?lat=52.37608&lon=4.88855"
```

Overture keeps about two releases online. If `2026-12-16.0` is gone, use
the current release id.

## Test it

```bash
python scripts/proto_trial_checks.py http://127.0.0.1:8790   # named checks for the box above
python scripts/proto_route_smoke.py http://127.0.0.1:8790    # every route, and the error answers
```

The same build and checks run on a standard GitHub runner in
`.github/workflows/v2-trial-build.yml` in about seven minutes.

## Limits and known gaps

- **Prototype.** Routes, fields and ranking can change without notice.
- **The world index has only been built on one private machine.** The box
  build above runs anywhere. A world build on hosted runners is planned
  (`docs/plans/2026-12-24-v2-monthly-workflow.md`) and has not run. The same workflow has run once for the trial box.
- **Deploying needs your own Cloudflare account**, an R2 bucket and keys.
  Nothing in the repository holds keys.
- **Slow queries.** A query that finds little takes seconds on the live
  prototype (median 4.3 s, 95th percentile 8.3 s over 40 such queries).
  Common queries are much faster.
- **Joined street names** ("Berlinerstraße" for "Berliner Straße") are not
  found. Split names ("anne frank huis") mostly are.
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
