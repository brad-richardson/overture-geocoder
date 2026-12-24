# What v2 takes over from v1 (plan only)

Date: 2026-12-24. Status: **plan; nothing here is built or deployed.**

Direction (Brad, 2026-12-24): v1 stays supported for the foreseeable future
and does not change. v2 carries forward what is still relevant from v1, and is
free to change schema and behaviour where that is useful.

This document lists what v1 does today, read from its code, sets the v2
prototype beside it, and proposes what v2 should do with each piece. It ends
with the decisions that are Brad's.

## Decisions, as answered by Brad on 2026-12-24

The first version of this document asked eight questions. The answers, and
what follows from each:

| # | Question | Brad's answer | What follows |
|---|---|---|---|
| 1 | One feature shape for forward, reverse and id lookup? | Match what Nominatim and other geocoders return where possible. | GeoJSON in the GeocodeJSON form that Nominatim, Photon and Pelias share; field-by-field comparison in `2026-12-24-v2-contract-draft.md`. |
| 2 | Reverse to addresses and places, or divisions only? | Reverse to places and addresses is a core part of v2. | Reverse is no second step. Sized in `2026-12-24-v2-reverse-id-build-sizing.md`. |
| 3 | Id lookup for every Overture id? | Use the same index as v1, a compatible shape, and only what is available today filled in; hydrating the rest can follow fast. | v2's `/id` reads v1's id index, read-only; no second index. Ids v2 indexes answer with the full feature, others with type, box, release and Overture path. |
| 4 | Bias by the caller's IP? | Agreed: no. | Explicit coordinates only. |
| 5 | Old `docs/api-v2.md` or a new contract? | A new one. | The contract draft named above. |
| 6 | Where the monthly world build runs? | Not on a local machine; that is how things stop working. | The build must fit hosted runners. What that takes is sized in the same document. The recommendation below (local for now) is withdrawn. |
| 7 | v2 under `geocoder.bradr.dev/v2/`? | Not yet. | |
| 8 | v2 in the clients? | Later. | |

Where the tables further down still say "second step" for reverse or "local"
for the build, this section overrides them.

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
| Reverse | Missing | Build, to the nearest address, street or place, with the division names the record carries. Core, not a second step. (Decision 2.) |
| Id lookup | Missing; records carry their ids | The full feature for v2's own records; for any other id what v1's id index holds. (Decision 3.) |
| `/health` with version and release | Index prefix only | Carry: `version`, `overture_release`, and the index prefix. |
| `X-Data-Version`, `data_version` | Missing | Carry both; clients and caches key on them. |
| `Server-Timing` | Many `X-` headers | Carry `Server-Timing`; put the serving details behind `debug=1` and drop the `X-` headers from ordinary answers. |
| CORS, OPTIONS, HEAD | HEAD only | Carry all three, on errors too; the explore site calls from a browser. |
| Errors | Mixed | Change: every error as JSON `{error, message}` with the same status codes. v1's plain text stays in v1. |
| Rate limit 60 a minute | 120 a minute | Typeahead sends a request per keystroke, so 60 is tight; keep 120 and measure real use before production. |
| Telemetry without request data | None | Carry the same scheme with v2's counters (reads, rounds, lookup calls). |
| Edge caching of answers | `no-store` | Cacheable once bias by IP is ruled out: key on the index version and the normalised query. Measure the hit rate before promising a number. |
| Monthly release, retention, smoke | Trial workflow only | Carry the pattern: build, verify against the sets, upload beside the serving index, switch, keep one predecessor; all on hosted runners. (Decision 6.) |
| Clients | None | Later, in the same packages. (Decision 8.) |
| `/` discovery document | A test page | Carry a small JSON document under `/v2/`; the test page moves to its own path. |

## What v1 keeps doing

Nothing in this plan changes v1's code, routes, bucket or release. In
particular v1's `/id/` stays the lookup for ids v2 does not index, and v1's
`/search` stays for callers who want v1's answers and shapes. v2 reaching v1
for such an id is a read through v1's public route, as the prototype's `/v1/`
pass-through already does.

## Order of work proposed

1. The v2 contract (draft written: `2026-12-24-v2-contract-draft.md`).
2. Around the existing forward route: the contract's shape and parameters,
   CORS and preflight, JSON errors, query limits, version in `/health` and
   headers. No index change.
3. Reverse, after the measurement its sizing asks for.
4. Id lookup.
5. The build on hosted runners, beginning with a memory profile.
6. `bbox` and the division names the contract cannot fill today, in the next
   index version, built by 5.
7. The route under `geocoder.bradr.dev/v2/`, then the clients.

Each step from 2 on is measured against all sets before and after, as the
index work has been, and v1 is checked before and after anything is deployed.

Rule of the monthly build: v1's id index and every theme of v2's index come
from one Overture release, and the build stops if they differ (see the
sizing document, section 5).

## Rule for measuring cost (for every session working on v2)

**Measure at the Worker's own counters before calling a read a cost.** The
search counts *logical* reads (`metadata.storage`, `pass_reads`,
`X-Storage-Reads`); they are the same locally and live. What they cost is
decided by the Worker's layer under the search, which answers from the
data centre's cache, sends the lookup object's files in one call a step,
and merges neighbouring R2 reads. The cost is in the response headers of
the live prototype: `X-Wire` (R2 requests), `X-Lookup` (calls, fallbacks),
`X-Edge` (cache hits and misses), `X-Query-Ms`. On 2026-12-24 a bundling
and a format change were proposed from local counts and both already
existed live (`2026-12-24-v2-reads-of-queries-that-find-little.md`).

## Not checked for this document

- Who calls v1 today and with which parameters: telemetry holds client
  classes and endpoints, but I did not query it.
- Whether the explore site needs anything beyond forward search with a
  bounding box.
- The size of a containment index for reverse.
