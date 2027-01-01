# V1 and V2 coexistence and cost experiments

2027-01-01 · proposal and local results on `v2/local-iteration`. No deployment, hosted build, production change or new service dependency.

**Follow-up.** [Division lookup and hard filters](2027-01-01-v2-division-filters.md) updates the request contract below. The existing forward records already carried some land extents. The API now exposes them and supports layer, subtype and bbox filtering.

## Decision

Keep V1 on its own production Worker and releases. Share the work behind ID lookup first. V1 already builds the all-theme registry once per release. V2 can reuse that investment through the existing read-only API. This avoids a second registry build and copy. It saves nothing against today's single build, and every uncached V2 ID lookup adds an upstream request. Search and reverse work with ID access switched off.

Keep the experimental V2 API separate. Redirecting all three V1 routes has two concrete failure modes. A good nearest-address answer can be on the wrong side of a municipal boundary. A mixed top ten can hide a division that would have won a divisions-only search. Filtering the top ten after ranking cannot recover it.

| Area | Existing promise to keep | Work worth sharing |
| --- | --- | --- |
| Search | V1 division types, explicit coordinates and optional IP bias, default type set, limits and ranking. Flat JSON `results` with `gers_id`, extent and importance, or V1 GeoJSON. | Test identical normalization and division projections. V2 needs a division candidate filter before truncation and real extents before even shadowing this API. |
| Reverse | V1 containing division and hierarchy, boundary rules and no-match behavior. | Reuse the division source and validation. Keep the polygon path. V2 returns nearby points, including a representative point for a road. No claim of nearest road segment or containment. |
| ID | V1 includes themes outside search, historical IDs and source file metadata. | Reuse the locator. Resolve an exact ID from nearby V2 records only when the generations agree. A locator remains useful when no searchable feature exists. |

V1 behavior refers to production main at `2dbb080`, particularly `geocoder-worker/src/handlers.rs`, `stac/id_index.rs` and `geocoder-core/src/database.rs`. Use production main for compatibility tests.

## Result contract to try

Follow the [draft](2026-12-24-v2-contract-draft.md) for the GeoJSON envelope and GeocodeJSON conventions. This is a project API. Clients should read structured fields instead of parsing a label. This example shows an address inside `features`.

```json
{
  "type": "Feature",
  "geometry": {"type": "Point", "coordinates": [-71.0, 42.0]},
  "properties": {"geocoding": {
    "type": "house", "layer": "address", "label": "Main Street 10 A, 01234 Testville, US",
    "name": "Main Street 10 A", "street": "Main Street", "housenumber": "10",
    "unit": "A", "postcode": "01234", "city": "Testville", "country_code": "US"
  }}
}
```

* All three routes return a FeatureCollection. Its `geocoding` holds `version` (0.1.0 for the envelope), `query` and `data_version` (V2 index identifier). Missing fields are omitted. A real feature ID appears both on the feature and in `properties.geocoding.id`. Synthetic streets and postcodes have no invented ID. Keep postal codes and numbers as strings. `match` describes a forward match. `distance`, when supplied, is in km. Never convert a search score into V1 importance.
* `/v2/search` requires `q`. Send `autocomplete=false` on submit, true by default. Limit 1–40, default 10. Choose one soft bias from `lat` plus `lon`, `proximity=lon,lat`, or `viewbox=west,south,east,north`. Omit bias for global search. A viewbox is no clipping guarantee. Unknown filters such as `countrycode`, `lang` and forward `layer` return 400. Keep tuning switches on `/v2/forward` only. A fallback street has layer street. It cannot fulfill a house match.
* `/v2/reverse` requires `lat` and `lon`. Limit 1–10, default 1. Radius in km, positive through 2, default 1. Optional `layer` selects address, street, poi or building as a comma list. Search and reverse may return an empty array. When reverse stops early, `geocoding.radius_searched` reports the covered distance. `debug=1` adds diagnostics. The usual search and reverse fields are shared.
* `/v2/id/<id>` distinguishes `geocoding.id_result` values `feature` and `locator`. A locator has ID, bbox, null geometry and available metadata. It has no guaranteed name, label or type. `id_index_version` describes the V1 build. `last_seen_release` describes that individual ID. Unknown ID returns 404, disabled lookup 501. A wrong ID or invalid box from the upstream is an error.
* The experiment now rejects previously ignored query parameters and separates unit from housenumber. On the unpaired mixed-release index ID responses become locator-only. Keep these changes on V2. Check downstream fixtures before publishing a stable contract.

## Release and rollback plan

1. **Now, separate builds.** Keep V1's monthly schedule, verification, promotion and retention. Let V2 resolve an explicit Overture release independently. Never infer an Overture release from the V1 build date. Use V1 health to identify a candidate pairing, then verify the actual build version on each ID response. Cached and fallback answers can differ.
2. **Next, share release metadata.** Have the existing ID producer emit a small immutable descriptor containing release, V1 build, format, coverage counts and checksums. Let V2 consume it optionally and record its own immutable index prefix, codec and source release per theme. Require a verified single-release pair for enrichment. Until then leave the pin unset. A V1 rotation automatically downgrades unpaired answers to locators. A V2 failure must never delay V1 promotion.
3. **Share input work only if it pays.** Compare duplicate division extraction time with transfer, temporary storage and retention of a shared projection. Reuse a release-keyed projection only after checking IDs, names, geometry, bounding boxes and row counts. Keep V1 polygon shards and V2 postings distinct. Avoid a second registry scan or a private-machine stage. V1 can prune a predecessor after seven days. Direct cross-bucket references would need an explicit lifetime agreement. Keep the API boundary until the measured cost of the extra request justifies that complexity.
4. **Rehearse independently.** Require repeatable full builds with disk and time margin, per-file checksums, a clean staged download, a read-only canary, and a rollback to a previous immutable prefix. Keep the previous reader and files paired. Deploy a reader that accepts both codecs before using compressed records. Never overwrite an existing prefix. The regional monthly workflow's candidate pointer does not activate the Worker.
5. **Only reconsider routing with evidence.** Compare V1 contract fixtures through both clients, division ranks and extents, edge and offshore containment, historical IDs, errors, cache/version headers and IP opt-out. Measure cold/warm p50 and p95, tail misses and cost on the same traffic mix over successive releases. A shared hostname could retain separate handlers. Any production change or retirement needs a separate decision. If parity costs more to maintain, stay separate.

## Measured locally

The [December Actions evidence](2026-12-31-v2-integrated-forward.md) covers two integrated world **forward** runs with 6,400 and 10,182 MiB minimum disk free. The [all-points reverse trial](2026-12-31-v2-world-addresses.md) ran separately. This iteration used existing local data and disposable builds. No full integrated world rebuild was run.

**Record sizing.** Streamed all 155,744,927 records of the older mixed-release V10 index into independently compressed 64-row Snappy blocks and compared decoded bytes with the input. Including framing, 28,404,340,647 bytes became 13,083,386,740 bytes (53.9% smaller, 14.27 GiB saved). Elapsed time was 60.8 s on one low-priority local CPU with output discarded. This measures record bytes only. It does not establish the minimum free disk at an earlier join or merge.

**Reverse.** Materialize 12 bytes per point in temporary sorted runs, recompute the Morton key on read and remove each consumed piece of at most 8 MiB. At December's 434,171,816 numbered addresses, the former 20-byte runs plus 12-byte final file could overlap by 12.94 GiB total. The new point files should use at most about 5.06 GiB (12 bytes per point plus one partial piece per run, 26 runs). Add the block table, sparse indexes and filesystem overhead separately. The corresponding point file alone occupies 4.85 GiB after building. Keep file lengths and offsets in 64 bits, including in wasm32. A Node test exercised the production reader with simulated 5,703,446,076-byte metadata.

**Combined trial.** Sampled 512 groups of 4,096 consecutive records from the V10 stepped offsets with seed 20270101. Repacked the referenced number blocks, then ran the builder with input deletion, 2 million entries per run, names and reverse. This gave 2,097,152 records and 5,927,875 address points. Four local CPUs, tmpfs, no runner RAM limit. Peak logical bytes in the work folder sampled every 25 ms can miss short peaks. Times are from one run each.

| Variant | Builder peak MB | Reverse peak MB | Final MB | Build + names + reverse seconds |
| --- | ---: | ---: | ---: | ---: |
| Previous | 1,355 | 1,451 | 1,340 | 19.3 |
| New, plain | 1,360 | 1,348 | 1,340 | 19.8 |
| New, Snappy | 1,144 | 1,140 | 1,132 | 20.8 |

Across the two new builds, 538 sampled names with a point hint, their first six characters, and reverse at those points produced identical response bodies after dropping index name and diagnostics (1,614 pairs, including empty answers). Search limit 5, reverse limit 4 within 300 m. This sparse sample checks serialization and read behavior. It cannot establish global recall or edge latency.

| Request | Total logical MB plain → Snappy | Reads p50 / p95 both | Rounds p50 / p95 both |
| --- | ---: | ---: | ---: |
| Submitted | 79.36 → 67.51 | 6 / 20 | 3 / 7 |
| Prefix | 85.13 → 60.79 | 7 / 39 | 4 / 11 |
| Reverse | 31.56 → 20.91 | 5 / 8 | 1 / 2 |

The regional replay built 62,135 records and all 279,654 expected address points. All seven source probes in Australia, Mexico and Spain ranked first by ID and number and reversed within 2 cm. A separate replay passed each post-build tool only its declared inputs. The old and new uncompressed reverse files matched byte for byte on this regional fixture.

**Scope of address coverage.** The combined profile shares numbered streets between forward and reverse. It excludes the [41,115,357 partial points](2026-12-31-v2-address-coverage.md) missing street or number, about 8.65% of December. The separate all-points build still exists. A future reverse-only path for those points would add at least 493 MB of point rows plus number blocks and records. Test it separately, with country-specific checks. Keep missing fields absent and never turn a unit into a house number.

**Quality and misses.** Require the postcode on the matched house. Use original separators to distinguish multipart numbers on explicit Colombian and Slovak queries. On July sample rows submitted as street, original number, town and country, a first address within 50 m rose from 1/50 to 50/50 for Colombia and 0/23 to 23/23 for Slovakia. Exact first IDs were 48/50 and 23/23. Taiwan stayed at 1/50. These were diagnostic examples. All 1,690 frozen V10 cases kept their ranks, reads and per-pass counts.

The 18 cases costing at least 100 logical reads used 5,515 reads. Disabling joined-word fallback saved only 19. The experimental `give_up=80` reduced the total to 3,286 but lost two of four top-ten hits and one of three first hits. It can still spend 455 reads inside a pass. Keep it off. The discarded December world index had a different set of misses. Use the new local `forward-report.json` to separate failures by pass and retained target on the next build. Compare rows only within identical fixture digests. Recheck Taiwan, Japanese written variants and US numbered streets against source numbers, coordinates and IDs independently.

## What to measure before spending more

* Retain a cheap prefix path for frequent divisions, roads and selected popular names. Use the full index on submit, including addresses and places. Keep global search available when viewport bias hurts distant destinations. Test coverage, time to first useful result and missed targets before narrowing suggestions.
* Compression saves stored bytes. It did not reduce logical read counts here. Benchmark Worker CPU, memory, cold loads and p95 by hit, miss and density with both codecs. Measure actual R2 requests after caching. Do not price a logical read as a remote request.
* The [earlier latency trial](2026-12-30-v2-latency-trials.md) found record objects reduced mean R2 requests from 9.61 to 2.99 at 2.81 additional object calls per query. At one million queries **if the mix holds**, that exchanges 6.62 million R2 requests for 2.81 million object calls plus active duration, storage and seeding. Compare these against actual remaining allowances and incremental rates. Count retries and timeouts. One slow address worsened from 3.89 to 4.72 seconds. Keep any record-object experiment optional with independent fallback. Do not adopt another stateful service based on latency alone.
* On the next authorized runner trial, measure peak disk by stage, swap, elapsed time, upload and validation overhead, then repeat on a fresh runner. Prefer compression and progressive cleanup before splitting jobs. If free space is still marginal, stage immutable finalized files out of the working directory during the build and account for the new transfer and failure modes. No local machine should be required to keep releases current.
