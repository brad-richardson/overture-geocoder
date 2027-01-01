# Overture Geocoder - Project Guide

Things that are not derivable from the source. Everything else (layout, build
commands, CI gates, commit style) can be read from the repo.

## 1. Production is v1; v2 is an experiment again

Production is the v1 divisions geocoder: `/search`, `/reverse`, and
`/id/:gers_id`. `/v2/*` returns 404. Forward search covers divisions only, so
empty results for POIs or street addresses are expected, not a regression.

Places/address v2 was paused on 2026-09-02 and reopened by the owner on
2026-12-21 as an experiment with a different index layout (see section 3). The
experiment must not put v1 at risk: it runs on its own Worker and its own R2
bucket, and nothing it does may change, overwrite, or delete what v1 reads.

Work in this order:

1. Anything that breaks production or the monthly v1 release.
2. Changes that cut maintenance or running cost.
3. v2 experiment work, on its own Worker and bucket.
4. Everything else is recorded and deferred.

## 2. How a v1 release happens

- `rebuild-r2-shards.yml` runs on the 25th of each month. It picks the latest
  Overture release from STAC, builds the forward/reverse shards and the GERS ID
  index (~1h45m, mostly the ID index), verifies, and promotes `catalog.json`.
  A scheduled run with no new Overture release since the serving build skips.
- `retain-one-v1-copy.yml` runs daily. After `catalog.json` has been unchanged
  for seven full days it prunes the predecessor generation, so R2 holds one
  production copy.
- `cold-start-smoke.yml` runs weekly. `/health` reports the build `version` and
  the `overture_release` it came from.

Version strings (`YYYY-MM-DD.N`) are build dates, not Overture release ids.

## 3. v2: the paused design and the reopened experiment

**The reopened experiment (2026-12-21).** The experimental crates on `main` are
`geocoder-proto` (index builder and search) and `geocoder-proto-worker` (a
Worker named `geocoder-v2-proto` reading bucket `geocoder-v2-proto`). It keeps
every posting in range-readable files instead of a precomputed head, and covers
places, streets, named buildings, addresses, and divisions in one index. Its release workflow is manual.
The prototype is served at `geocoder-v2.bradr.dev`. Putting v2 routes on the
production Worker needs passing tests, good measured latency and quality, and
clean v1 checks before and after; ask the owner before anything that deletes
production data, changes a schema or shard v1 reads, changes DNS, or raises
cost noticeably.

**The paused design (2026-09-02).** The earlier v2 implementation was removed
from `main`; it is preserved at tag `v2-paused-2026-09`, which the experiment
branch starts from. `docs/plans/construction-v1-state.md` describes it; the
dated docs in `docs/plans/` are point-in-time evidence that it supersedes. If
that design is ever resumed, the address partition key (`address_key_hash` /
`route_hash` / `hash_bucket`) and `MAXIMUM_HASH_BITS` are **FROZEN**, and the
address map shuffle will not be ported (the fix is a range-owning reducer). See
the "DEFERRED, do not lose" section of
`docs/plans/2026-07-24-construction-v1-follow-ups.md`.

## 4. The Worker is wasm32, and some crates silently aren't

`crates/geocoder-worker` compiles to `wasm32-unknown-unknown`. The Cargo.toml
shows the resulting feature flags but not why:

- `parquet`: `snap` feature only. **zstd does not compile to wasm32**, and snap
  is also required for backward compatibility with older Snappy shards.
- `rusqlite`: uses the Workers runtime's built-in SQLite via
  `from_bytes`/`deserialize`, not a bundled engine.

Any dependency added here must compile to wasm32.
