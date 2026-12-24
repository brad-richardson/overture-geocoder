# v2 API contract (draft)

Date: 2026-12-24. Status: **draft for Brad; nothing here is built.** It
replaces the paused `docs/api-v2.md` once agreed.

Brad's direction: one shape for forward, reverse and id lookup, matching what
Nominatim and other geocoders return where possible; no bias by the caller's
IP; id lookup in the same shape with only what is available today filled in.

## The shape in one paragraph

Every data answer is a GeoJSON `FeatureCollection` in the GeocodeJSON form
(the draft spec at `geocoders/geocodejson-spec`, which Nominatim offers as
`format=geocodejson` and Photon and Pelias follow in their own ways): a
top-level `geocoding` object about the answer, and in each feature a
`properties.geocoding` object with the spec's field names. v2's own fields sit
beside the spec's in the same object. A field the index cannot fill is left
out, never guessed; adding fields later breaks nobody.

```json
{
  "type": "FeatureCollection",
  "geocoding": {
    "version": "0.1.0",
    "attribution": "…",
    "licence": "…",
    "query": {"text": "Keizersgracht 109 Amsterdam", "limit": 1},
    "data_version": "index-v10-2026-12-16.0",
    "overture_release": "2026-12-16.0"
  },
  "features": [{
    "type": "Feature",
    "id": "f6477213-e399-495c-ba48-0268ca037582",
    "geometry": {"type": "Point", "coordinates": [4.887803, 52.3768988]},
    "properties": {"geocoding": {
      "type": "house",
      "label": "Keizersgracht 109, 1015CJ Amsterdam, NL",
      "name": "Keizersgracht 109",
      "housenumber": "109",
      "street": "Keizersgracht",
      "postcode": "1015CJ",
      "city": "Amsterdam",
      "state_code": "NL-NH",
      "country_code": "NL",
      "id": "f6477213-e399-495c-ba48-0268ca037582",
      "layer": "address"
    }}
  }]
}
```

The attribution and licence texts are left open here; they are to be
written from Overture's licence terms before production.

## Feature fields, beside the other geocoders

Sources: the GeocodeJSON draft; Nominatim's Output, Search and Reverse pages;
Photon's `docs/api-v1.md`; Pelias's `response.md`. Read on 2026-12-24. Where a
page did not show a field I write "not shown" and do not guess.

| v2 field | GeocodeJSON | Nominatim (geocodejson) | Photon | Pelias | Can today's index fill it? |
|---|---|---|---|---|---|
| `type` | required: house, street, locality, city, region, country; list not closed | `type` | `type` in spec text | `layer` | Yes, mapped from the record's kind (table below) |
| `label` | recommended | `label` | none in example | `label` | Yes, composed from name, postcode, city, country code |
| `name` | optional | `name` | `name` | `name` | Yes |
| `housenumber` | optional | `housenumber` | `housenumber` | folded into `name` | Yes for addresses: the number comes from the street's block |
| `street` | optional | `street` | `street` | folded into `name` | Yes for addresses. Not for places: a place record has no street |
| `postcode` | optional | `postcode` | `postcode` | not shown | Addresses and postcodes yes; places no |
| `city` | optional | `city` | `city` | `locality` | Yes: the record's locality name |
| `district` | optional | `district` | not shown | not shown | No: records carry no neighbourhood |
| `county` | optional | `county` | not shown | not shown | No |
| `state` | optional | `state` | `state` | `region` | Not as a name: records carry the code (`NL-NH`). v2 gives `state_code` today; the name needs the next index version |
| `country` | optional | `country` | `country` | `country` | Not as a name: code only. v2 gives `country_code` today, as Nominatim and Photon also do (`country_code`, `countrycode`); the name can be filled from a fixed table of 250 without an index change |
| `locality` | optional | listed | not shown | `locality` | Left out; v2 uses `city` for the record's locality |
| `accuracy` | optional | `accuracy` | not shown | not shown | No; left out |
| `admin` | optional | `admin.levelN` | not shown | not shown | No; the levels are OpenStreetMap's |
| `geohash` | optional | not shown | not shown | not shown | Left out |
| feature `bbox` | not in the spec | on `geojson`, not listed for geocodejson | `extent` | `bbox` | No: needs four numbers per division and natural feature in the next index version |
| `id` (Overture id) | own | `place_id`, `osm_type`, `osm_id` | `osm_id`, `osm_type` | `id`, `gid`, `source`, `source_id` | Yes; also the feature's `id` |
| `layer` | own | `layer` is a parameter | `layer` is a parameter | `layer` | Yes: address, street, poi, building, postcode, division |
| `category` | own | `osm_key`/`osm_value` in other formats | `osm_key`, `osm_value` | not shown | Yes: Overture's category or road class |
| `brand` | own | none | none | none | Yes, when the record has one |
| `distance` (km) | own | none | none | `distance` on reverse | Yes, on reverse and when coordinates are given |
| `match` | own | none | none | `match_type` (not shown on the page read) | Yes: strict or loose, as today |
| `relevance` | own | `importance` in other formats | none | `confidence` | Yes; orders one answer, means nothing across answers |

`type`, from the record's kind:

| Record | `type` | `layer` |
|---|---|---|
| address | `house` | `address` |
| street | `street` | `street` |
| locality, and smaller divisions | `city`, `district`, `locality` by the division's subtype | `division` |
| county, region, country | `county`, `region`, `country` | `division` |
| postcode | `postcode` | `postcode` |
| place, natural feature | `poi` | `poi` |
| named building | `building` | `building` |

`poi`, `postcode` and `building` are not in the spec's list, which says it is
not closed. I did not check which `type` Nominatim gives a point of interest.

## Routes and parameters

| v2 | Nominatim | Photon | Pelias | Note |
|---|---|---|---|---|
| `GET /v2/search` | `/search` | `/api` | `/v1/search`, `/v1/autocomplete` | The prototype's `/v2/forward` stays as another name for it until the clients exist |
| `q` | `q` | `q` | `text` | Required. Limits on length and words, to be set from the address sets |
| `limit` (10; at most 40) | `limit` (10; at most 40) | `limit` | `size` | As v1 and Nominatim |
| `lat`, `lon` | `viewbox` | `lat`, `lon` | `focus.point.lat/lon` | Optional bias; replaces the prototype's `proximity`. Never taken from the caller's IP |
| `layer` (comma list) | `layer` | `layer` | `layers` | Values as in the table above |
| `countrycode` (comma list) | `countrycodes` | `countrycode` | `boundary.country` | Records carry the country, so this can be filled today |
| `autocomplete` (on) | none | always typeahead | separate route | Open point: on by default as in v1, or off as a geocoder that is asked whole questions |
| `lang` | `accept-language` | `lang` | `lang` | Not today: answers show the primary name. Records hold other names, so this can follow without an index change |
| `debug` | `debug` | none | none | How the answer was served; replaces the prototype's `X-` headers |
| `GET /v2/reverse` | `/reverse` | `/reverse` | `/v1/reverse` | |
| `lat`, `lon` | same | same | `point.lat`, `point.lon` | Required, range checked as in v1 |
| `limit` (1; at most 10) | one result | `limit` | `size` | |
| `radius` (km) | none (`zoom`) | `radius` | `boundary.circle.radius` | Bounded; default and largest value to be set by the reverse measurement |
| `layer` | `layer` | `layer` | `layers` | Default address, street, poi |
| `GET /v2/id/:id` | `/lookup?osm_ids=` | none | `/v1/place?ids=` | Path as v1's `/id/:gers_id` |
| `GET /v2/health` | `/status` | `/status` | not looked up | `{status, version, overture_release, index}` |
| `GET /v2/` | | | | Small JSON document naming the routes |

Not taken over: Nominatim's structured query (`street=`, `city=`, …) and
Photon's `/structured`, polygon output, `zoom`, `dedupe`, JSONP.

## Id lookup

Same shape. For an id v2 indexes, the full feature as search would return it.
For any other Overture id, what v1's id index holds today, and nothing else:

```json
{"type": "Feature", "id": "08b2a100-…", "bbox": [-71.06, 42.35, -71.05, 42.36],
 "geometry": null,
 "properties": {"geocoding": {
   "id": "08b2a100-…", "type": "place", "theme": "places",
   "overture_release": "2026-06-17.0",
   "overture_path": "release/2026-06-17.0/theme=places/type=place/part-….parquet",
   "exists_in_current_release": true}}}
```

No name, no address: a caller fetches the rest from Overture by the path.
`geometry` is `null` because only the box is known; GeoJSON allows that.
Whether `type` here should be the spec's `type` or a field of its own
(`overture_type`) is an open point, since "place" and "segment" are not
address levels.

## Around every route

- Methods GET, HEAD, OPTIONS; CORS `*` on every answer, errors included.
- Errors as JSON `{"error": "<code>", "message": "<text>"}` with 400, 404,
  429 (`Retry-After`), 500, 503.
- Headers: `X-Data-Version`, `Server-Timing`. Search answers cacheable by
  index version and normalised query once measured; id answers a day, as v1.
- Rate limit per IP: 120 a minute to begin with.
- Telemetry as v1: fixed labels and counters only, no query text, coordinates,
  ids or IPs.

## Open points for Brad

| # | Question | Recommendation |
|---|---|---|
| 1 | `properties.geocoding` nested as the spec and Nominatim have it, or flat in `properties` as Photon and Pelias? | Nested, as the spec says. |
| 2 | `autocomplete` on or off by default? | On, as v1 and as the explore page needs; callers geocoding whole addresses pass `autocomplete=false`. |
| 3 | Route name `/v2/search` (Nominatim's word) with `/v2/forward` kept for now? | Yes. |
| 4 | `state_code` and `country_code` today, names when the index holds them? | Yes; country names from a fixed table at once. |
| 5 | `type` values outside the spec's list (`poi`, `postcode`, `building`)? | Yes; the list is open, and `layer` says the same in v2's words. |
