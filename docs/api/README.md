# Experimental V2 API

[OpenAPI 3.1 definition and example responses](openapi.yaml)

Set `V2` to the origin of a V2 server. These routes run separately from production V1. Features depend on the loaded index and enabled upstream services. The [regional quickstart](../v2/README.md#run-it) runs standalone. For V1-backed features, explicitly pass `--id-index https://geocoder.bradr.dev/id/` or `--division-origin https://geocoder.bradr.dev` to `geocoder-local`.

## Data credits and reuse

Keep a visible credit with results, including suggestions. Start with
© [OpenStreetMap contributors](https://www.openstreetmap.org/copyright),
[Overture Maps Foundation](https://docs.overturemaps.org/attribution/).
See the [source credits and reuse checklist](../v2/DATA-LICENSES.md)
for additional notices and country-specific conditions. A geocoding
match does not establish postal deliverability. For Australian G-NAF
addresses, [verify delivery independently before use for mailing](https://data.gov.au/data/dataset/19432f89-dc3a-4ef3-b943-5326ef1dbecc/resource/9a8f6baa-f790-49a0-84b1-3cb39a6a1b88/download/fact-sheet-open-g-naf-use-restriction.pdf).

**[Foursquare OS Places notice](https://opensource.foursquare.com/places-notice-txt/)** ·
[Apache 2.0](https://www.apache.org/licenses/LICENSE-2.0.txt) ·
[CDLA Permissive 2.0](https://cdla.dev/permissive-2-0/).
V2 transforms place data by selecting fields, normalizing names, rounding
positions and adding locality and ranking information. Include the
[applicable notice and license copies](../v2/DATA-LICENSES.md#places-and-redistribution)
when distributing data or publishing your own API documentation.

## While typing and on submit

```sh
V2=http://127.0.0.1:8798
curl -G "$V2/v2/autocomplete" --data-urlencode 'q=Amst' -d 'limit=5'
curl -G "$V2/v2/search" --data-urlencode 'q=Keizersgracht 109 Amsterdam' \
  -d 'layer=address'
```

Use **`/v2/autocomplete` while typing** (default 5, maximum 10). The response reports `geocoding.mode=suggest`. Suggestions cover divisions, major roads and selected POIs. Prominent divisions include aliases. Short prefixes use a limited candidate list, so a local filter can remove every candidate even if the full index contains a match. Debounce requests and discard stale responses. If this index lacks suggestions the route returns HTTP 501 with `autocomplete_disabled`. A storage failure returns 503.

Use **`/v2/search` on submit** (default 10, maximum 40). Always allow submission, even after an empty suggestion list. This runs full search (`geocoding.mode=search`), including addresses, postcodes, buildings and less prominent places. Use `layer=address` to exclude street fallbacks.

Clients using the earlier experimental default for typing should change paths. On `/v2/search` the deprecated `autocomplete=true` or `1` selects suggestions with the same limits and errors as `/v2/autocomplete`. False or `0` is equivalent to omitting the flag. The dedicated route rejects this flag. Both paths share the filters below.

Send `q` as nonblank text with at most 200 Unicode characters and 24 normalized search terms. Unspaced scripts may produce several overlapping terms per word. Send each parameter once. Use comma-separated lists for layers and division subtypes. Unsupported parameters such as `lang` and `countrycode` return HTTP 400.

## Request limits

The V2 Worker configuration in this checkout gives typing and submission separate allowances. A running deployment can use different settings.

| Requests | Default allowance per IP per minute |
|---|---:|
| `/v2/autocomplete` and the `/v2/search?autocomplete=true` or `1` aliases, combined | 240 |
| Submitted search, reverse and ID lookup, combined | 60 |

These [Cloudflare limits](https://developers.cloudflare.com/workers/runtime-apis/bindings/rate-limit/) are approximate and local to each serving location. People on a shared connection can share an allowance. Requests that reach the Worker can count even if the browser cancels them.

Start with a 250 ms debounce. On HTTP 429, pause requests in the affected group for the number of seconds in `Retry-After`. If suggestions are limited, keep the submit button enabled and send a normal `/v2/search` on Enter. Avoid issuing full searches on each keystroke.

The experimental Worker allows eight submitted searches per isolate.
Four can continue past 100 logical reads at a time. A submitted search
has a 20-second processing budget including table wait. The Worker
returns HTTP 503 with `search_busy` or `search_timeout` and `Retry-After: 1`
when these limits prevent a complete answer. Respect the delay and
limit retries. Autocomplete and reverse do not consume these slots.

The Worker records [operational counters](../v2/monitoring.md) including
latency, result counts and coarse request categories. It excludes query
text, coordinates, IDs, IP addresses and query hashes from those counters.

## Location and filters

```sh
curl -G "$V2/v2/search" --data-urlencode 'q=Cambridge' \
  -d 'types=locality' -d 'bbox=-71.2,42.3,-71,42.5'
curl -G "$V2/v2/search" --data-urlencode 'q=Main' -d 'layer=street,poi' \
  -d 'viewbox=-71.2,42.3,-71,42.5'
```

- Omit location hints for global ranking. For a soft preference, choose `proximity=longitude,latitude`, the `lat` and `lon` pair, or `viewbox`.
- Use `bbox` for a hard filter. You can also pass a ranking point. Otherwise the box center supplies the point. Choose either `viewbox` or `bbox`.
- Both boxes use west,south,east,north in degrees and require positive area. West greater than east crosses the antimeridian. A hard box includes its edges and checks the **returned point**. Roads and divisions can intersect the box yet have their representative point outside it.
- `types` implies `layer=division`. Compare the raw subtype in `category` with the broader `type` field. For example, a locality can have type `city`.

## Nearby points, divisions and IDs

```sh
curl "$V2/v2/reverse?lat=42.292&lon=-71.036&layer=address,street&radius=0.5"
curl "$V2/v2/reverse?lat=42.292&lon=-71.036&layer=division"
curl "$V2/v2/id/62da5209-0a74-48da-a664-da979f5c8879"
```

- Nearby search defaults to address, street and POI within 1 km. Roads use representative points. If dense results cut the search short, `geocoding.radius_searched` gives the covered distance in kilometers.
- `layer=division` asks V1 for the containing division and hierarchy at the original coordinate. Use it alone, omit `radius` and keep `limit=1`. A hard box can exclude the containing division if its center falls outside the box.
- Check `geocoding.id_result`. A `feature` has a point. A `locator` has a bounding box and null geometry, and may lack a display label. Historical IDs and unpaired index versions can yield locators. Unknown IDs return 404.

## Reading a response

Each successful API GET returns a GeoJSON FeatureCollection. An empty
`features` array is a successful search with no matches. Keep the original
parameters for replay. The `geocoding.query` summary can include a derived
ranking center alongside a box and can omit default layers.

For each point, read `features[i].properties.geocoding`. Use `label` for
display and `layer` to decide what matched. Coordinates are longitude first.
Optional values are omitted. Keep house numbers, units and postal codes as
strings. An address can lack a number. Synthetic streets and postcodes can
lack an ID.

| Forward `match` | What a client should expect |
| --- | --- |
| `prefix` | A suggestion can match an alias. Always allow full submission. |
| `strict` | The first search pass succeeded. Normalization and alternate address readings still apply. Check the requested house and unit. |
| `one_typo` | Approximate spelling contributed to retrieval. |
| `ignored_locality` | The fallback relaxed place matching. Even an address result can be in a different town. Show the returned city and ask for confirmation when it matters. |

Treat the strategy as an explanation of retrieval. There is no calibrated
forward confidence score. `layer=address` excludes street fallbacks. Use
`bbox` when the point must be within a known area. A reverse division's
`distance` measures kilometers to its representative point even when the
division contains the query. Its `confidence` is a V1 heuristic. The hierarchy
can include the returned division itself, followed by its parents.

### Versions and identity

`geocoding.version` identifies the envelope format. The API major version
is in the path. `X-Data-Version` matches `geocoding.data_version`.
The local server uses the index directory name, percent-encodes spaces,
non-ASCII bytes, controls and literal percent signs, and uses `local` if
there is no final component. Use distinct directory names for comparisons.

| Request | Meaning of `data_version` |
| --- | --- |
| Search, autocomplete, nearby reverse | Selected V2 index generation |
| Administrative reverse | Answering V1 build, with `source=v1/reverse` |
| ID | Selected V2 generation, even for a registry-only locator. Use `id_index_version` for the registry build and the feature's `last_seen_release` for its last Overture release when present. |

An ID from search can resolve to a locator even if the registry reports
`exists_in_current_release=true`. Check for null geometry. A returned bbox
can describe a single point and must have positive area before reuse as a
query box. Never assume a locator supplies a new point or a label.

Preserve `geocoding.attribution` and follow the [Overture attribution
guidance](https://docs.overturemaps.org/attribution/) linked by
`geocoding.licence`. Allow new optional fields and matching strategies.
Ranking, labels and result availability can change on a data or reader update.

### Python and JavaScript

The repository's Python and JavaScript packages target V1. Changing the
base URL alone can produce an empty result or a rejected request. These
examples read the V2 envelope directly on the experimental host.

```python
import json
from urllib.parse import urlencode
from urllib.request import Request, urlopen

params = urlencode({"q": "Keizersgracht 109 Amsterdam", "layer": "address"})
request = Request("https://geocoder-v2.bradr.dev/v2/search?" + params,
                  headers={"User-Agent": "GeocoderExample/1.0"})
with urlopen(request, timeout=25) as response:
    data = json.load(response)
for feature in data["features"]:
    address = feature["properties"]["geocoding"]
    print(address["label"], address["match"], address.get("unit"))
print(data["geocoding"]["attribution"])
```

```js
const url = new URL("https://geocoder-v2.bradr.dev/v2/id/62da5209-0a74-48da-a664-da979f5c8879");
const response = await fetch(url);
if (!response.ok) throw new Error(`ID lookup failed (${response.status})`);
const data = await response.json();
const feature = data.features[0];
if (feature.geometry === null) {
  console.log("Locator", feature.id, feature.bbox);
} else {
  console.log(feature.properties.geocoding.label, feature.geometry.coordinates);
}
console.log(data.geocoding.attribution);
```

### Errors and retries

API errors include a machine-readable `error` code and a human-readable
`message`. Branch on HTTP status and code. Allow an unfamiliar code or an
upstream failure without a JSON body. Never treat an error as an empty hit list.

| Status | Handling |
| --- | --- |
| 400, 405 | Correct the parameters or method before resubmitting. |
| 404 | Check the route or handle an unknown ID. |
| 429 | Pause requests in that quota group for `Retry-After` seconds. |
| 501 | The deployment lacks that capability. Disable it or offer full search if suggestions are unavailable. |
| 502 | The upstream service failed or returned an invalid record. |
| 503 | Storage or capacity can be unavailable. `search_busy` and `search_timeout` also return this status. Wait at least `Retry-After` seconds and bound retries. |

Browser clients can read `X-Data-Version` and `Retry-After` cross-origin
without credentials. HEAD omits the body. OPTIONS preflight returns 204.
Other methods return 405.

## Check the contract locally

With the [CI Python dependencies](../../.github/workflows/ci.yml) installed
(including `jsonschema==4.25.1`), run `pytest tests/test_proto_openapi.py`
from the repository root to check examples and invalid responses offline.
Run `cargo test -p geocoder-proto --test contract` in `crates/` to check
the implementation with local fixtures.
