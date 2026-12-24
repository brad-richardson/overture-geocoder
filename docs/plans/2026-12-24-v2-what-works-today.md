# v2: what works today (2026-12-24)

On the trial area (9.9 million records, 36.5 million address points; the
Netherlands, New York State and others), from the local server, which runs
the same search code as the Worker. Live, the prototype serves forward only;
reverse and id are on the branch, compiled into the Worker, not deployed.

| Route | State | Checked how |
|---|---|---|
| `/v2/forward?q=` | live on the prototype (world index v10) | the test sets, as reported |
| `/v2/reverse?lat=&lon=` | works locally, contract shape | 4,800 queries against brute force: 0 wrong |
| `/v2/id/:id` | works locally for ids v1 knows | 12 ids of four kinds; unit tests |
| Monthly workflow | file only, never run | early stops tried locally |

## Forward

`/v2/forward?q=rijksmuseum amsterdam&limit=1` (still the prototype's shape,
not yet the contract's):

```json
{"type": "FeatureCollection", "features": [{
  "type": "Feature", "id": "b1b2fb22-cf31-41b2-8b2c-42b200633bcc",
  "geometry": {"type": "Point", "coordinates": [4.9077702, 52.370079]},
  "properties": {"name": "Rijksmuseum", "feature_type": "poi", "category": "museum",
    "brand": "Rijksmuseum", "locality": "Amsterdam", "region": "NL-NH", "country": "NL",
    "match": "strict", "relevance": 1.0976, "distance_km": null}}]}
```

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
- **Forward is unchanged**; two misses seen while making this page, not
  tuned: "anne frank huis amsterdam" (the data says "Anne Frankhuis") and
  "keizersgracht 100 amsterdam" (first answer is Nieuwe Keizersgracht 100).
  Both are the same on the live index.
