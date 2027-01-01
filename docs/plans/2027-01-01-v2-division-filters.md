# Division lookup and hard filters in V2

2027-01-01 · Local prototype follow-up to the [coexistence plan](2027-01-01-v2-coexistence.md). No production data, routing or deployment changes.

## Which question does the caller want to answer?

| Example | Semantics |
| --- | --- |
| `/v2/reverse?lat=42.292&lon=-71.036&layer=division` | Ask V1 about the original coordinate and return its most specific division with the hierarchy. |
| `/v2/reverse?lat=42.292&lon=-71.036&layer=address` | Nearest address point within the search radius. |
| `/v2/search?q=Cambridge&types=locality&bbox=-71.2,42.3,-71,42.5` | Localities whose representative point is inside the box. |
| `/v2/search?q=Main&layer=street,poi&viewbox=-71.2,42.3,-71,42.5` | Prefer streets and POIs on screen. Off-screen results are eligible. |

### Contract

* Forward `layer` accepts a comma list of `division`, `street`, `address`, `poi`, `building` and `postcode`. Omit it for all. A street returned when a house cannot be found remains a street. Address-only queries require a house match.
* Forward `types` accepts raw division subtypes and implies `layer=division`. Supported values are `country`, `dependency`, `region`, `county`, `localadmin`, `locality`, `macrohood`, `neighborhood` (also `neighbourhood`) and `microhood`. The raw subtype appears in `properties.geocoding.category`. The GeocodeJSON `type` can be broader, such as `city` for locality or localadmin. Unknown values, empty lists and combining `types` with other layers return 400.
* On search and reverse, `bbox=west,south,east,north` is an inclusive filter on the **returned point**. West greater than east wraps across the antimeridian. For roads this tests a representative point. For divisions this tests the returned division point, which can be outside a small viewport even when the division contains the requested coordinate. Omit `bbox` to get the containing division regardless of its center. This endpoint does no line or polygon intersection search.
* Forward `viewbox` remains a soft preference. Choose either `viewbox` or `bbox`. With `bbox`, a separate proximity point can rank matches, otherwise the box center supplies proximity. Forward division results expose a GeoJSON feature `bbox` when the record includes a usable land extent. This optional result field is independent of the request filter.
* Ordinary reverse selects one or more nearby point layers from `address,street,poi,building`. Defaults are address, street and POI. The separate `layer=division` mode takes no radius, accepts only limit 1, and returns a single hierarchy. Mixing that mode with a nearest-feature list would make distance ranking ambiguous. It reports `geocoding.source = "v1/reverse"` and the actual V1 build in `geocoding.data_version`. Distance is to the division point in km. Confidence and hierarchy come from V1. No match becomes an empty FeatureCollection. An unavailable service remains an error.
* The prototype Worker uses its existing `V1_ORIGIN` for explicit division requests. A local server requires `--division-origin http://127.0.0.1:PORT` pointing to a V1 server. No origin gives 501. Ordinary point queries never make this subrequest. The ID origin is configured separately on the CLI. Only the coordinates and a fixed debug flag go upstream. The flag lets no-match responses carry the upstream version.

### Why reuse V1?

V2 already reads the two source themes needed for the V1 division product. Its [projection](../../scripts/proto_project_divisions.py) preserves a division point, names, context, subtype and usually a land bbox. The [stamping step](../../scripts/proto_stamp_divisions.py) temporarily uses simplified land polygons and saves short IDs on feature records. Stamps belong to the sampled feature or the street block. They cannot establish the jurisdiction of an arbitrary nearby coordinate.

The V1 code on main at `2dbb080` selects countries, regions, counties and localities with population at least 50,000 that have areas. It uses an R-tree or bbox scan, checks simplified geometry on polygon-enabled shards, resolves ties and builds the hierarchy from ordered lineage when available. It also returns a stable feature identifier within that build, a box, distance to the division point, and an area-based confidence label. Legacy shards use the older bbox approximation. The V2 adapter preserves the semantics of whichever generation answers. Even V1 is an approximation near borders. It does not promise a neighborhood or small town everywhere.

**Suggested build boundary.** Keep one V1 producer for the division reverse shards and one for IDs. Let V2 call either explicitly. This preserves independent monthly promotion and has zero extra lookups on ordinary V2 queries. If the service hop or external dependency becomes costly, reuse the same immutable country shards and reader behind a service binding or in a standalone build with its own storage. Sharing production artifact references directly still requires an agreed retention period. A nearest-feature fallback would silently change the meaning of a successful response.

### Local comparison

Used cached Overture 2026-12-16.0 with the production `scripts/download_divisions_area.sql` projection, both filters true and local paths. The world reverse Parquet contained 51,495 area rows and occupied 117,516,882 bytes. The US polygon shard built with `scripts/build_shards.py` had 4,178 rows and occupied 15,032,320 bytes. These sizes exclude forward search, IDs and other countries' SQLite overhead. A copy with the `has_wkb` flag removed exercised the old lookup against the same rows.

For each of 41 × 51 points, latitude 42.25 + 0.006 × row and longitude −71.24 + 0.006 × column, used the production Rust `Database::reverse_geocode` on the polygon-enabled US shard as reference. Built regional reverse files from the older mixed-release V10 records inside [−71.29, 42.21, −70.88, 42.54] with the original number blocks. Queried V2 defaults at each grid point and repeated the V1 lookup at the returned coordinate. This gives the nearest-feature shortcut the benefit of a complete V1 polygon lookup at the wrong point. Compared the winning GERS ID.

| Method | Same division | Different | No nearby point |
| --- | ---: | ---: | ---: |
| V1 polygon lookup at nearest V2 point | 1,989 | 38 | 64 |
| V1 bbox-only lookup at original point | 1,406 | 685 | 0 |

At 42.292, −71.036 the reference returned Quincy. The nearest V2 address point was in Boston. The new route returned Quincy even when the V2 index lacked reverse files. Among the 1,269 reference locality hits, the closest eligible Massachusetts locality center agreed 846 times. Only 312 had their own center within the ordinary 2 km maximum reverse radius. This is a coastal urban stress test, not a global accuracy estimate or a check of the deployed V1 generation.

### Search cost

The posting pass rejects impossible layers and quantized coordinates, with a separate check on exact result coordinates before deduplication and truncation. Address blocks can span the edge. Check actual units before selecting one. Reverse filters points before counting nearest candidates. The engine still bounds posting and record reads, so strict exclusion does not guarantee exhaustive recall.

On the mixed V10 index, sampled every ninth case starting at zero in `address-eval-cases-v1.json`, submitted text with limit ten. The local box extends 0.02 degrees each way around the target. The deliberately empty box was [−10, −5, −9, −4]. Counts are logical reads, not billable requests or Worker latency.

| 100 queries per variant | Reads p50 / p95 | First address within 50 m |
| --- | ---: | ---: |
| Unfiltered | 25 / 38 | 99 |
| Address only | 21 / 34 | 99 |
| Address only with local box | 21 / 52 | 100 |
| Address only with empty box | 248 / 453 | 0 |

Skipping interpretations that cannot produce the requested layer cut empty-box reads from 43,994 to 25,546. Misses remain expensive. Keep free-form address searches on submit while evaluating typeahead. The four unfiltered frozen suites kept the same ranks and read statistics across 1,690 cases.
