# v2: what works today (2026-12-24)

Since 2026-12-24 22:25 UTC the prototype Worker serves all four routes on
world index v10: `/v2/forward`, `/v2/search`, `/v2/reverse` and `/v2/id/`.
The route smoke test is 21 of 21 against the live Worker. The trial-area
figures below are from the local server, which runs the same search code.

| Route | State | Checked how |
|---|---|---|
| `/v2/forward?q=` | live on the prototype (world index v10) | the test sets, as reported |
| `/v2/search?q=` | live: the same search in the contract's shape | same hits as `/v2/forward`, by construction; live smoke test |
| `/v2/reverse?lat=&lon=` | live, contract shape | locally 4,800 queries against brute force: 0 wrong; live: smoke test and five spot checks on four continents, 6 to 8 reads, 0.4 to 0.8 s |
| `/v2/id/:id` | live for ids v1 knows | locally 12 ids of four kinds; unit tests; live: one id and the smoke test |
| Monthly workflow | ran once on a hosted runner, trial box only, switch off | run 51663826190, 2026-12-24 20:43 to 20:57 UTC: all jobs passed, switch skipped |

## Forward

`/v2/search?q=herengracht 114 amsterdam&limit=1` (the contract's shape, as
reverse and id; `/v2/forward` keeps the prototype's shape for the page and
the test sets):

```json
{"type": "FeatureCollection",
 "geocoding": {"version": "0.1.0", "data_version": "index-D",
   "query": {"text": "herengracht 114 amsterdam", "limit": 1}},
 "features": [{
  "type": "Feature", "id": "329e8d4b-d8dc-4104-a05f-7c185f083965",
  "geometry": {"type": "Point", "coordinates": [4.8886451, 52.3760126]},
  "properties": {"geocoding": {
    "type": "house", "layer": "address",
    "label": "Herengracht 114-HV, 1015BT Amsterdam, NL", "name": "Herengracht 114-HV",
    "housenumber": "114-HV", "street": "Herengracht", "postcode": "1015BT",
    "city": "Amsterdam", "state_code": "NL-NH", "country_code": "NL",
    "id": "329e8d4b-d8dc-4104-a05f-7c185f083965", "match": "strict"}}}]}
```

`match` (strict, one_typo, ignored_locality) is v2's own field. `limit` is
10 by default and at most 40; `debug=1` adds the read counts.

## Reverse

`/v2/reverse?lat=52.37608&lon=4.88855` (6 storage reads, 114 KB):

```json
{"type": "FeatureCollection",
 "geocoding": {"version": "0.1.0", "data_version": "index-D",
   "query": {"lat": 52.37608, "lon": 4.88855, "limit": 1, "radius": 1.0}},
 "features": [{
  "type": "Feature", "id": "13ea8a32-d227-4d88-9f74-ba50971846c7",
  "geometry": {"type": "Point", "coordinates": [4.8886287, 52.3760187]},
  "properties": {"geocoding": {
    "type": "house", "layer": "address",
    "label": "Herengracht 114-1V, 1015BT Amsterdam, NL", "name": "Herengracht 114-1V",
    "housenumber": "114-1V", "street": "Herengracht", "postcode": "1015BT",
    "city": "Amsterdam", "state_code": "NL-NH", "country_code": "NL",
    "id": "13ea8a32-d227-4d88-9f74-ba50971846c7", "distance": 0.00867}}}]}
```

Default: the one nearest address, street or place within 1 km. `limit` up to
10, `radius` up to 2 (km), `layer` a comma list of address, street, poi,
building. Nothing near is `"features": []` with status 200. `distance` is in
km.

## Id

`/v2/id/b1b2fb22-cf31-41b2-8b2c-42b200633bcc`:

```json
{"type": "FeatureCollection",
 "geocoding": {"version": "0.1.0", "data_version": "index-D",
   "query": {"id": "b1b2fb22-cf31-41b2-8b2c-42b200633bcc"}},
 "features": [{
  "type": "Feature", "id": "b1b2fb22-cf31-41b2-8b2c-42b200633bcc",
  "bbox": [4.9077702, 52.370079, 4.9077706, 52.3700867],
  "geometry": {"type": "Point", "coordinates": [4.9077702, 52.370079]},
  "properties": {"geocoding": {
    "type": "poi", "layer": "poi", "label": "Rijksmuseum, Amsterdam, NL",
    "name": "Rijksmuseum", "category": "museum", "brand": "Rijksmuseum",
    "city": "Amsterdam", "state_code": "NL-NH", "country_code": "NL",
    "id": "b1b2fb22-cf31-41b2-8b2c-42b200633bcc",
    "overture_type": "place", "overture_theme": "places",
    "overture_release": "2026-11-18.0", "exists_in_current_release": true,
    "overture_path": "release/2026-11-18.0/theme=places/type=place/part-00011-….zstd.parquet"}}}]}
```

The box, type, theme, release and path come from v1's id index (asked
through v1's public `/id/`); the rest from v2's own record, found by
position. An id v1 knows but v2 holds no record for answers with v1's
fields only. An id v1 does not know is 404.

## Limits to know

- **Address ids are mostly 404 today**: v2's addresses are from the
  2026-07-22 release, v1's id index from 2026-11-18.0. The one-release rule
  of the monthly build is what ends this.
- **A street is one point**, so "nearest street" means nearest to that
  point, not to the road's line. In dense cities a street-only search can
  stop before the radius (14 of 4,800 test queries, all street-only in New
  York); it then answers empty and gives `radius_searched`.
- **Reads**: with the default layers the 95th percentile is 9 storage reads
  at an address and 8 at a place, above the 8 I had set as the mark. Three
  of them are the house itself (street record, number block) and the block
  table; they would be 4 to 5 sequential rounds on R2, so about a second
  cold. Not yet measured live.
- **Above about 88° latitude** a search is never certain and answers empty.
- **Forward ranks as before.** Two misses seen while making this page, the
  same on the live index, were turned into general rules and measured on
  all sets on world index v10, marks written first:
  - *Two neighbouring words read as one* ("anne frank huis" for "Anne
    Frankhuis"). As an extra reading beside the others it lost 3 division
    cases and 2 typeahead cases and gained none: not kept. Tried only when
    the query as written finds nothing, every set is exactly as before
    (first place, in five, in ten).
    A set made for it (`benchmarks/split-joined-street-cases-v1.json`, 180
    cases drawn by script from address data in NL, DE, DK, NO, FI, each
    with a like-named street in the same town; marks written first):

    | first answer right | split names (120) | joined names (60) |
    |---|---|---|
    | control: the name as the data writes it | 92 | 42 |
    | rule off | 0 | 0 |
    | rule on | 77 | 0 |

    **It is on by default on this branch** (`joined=0` switches it off),
    under two conditions set by the coordinating session:
    - *Wrong street with confidence where there was no answer before, at
      most 5 %*: met. 1 of 180 (0.6 %), and that one is the right name
      outside the set's tolerance; the like-named street came first in 0
      cases.
    - *Price for queries that find nothing, at most 2 reads more*:
      **missed in the worst case, and accepted knowingly by the coordinator,
      not passed.** For 40 queries that find nothing: median 0, 95th
      percentile 2, worst 3. For 20 split names in towns without addresses
      (which answer loosely either way): median 3, worst 5, on a base of
      about 260 reads; under 4 ms more locally. The reason given for
      accepting it: the limit was meant to stop a price users feel, 3 to 5
      reads on about 260 are not felt, and the trap number is the one that
      mattered. No cap on the joined runs for now. To be measured again in
      the live test, where a read costs more than locally.

    Open: *joined names* ("Berlinerstraße" for "Berliner Straße") are 0 of
    60 either way; the rule joins words, it does not split one. The set's
    own ceiling is 74 % (tolerances too tight for long streets; German town
    names such as "Langelsheim, Stadt"); it is not loosened after the fact,
    a second set with better tolerances comes later. The base of about 260
    reads for a query that finds little is the larger cost and is looked at
    separately.
  - *The street named exactly as asked before an address on a street with
    a word in front* ("Keizersgracht" before "Nieuwe Keizersgracht 100"
    when Keizersgracht has no 100). It lost 1 written-address case and
    gained none: not kept, and removed.
