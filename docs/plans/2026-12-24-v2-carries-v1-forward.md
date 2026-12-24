# What v2 takes over from v1 (plan only)

Date: 2026-12-24. Status: **plan; nothing here is built or deployed.**

Direction (Brad, 2026-12-24): v1 stays supported for the foreseeable future
and does not change. v2 carries forward what is still relevant from v1, and is
free to change schema and behaviour where that is useful.

This document lists what v1 does today, read from its code, sets the v2
prototype beside it, and proposes what v2 should do with each piece. It ends
with the decisions that are Brad's.

## Decisions for Brad

Each has a recommendation; the reasons are in the sections below.

| # | Decision | Recommendation |
|---|---|---|
| 1 | One feature shape for forward, reverse and id lookup in v2, breaking with v1's three shapes? | Yes: GeoJSON `Feature` everywhere, as `/v2/forward` returns today. |
| 2 | Does v2 reverse answer with the nearest address, street or place, or with divisions only as v1 does? | Divisions hierarchy first (parity with v1, by containment), nearest address or place as a second step. You said reverse to places and addresses is not critical. |
| 3 | Does v2 id lookup cover every Overture id as v1's does, or only what v2 indexes? | Only the 155.7 million records v2 indexes, answered with the full feature. For any other id, v2 passes the question to v1's `/id/`, which stays. |
| 4 | Location bias from the caller's IP (v1 does it) in v2? | No. Explicit `proximity` only, as the prototype does. It matches "area named in the query, no viewport bias" and keeps answers cacheable. |
| 5 | Keep the paused contract `docs/api-v2.md` as the v2 contract, or write a new one from the prototype? | New one from the prototype; take from the old one only what still fits (version identity, layer names). |
| 6 | Where the monthly v2 world build runs: Actions or the local machine? | Local for now (peak 43 GiB, 50 minutes). Decide on Actions once the trial workflow has shown a world build fits a larger runner. |
| 7 | When v2 goes under `geocoder.bradr.dev/v2/`? | Not yet. After 1 to 5 are settled and reverse, id lookup and health exist; by the route plan of 2026-12-22. |
| 8 | Publish v2 in the JS and Python clients? | Later, as new methods beside the v1 ones in the same packages, once the v2 contract is fixed. |

## v1 today, from the code

Source: `crates/geocoder-worker/src/lib.rs`, `handlers.rs`, `stac/*.rs`,
`crates/geocoder-core/src/types.rs`, `wrangler.toml`, `README.md`.

### Routes

| Route | Parameters | Answer |
|---|---|---|
| `GET /search` | `q` (required, at most 200 characters and 10 words; at least 2 characters when `autocomplete` is on), `limit` (default 10, at most 40), `autocomplete` (default on), `format` (`json` or `geojson`), `types` (comma list of division types; "neighbourhood" is accepted), `lat` + `lon` (bias), `debug` | `{results: [{gers_id, name, type, lat, lon, bbox, importance, country?, region?}], data_version}`; with `format=geojson` a `FeatureCollection` with the same properties |
| `GET /reverse` | `lat`, `lon` (required, range checked), `format`, `debug` | One division: `{gers_id, primary_name, subtype, lat, lon, bbox, distance_km, confidence, hierarchy: [{gers_id, subtype, name}], data_version}`. 404 when nothing is found |
| `GET /id/:gers_id` | id of 2 to 64 characters | `{id, bbox: {xmin, ymin, xmax, ymax}, feature_type, theme, filename, last_seen_release, registry_member, exists_in_current_release, overture_path, data_version}`. Covers any indexed Overture id, not only divisions. 404 unknown id, 503 when the id index is missing |
| `GET /health` | none | `{status, version, overture_release?}`; 503 with `{status: "error", error}` |
| `GET /` | none | `{name, version, endpoints}` |
| `/v2`, `/v2/*` | | 404 before anything else runs |

### Behaviour around the routes

- **Methods:** GET, HEAD (answered as GET without a body), OPTIONS (preflight,
  204). CORS `*` on every answer, including errors.
- **Errors:** plain text bodies with 400, 404, 429, 500, 503. Only `/health`
  and reverse with `debug` answer errors as JSON.
- **Headers:** `X-Data-Version` on data answers, `Server-Timing: total;dur=`
  on every answer, `Cache-Control: public, max-age=86400` on `/id/` only.
- **Rate limit:** 60 a minute per IP, `Retry-After: 60`.
- **Bias:** `/search` reads the caller's country and coordinates from
  Cloudflare's request data and uses them to rank, unless `lat` and `lon` are
  given. The same query can therefore answer differently by caller.
- **Reverse confidence:** a word derived from the area of the most specific
  division found.
- **Caching inside:** catalog 5 minutes, versioned shards a week, id index an
  hour, missing objects 30 seconds; shard databases kept in the isolate up to
  48 MB.
- **Telemetry:** one Analytics Engine point per request with fixed labels and
  counters only; no query text, coordinates, ids, paths or IPs. Workers Logs
  are off.
- **Limits:** 500 ms CPU.
- **Release:** `rebuild-r2-shards.yml` on the 25th, `retain-one-v1-copy.yml`
  daily, `cold-start-smoke.yml` weekly. Version strings are build dates.
- **Clients:** JS (`clients/js`) and Python (`clients/python`) packages with
  `search`, `reverse`, id lookup and health, default base URL
  `https://geocoder.bradr.dev`, each with its own publish workflow. The JS
  client also verifies reverse results against geometry on the client side.

## The v2 prototype today

Source: `crates/geocoder-proto-worker/src/lib.rs`,
`crates/geocoder-proto/src/api.rs`, and one live answer.

- **Routes:** `GET /v2/forward`; `/health` (`{status, engine, index}`); `/`
  (a comparison page); `/v1/search`, `/v1/reverse`, `/v1/health`, `/v1/id/*`
  passed through read-only to the live v1; `/diag` for tests.
- **Parameters of `/v2/forward`:** `q`, `limit`, `autocomplete` (default on),
  `proximity`, and a number of test switches. No `types`, no `format`, no
  length or word limits found.
- **Answer:** always a GeoJSON `FeatureCollection`; each feature has `id` and
  properties `name, brand, category, feature_type, locality, region, country,
  match, relevance, distance_km`. No bounding box. A `metadata` object and
  many `X-` headers describe how the answer was served.
- **Around it:** GET and HEAD only (no preflight); CORS `*` only on the
  passed-through v1 answers; 120 a minute per IP; 2,000 ms CPU; errors as
  JSON `{error, message}` for an unavailable index, plain text otherwise;
  `Cache-Control: no-store`; no telemetry; no version header.
- **Not there:** reverse, id lookup, a version and Overture release in
  `/health`, a monthly build, client packages.

## Piece by piece

| v1 piece | In v2 today | Proposal for v2 |
|---|---|---|
| Forward search of divisions | Divisions are one layer of the one index (set of 900: 870 first on v10) | Carried. Add `layers` (or keep the name `types`) to restrict an answer, so a caller can ask v2 for divisions only as v1 does. |
| `bbox` per result | Missing | Add for divisions and base features; clients use it to fit a map. Needs four numbers per such record in the index, so it waits for the next index version. |
| `importance` | `relevance`, on another scale | Keep `relevance`; do not carry `importance`. Say in the contract that the number orders one answer and means nothing across answers. |
| `format=json` | GeoJSON only | GeoJSON only. One shape is less to support. (Decision 1.) |
| Query limits (200 characters, 10 words, 2 for typeahead) | None | Carry limits of this kind; they bound the work a request can cause. Ten words is too few for a full address with a place and a country; measure on the address sets before fixing the number. |
| IP bias | None; `proximity` only | Do not carry. (Decision 4.) |
| Reverse | Missing | Build. Divisions by containment, with the hierarchy v1 returns; the polygon-containment work on `feat/reverse-polygon-containment` shows the need. (Decision 2.) |
| Id lookup | Missing; records carry their ids | Build for v2's own records, answering the full feature; pass other ids to v1. (Decision 3.) |
| `/health` with version and release | Index prefix only | Carry: `version`, `overture_release`, and the index prefix. |
| `X-Data-Version`, `data_version` | Missing | Carry both; clients and caches key on them. |
| `Server-Timing` | Many `X-` headers | Carry `Server-Timing`; put the serving details behind `debug=1` and drop the `X-` headers from ordinary answers. |
| CORS, OPTIONS, HEAD | HEAD only | Carry all three, on errors too; the explore site calls from a browser. |
| Errors | Mixed | Change: every error as JSON `{error, message}` with the same status codes. v1's plain text stays in v1. |
| Rate limit 60 a minute | 120 a minute | Typeahead sends a request per keystroke, so 60 is tight; keep 120 and measure real use before production. |
| Telemetry without request data | None | Carry the same scheme with v2's counters (reads, rounds, lookup calls). |
| Edge caching of answers | `no-store` | Cacheable once bias by IP is ruled out: key on the index version and the normalised query. Measure the hit rate before promising a number. |
| Monthly release, retention, smoke | Trial workflow only | Carry the pattern: build, verify against the sets, upload beside the serving index, switch, keep one predecessor. (Decision 6.) |
| Clients | None | Later, in the same packages. (Decision 8.) |
| `/` discovery document | A test page | Carry a small JSON document under `/v2/`; the test page moves to its own path. |

## What v1 keeps doing

Nothing in this plan changes v1's code, routes, bucket or release. In
particular v1's `/id/` stays the lookup for ids v2 does not index, and v1's
`/search` stays for callers who want v1's answers and shapes. v2 reaching v1
for such an id is a read through v1's public route, as the prototype's `/v1/`
pass-through already does.

## Order of work proposed

1. Write the v2 contract (decisions 1, 4, 5): shapes, parameters, errors,
   headers. A document.
2. Around the existing forward route: CORS and preflight, JSON errors, query
   limits, `layers`, version in `/health` and headers, `debug=1`. No index
   change.
3. Id lookup for v2's records. One small file per index.
4. Reverse for divisions with the hierarchy. Needs division shapes or a
   containment index: the largest piece, to be sized before it is started.
5. `bbox` in the next index version.
6. Monthly build and switch as a workflow or a local script.
7. The route under `geocoder.bradr.dev/v2/`, then the clients.

Each step from 2 on is measured against all sets before and after, as the
index work has been, and v1 is checked before and after anything is deployed.

## Not checked for this document

- Who calls v1 today and with which parameters: telemetry holds client
  classes and endpoints, but I did not query it.
- Whether the explore site needs anything beyond forward search with a
  bounding box.
- The size of a containment index for reverse.
