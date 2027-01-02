# Experimental V2 API

[OpenAPI 3.1 definition and example responses](openapi.yaml)

Set `V2` to the origin of a V2 server. These routes run separately from production V1. Features depend on the loaded index and enabled upstream services. The [regional quickstart](../v2/README.md#run-it) runs standalone. For V1-backed features, explicitly pass `--id-index https://geocoder.bradr.dev/id/` or `--division-origin https://geocoder.bradr.dev` to `geocoder-local`.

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
curl "$V2/v2/id/f6477213-e399-495c-ba48-0268ca037582"
```

- Nearby search defaults to address, street and POI within 1 km. Roads use representative points. If dense results cut the search short, `geocoding.radius_searched` gives the covered distance in kilometers.
- `layer=division` asks V1 for the containing division and hierarchy at the original coordinate. Use it alone, omit `radius` and keep `limit=1`. A hard box can exclude the containing division if its center falls outside the box.
- Check `geocoding.id_result`. A `feature` has a point. A `locator` has a bounding box and null geometry, and may lack a display label. Historical IDs and unpaired index versions can yield locators. Unknown IDs return 404.

## Reading a response

Every successful GET returns a GeoJSON FeatureCollection. Search and reverse can return `features: []`. Read `features[i].properties.geocoding` for structured fields. Use `label` for display and `layer` to decide what matched. Keep postal codes and house numbers as strings. Missing fields are omitted. Synthetic streets and postcodes can lack an ID. Coordinates are longitude first and distances are in kilometers.

`geocoding.data_version` and the `X-Data-Version` header identify the answering index build. ID lookups can also include `geocoding.id_index_version`. Keep `geocoding.attribution` and follow the [Overture data attribution guidance](https://docs.overturemaps.org/attribution/) linked by `geocoding.licence`.

Errors are JSON objects with `error` and `message`. Respect `Retry-After` on 429 and 503. Browser requests can use GET without credentials. HEAD omits the response body. OPTIONS preflight returns 204. Other methods return 405.
