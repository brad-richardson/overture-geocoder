# Overture Geocoder - Project Guide

Things that are not derivable from the source. Everything else (layout, build
commands, CI gates, commit style) can be read from the repo.

## 1. The project is in v1 maintenance mode

Places/address v2 was paused on 2026-09-02 (see the top section of
`docs/plans/construction-v1-state.md`). Production is the v1 divisions
geocoder: `/search`, `/reverse`, and `/id/:gers_id`. `/v2/*` returns 404.
Forward search covers divisions only, so empty results for POIs or street
addresses are expected, not a regression.

Work in this order:

1. Anything that breaks production or the monthly v1 release.
2. Changes that cut maintenance or running cost.
3. Everything else is recorded and deferred. Do not start v2 build, scale, or
   search-quality work unless the user explicitly reopens v2.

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

## 3. If v2 is ever resumed

The v2 implementation was removed from `main`; it is preserved at tag
`v2-paused-2026-09`. Read `docs/plans/construction-v1-state.md` first; the dated docs in
`docs/plans/` are point-in-time evidence that it supersedes. The address
partition key (`address_key_hash` / `route_hash` / `hash_bucket`) and
`MAXIMUM_HASH_BITS` are **FROZEN**, and the address map shuffle will not be
ported (the fix is a range-owning reducer). See the "DEFERRED, do not lose"
section of `docs/plans/2026-07-24-construction-v1-follow-ups.md`.

## 4. The Worker is wasm32, and some crates silently aren't

`crates/geocoder-worker` compiles to `wasm32-unknown-unknown`. The Cargo.toml
shows the resulting feature flags but not why:

- `parquet`: `snap` feature only. **zstd does not compile to wasm32**, and snap
  is also required for backward compatibility with older Snappy shards.
- `rusqlite`: uses the Workers runtime's built-in SQLite via
  `from_bytes`/`deserialize`, not a bundled engine.

Any dependency added here must compile to wasm32.
