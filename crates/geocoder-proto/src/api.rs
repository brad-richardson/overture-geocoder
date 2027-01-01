//! The HTTP answer for a forward query, shared by the local server and the
//! Worker: the same response shape as `/v2/forward`.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::search::{Index, Query, Storage};
use crate::viewbox::Viewbox;

/// What a request path asks for. The Worker and the local server both
/// decide by this one function, so a route that works in one is not a 404
/// in the other.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Route<'a> {
    /// `/health`
    Health,
    /// `/`: the Worker's comparison page.
    Page,
    /// `/robots.txt`
    Robots,
    /// `/v2/forward` (and `/proto/v2/forward`): the prototype's shape.
    Forward,
    /// `/v2/search`: the contract's shape.
    Search,
    /// `/v2/reverse`
    Reverse,
    /// `/v2/id/<id>`: what follows the prefix, not yet checked.
    Id(&'a str),
    /// `/diag`: the Worker's own measurements.
    Diag,
    /// `/v1/search`, `/v1/reverse`, `/v1/health`, `/v1/id/<id>`: passed to
    /// v1, read only. Holds the path without `/v1`.
    V1(&'a str),
    NotFound,
}

pub fn route(path: &str) -> Route<'_> {
    match path {
        "/health" => Route::Health,
        "/" => Route::Page,
        "/robots.txt" => Route::Robots,
        "/v2/forward" | "/proto/v2/forward" => Route::Forward,
        "/v2/search" => Route::Search,
        "/v2/reverse" => Route::Reverse,
        "/diag" => Route::Diag,
        "/v1/search" | "/v1/reverse" | "/v1/health" => Route::V1(&path[3..]),
        _ => {
            if let Some(id) = path.strip_prefix("/v2/id/") {
                Route::Id(id)
            } else if path.starts_with("/v1/id/") {
                Route::V1(&path[3..])
            } else {
                Route::NotFound
            }
        }
    }
}

/// (status, body, storage reads, storage bytes)
pub async fn forward<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
) -> (u16, Value, u64, u64) {
    forward_as(index, params, None).await
}

/// `GET /v2/search`: the same search, answered in the contract's shape (as
/// reverse and id lookup are). `data_version` names the index.
pub async fn search_answer<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
    data_version: &str,
) -> (u16, Value, u64, u64) {
    forward_as(index, params, Some(data_version)).await
}

/// Validate before letting the Worker apply any diagnostic cache controls.
pub fn supported_parameters(route: Route<'_>, params: &HashMap<String, String>) -> bool {
    params.keys().all(|key| match route {
        Route::Search => matches!(
            key.as_str(),
            "q" | "viewbox" | "proximity" | "lat" | "lon" | "limit" | "autocomplete" | "debug"
        ),
        Route::Reverse => matches!(
            key.as_str(),
            "lat" | "lon" | "limit" | "radius" | "layer" | "debug"
        ),
        Route::Id(_) => false,
        _ => true,
    })
}

async fn forward_as<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
    contract: Option<&str>,
) -> (u16, Value, u64, u64) {
    let Some(text) = params.get("q") else {
        return (
            400,
            json!({"error": "invalid_request", "message": "q is required"}),
            0,
            0,
        );
    };
    // The contract route must never silently drop a filter or use a
    // diagnostic ranking switch. The comparison route retains its knobs.
    if contract.is_some() {
        if text.trim().is_empty() {
            return error(400, "invalid_request", "q must contain text");
        }
        if !supported_parameters(Route::Search, params) {
            return error(400, "invalid_request", "unsupported search parameter");
        }
        if params
            .get("limit")
            .is_some_and(|s| !matches!(s.parse::<usize>(), Ok(1..=40)))
        {
            return error(400, "invalid_request", "limit must be between 1 and 40");
        }
        if params
            .get("autocomplete")
            .is_some_and(|s| !matches!(s.as_str(), "true" | "false" | "1" | "0"))
        {
            return error(
                400,
                "invalid_request",
                "autocomplete must be true, false, 1 or 0",
            );
        }
    }
    let viewbox = match params.get("viewbox") {
        None => None,
        Some(_) if params.contains_key("proximity") => {
            return error(400, "invalid_request", "use either viewbox or proximity");
        }
        Some(raw) => {
            let Some(bounds) = Viewbox::parse(raw) else {
                return error(400, "invalid_request", "viewbox must be west,south,east,north with valid coordinates and positive area");
            };
            Some(bounds)
        }
    };
    let pair = |lon: &str, lat: &str| {
        let lon = lon.trim().parse::<f64>().ok()?;
        let lat = lat.trim().parse::<f64>().ok()?;
        ((-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat)).then_some((lon, lat))
    };
    let proximity = match (
        params.get("lon"),
        params.get("lat"),
        params.get("proximity"),
    ) {
        (None, None, None) => None,
        (None, None, Some(raw)) => match raw.split_once(',').and_then(|(x, y)| pair(x, y)) {
            Some(point) => Some(point),
            None => {
                return error(
                    400,
                    "invalid_request",
                    "proximity must be longitude,latitude",
                )
            }
        },
        (Some(lon), Some(lat), None) if viewbox.is_none() => match pair(lon, lat) {
            Some(point) => Some(point),
            None => return error(400, "invalid_request", "invalid longitude or latitude"),
        },
        _ => {
            return error(
                400,
                "invalid_request",
                "use a lat/lon pair, proximity or viewbox",
            )
        }
    };
    let query = Query {
        text,
        proximity: viewbox.map(Viewbox::center).or(proximity),
        viewbox,
        autocomplete: params
            .get("autocomplete")
            .is_none_or(|value| !matches!(value.as_str(), "false" | "0")),
        limit: params
            .get("limit")
            .and_then(|value| value.parse().ok())
            .unwrap_or(10usize)
            .clamp(1, if contract.is_some() { 40 } else { 50 }),
    };
    // `ahead=N`: read the records of the first N finalists in one round, in
    // the passes after the strict one; `ahead_strict=1`: in the strict pass too.
    if let Some(finalists) = params.get("ahead").and_then(|value| value.parse().ok()) {
        let strict_too = params.get("ahead_strict").is_some_and(|value| value == "1");
        index.set_record_ahead(std::cmp::min(finalists, 80), strict_too);
    }
    // `pointers=0`: find house numbers through each street's record, as an
    // index without `pointers.bin` does.
    if params.get("pointers").is_some_and(|value| value == "0") {
        index.set_numbers_ahead(false);
    }
    index.set_give_up(
        params
            .get("give_up")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
    );
    // `together=0`: reads that do not depend on each other go out one
    // after the other, as before (to time the difference; same answers).
    index.set_together(params.get("together").is_none_or(|value| value != "0"));
    // `numbers_first=3`: the house numbers of the three best address
    // streets are read first, the others only if none has the number.
    index.set_numbers_first(
        params
            .get("numbers_first")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0),
    );
    // `stand_in=0`: an address street whose numbers do not include the one
    // asked for is not offered as a street.
    index.set_stand_in(params.get("stand_in").is_none_or(|value| value != "0"));
    // `written=0`: the query is read only as typed (no short street types
    // written out, no postcode left out, no Japanese reordering).
    index.set_written(params.get("written").is_none_or(|value| value != "0"));
    // `empty_retry=0`: a word being typed that finds nothing is not tried
    // the wider way before the typo passes.
    index.set_empty_retry(params.get("empty_retry").is_none_or(|value| value != "0"));
    // `typing_power` (2 is the order before), `typing_cover`: the typeahead
    // order (see `Index`).
    index.set_typing_order(
        params
            .get("typing_power")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.5),
        params
            .get("typing_cover")
            .and_then(|value| value.parse().ok())
            .unwrap_or(0.0),
    );
    index.set_ordinals(params.get("ordinals").is_none_or(|value| value != "0"));
    // Two neighbouring words of a name read as one ("anne frank huis" for
    // "Anne Frankhuis"), only when the query as written finds nothing. On
    // unless `joined=0`; what it costs and why it is on:
    // docs/plans/2026-12-24-v2-what-works-today.md.
    index.set_joined(params.get("joined").is_none_or(|value| value != "0"));
    // `completions=0|1|2`: how a word being typed uses the dictionary's
    // words that begin with it (see `Index::completions`).
    index.set_completions(
        params
            .get("completions")
            .and_then(|value| value.parse().ok())
            .unwrap_or(1),
    );
    if params.get("names").is_some_and(|value| value == "0") {
        index.set_names(false);
    }
    index.take_stats();
    index.take_rounds();
    // `read_trace=1`: list every read in the answer (a measurement).
    if params.get("read_trace").is_some_and(|value| value == "1") {
        index.trace_reads();
    }
    let result = index.search(&query).await;
    let read_trace = index.take_read_trace();
    let (reads, bytes) = index.take_stats();
    let rounds = index.take_rounds();
    let breakdown: serde_json::Map<String, Value> = index
        .take_breakdown()
        .into_iter()
        .map(|(what, (reads, bytes))| (what, json!([reads, bytes])))
        .collect();
    let hits = match result {
        Ok(hits) => hits,
        // The client went away: 499 as nginx names it; nobody reads it.
        Err(message) if index.was_stopped() => {
            return (
                499,
                json!({"error": "client_closed_request", "message": message}),
                reads,
                bytes,
            )
        }
        Err(message) => {
            return (
                503,
                json!({"error": "storage_unavailable", "message": message}),
                reads,
                bytes,
            )
        }
    };
    if let Some(data_version) = contract {
        let features = hits
            .iter()
            .map(|hit| {
                let found = Found {
                    id: hit.id.clone(),
                    name: hit.name.clone(),
                    // A street standing in for an address is a street.
                    kind: if hit.category == "street" && hit.kind == "address" {
                        "street".to_string()
                    } else {
                        hit.kind.clone()
                    },
                    category: hit.category.clone(),
                    brand: hit.brand.clone(),
                    locality: hit.locality.clone(),
                    region: hit.region.clone(),
                    country: hit.country.clone(),
                    postcode: hit.postcode.clone(),
                    housenumber: hit.housenumber.clone(),
                    unit: hit.unit.clone(),
                    street: hit.street.clone(),
                    lat: hit.lat,
                    lon: hit.lon,
                    distance_m: hit.distance_km.unwrap_or(0.0) * 1000.0,
                };
                let mut one = feature(&found, hit.distance_km.is_some());
                one["properties"]["geocoding"]["match"] = json!(hit.match_kind);
                one
            })
            .collect();
        let mut asked =
            json!({"text": text, "limit": query.limit, "autocomplete": query.autocomplete});
        if let Some((lon, lat)) = query.proximity {
            asked["lon"] = json!(lon);
            asked["lat"] = json!(lat);
        }
        if let Some(viewbox) = viewbox {
            asked["viewbox"] = json!(viewbox.bounds());
        }
        let mut body = collection(features, asked, data_version);
        if params.get("debug").is_some_and(|value| value == "1") {
            body["debug"] = json!({"reads": reads, "bytes": bytes, "rounds": rounds,
                "storage": breakdown, "pass_reads": index.pass_reads(),
                "answered_by": if index.name_answer() { "name table" } else { "search" }});
        }
        return (200, body, reads, bytes);
    }
    let features: Vec<Value> = hits
        .iter()
        .map(|hit| {
            let mut feature = json!({
                "type": "Feature",
                // A street known only from its addresses has no id of its own.
                // Nor has a postcode.
                "id": if hit.id.starts_with("street:") || hit.id.contains(":postcode:") {
                    Value::Null
                } else {
                    json!(hit.id)
                },
                "geometry": {"type": "Point", "coordinates": [hit.lon, hit.lat]},
                "properties": {
                    "name": hit.name,
                    "feature_type": if hit.kind == "division" { hit.category.as_str() } else { hit.kind.as_str() },
                    "category": hit.category,
                    "brand": hit.brand,
                    "locality": hit.locality,
                    "region": hit.region,
                    "country": hit.country,
                    "relevance": hit.score,
                    "distance_km": hit.distance_km,
                    "match": hit.match_kind,
                },
            });
            if !hit.postcode.is_empty() {
                feature["properties"]["postcode"] = json!(hit.postcode);
            }
            feature
        })
        .collect();
    let mut body = json!({"type": "FeatureCollection", "features": features,
               "metadata": {"mode": "text", "engine": "proto", "storage": breakdown, "rounds": rounds, "pass_reads": index.pass_reads(),
                            "answered_by": if index.name_answer() { "name table" } else { "search" }}});
    if !read_trace.is_empty() {
        body["metadata"]["read_trace"] = json!(read_trace);
    }
    (200, body, reads, bytes)
}

// ---------------------------------------------------------------------------
// Reverse and id lookup, in the shape of the v2 contract draft: a GeoJSON
// FeatureCollection in the GeocodeJSON form. A field the index cannot fill
// is left out, never written as null.

use crate::reverse::{self, Found, Layers, ReverseQuery, ReverseTables};

const GEOCODEJSON_VERSION: &str = "0.1.0";

fn error(status: u16, code: &str, message: &str) -> (u16, Value, u64, u64) {
    (status, json!({"error": code, "message": message}), 0, 0)
}

/// The spec's `type` and v2's `layer` for a record.
fn type_and_layer(found: &Found) -> (&'static str, &'static str) {
    match found.kind.as_str() {
        "address" => ("house", "address"),
        "unnumbered" => ("address", "address"),
        "street" => ("street", "street"),
        "building" => ("building", "building"),
        "postcode" => ("postcode", "postcode"),
        "division" => (
            match found.category.as_str() {
                "country" | "dependency" => "country",
                "region" | "macroregion" => "region",
                "county" | "macrocounty" => "county",
                "locality" | "localadmin" => "city",
                "neighborhood" | "macrohood" | "microhood" => "district",
                _ => "locality",
            },
            "division",
        ),
        _ => ("poi", "poi"),
    }
}

/// The Overture id of a record, if it has one of its own. A street known
/// only from its addresses has none, nor has a postcode.
fn overture_id(id: &str) -> Option<&str> {
    let id = id.strip_prefix("base:").unwrap_or(id);
    (!id.starts_with("street:") && !id.starts_with("n:") && !id.contains(":postcode:"))
        .then_some(id)
}

/// One feature in the contract's shape.
pub fn feature(found: &Found, with_distance: bool) -> Value {
    let (kind, layer) = type_and_layer(found);
    let mut geocoding = serde_json::Map::new();
    geocoding.insert("type".into(), json!(kind));
    let mut label = found.name.clone();
    // A division's locality field holds the words it is found by, not a
    // place name: it is not shown.
    let locality = if layer == "division" {
        ""
    } else {
        found.locality.as_str()
    };
    let place = [found.postcode.as_str(), locality]
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    for part in [place.as_str(), found.country.as_str()] {
        if !part.is_empty() && part != found.name {
            if !label.is_empty() {
                label.push_str(", ");
            }
            label.push_str(part);
        }
    }
    geocoding.insert("label".into(), json!(label));
    geocoding.insert("name".into(), json!(found.name));
    let mut text = |key: &str, value: &str| {
        if !value.is_empty() {
            geocoding.insert(key.into(), json!(value));
        }
    };
    text("housenumber", &found.housenumber);
    text("unit", &found.unit);
    text("street", &found.street);
    text("postcode", &found.postcode);
    text("city", locality);
    text("state_code", &found.region);
    text("country_code", &found.country);
    if let Some(id) = overture_id(&found.id) {
        geocoding.insert("id".into(), json!(id));
    }
    geocoding.insert("layer".into(), json!(layer));
    if layer != "address" {
        if !found.category.is_empty() {
            geocoding.insert("category".into(), json!(found.category));
        }
        if !found.brand.is_empty() && layer == "poi" {
            geocoding.insert("brand".into(), json!(found.brand));
        }
    }
    if with_distance {
        geocoding.insert(
            "distance".into(),
            // Kilometres, to the centimetre.
            json!((found.distance_m * 100.0).round() / 100_000.0),
        );
    }
    let mut feature = json!({
        "type": "Feature",
        "geometry": {"type": "Point", "coordinates": [found.lon, found.lat]},
        "properties": {"geocoding": Value::Object(geocoding)},
    });
    if let Some(id) = overture_id(&found.id) {
        feature["id"] = json!(id);
    }
    feature
}

fn collection(features: Vec<Value>, query: Value, data_version: &str) -> Value {
    json!({
        "type": "FeatureCollection",
        "geocoding": {
            "version": GEOCODEJSON_VERSION,
            "query": query,
            "data_version": data_version,
        },
        "features": features,
    })
}

/// `GET /v2/reverse?lat=&lon=[&limit=&radius=&layer=&debug=1]`. Nothing
/// near is an empty collection, not an error.
pub async fn reverse_answer<S: Storage>(
    storage: &S,
    tables: Option<&ReverseTables>,
    params: &HashMap<String, String>,
    data_version: &str,
) -> (u16, Value, u64, u64) {
    if !supported_parameters(Route::Reverse, params) {
        return error(400, "invalid_request", "unsupported reverse parameter");
    }
    let number = |name: &str| params.get(name).map(|value| value.trim().parse::<f64>());
    let lat = match number("lat") {
        Some(Ok(lat)) if (-90.0..=90.0).contains(&lat) => lat,
        Some(Ok(_)) => return error(400, "invalid_request", "lat must be between -90 and 90"),
        _ => {
            return error(
                400,
                "invalid_request",
                "lat is required and must be a number",
            )
        }
    };
    let lon = match number("lon") {
        Some(Ok(lon)) if (-180.0..=180.0).contains(&lon) => lon,
        Some(Ok(_)) => return error(400, "invalid_request", "lon must be between -180 and 180"),
        _ => {
            return error(
                400,
                "invalid_request",
                "lon is required and must be a number",
            )
        }
    };
    let limit = match params.get("limit").map(|value| value.parse::<usize>()) {
        None => 1,
        Some(Ok(limit)) if (1..=10).contains(&limit) => limit,
        Some(_) => return error(400, "invalid_request", "limit must be between 1 and 10"),
    };
    // Kilometres, as Photon's.
    let radius_m = match number("radius") {
        None => reverse::DEFAULT_RADIUS_M,
        Some(Ok(km)) if km > 0.0 && km * 1000.0 <= reverse::MAX_RADIUS_M => km * 1000.0,
        Some(_) => {
            return error(
                400,
                "invalid_request",
                "radius is in km, above 0 and at most 2",
            )
        }
    };
    let layers = match params.get("layer") {
        None => Layers::DEFAULT,
        Some(list) => match Layers::parse(list) {
            Some(layers) => layers,
            None => {
                return error(
                    400,
                    "invalid_request",
                    "layer is a comma list of address, street, poi, building",
                )
            }
        },
    };
    let Some(tables) = tables else {
        return error(
            503,
            "reverse_unavailable",
            "this index has no reverse files",
        );
    };
    let query = ReverseQuery {
        lat,
        lon,
        limit,
        radius_m,
        layers,
    };
    match reverse::reverse(storage, tables, &query).await {
        Ok((found, stats)) => {
            let features = found.iter().map(|one| feature(one, true)).collect();
            let mut body = collection(
                features,
                json!({"lat": lat, "lon": lon, "limit": limit, "radius": radius_m / 1000.0}),
                data_version,
            );
            // A dense place can end the search before the radius asked for.
            if !stats.certain {
                body["geocoding"]["radius_searched"] = json!((stats.searched_m).round() / 1000.0);
            }
            if params.get("debug").is_some_and(|value| value == "1") {
                body["debug"] = json!({"reads": stats.reads, "bytes": stats.bytes,
                    "rounds": stats.rounds, "certain": stats.certain});
            }
            (200, body, stats.reads, stats.bytes)
        }
        Err(message) => (
            503,
            json!({"error": "storage_unavailable", "message": message}),
            0,
            0,
        ),
    }
}

fn canonical_id(id: &str) -> String {
    let compact = id.replace('-', "");
    if compact.len() == 32 && compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        let h = compact.to_ascii_lowercase();
        return format!(
            "{}-{}-{}-{}-{}",
            &h[..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..]
        );
    }
    id.to_owned()
}

/// Whether a path segment can be an Overture id: letters, digits and "-".
pub fn plausible_id(id: &str) -> bool {
    (2..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// Never search a different release for an ID. A V1 cache hit can outlive
/// the active index, and historical IDs are intentionally locator-only.
pub fn can_enrich_id(v1: &Value, expected: Option<&str>) -> bool {
    expected.is_some_and(|v| !v.is_empty() && Some(v) == v1["data_version"].as_str())
        && v1["exists_in_current_release"] == true
}

/// `GET /v2/id/:id`, from what v1's id index says of the id (`v1`: the body
/// of v1's `/id/` answer). If v2's index holds the record it is found by
/// position and answered whole; otherwise the answer has what v1's index
/// holds and nothing else.
pub async fn id_answer<S: Storage>(
    storage: &S,
    tables: Option<&ReverseTables>,
    id: &str,
    v1: &Value,
    data_version: &str,
    expected_id_version: Option<&str>,
) -> (u16, Value, u64, u64) {
    let corner = |name: &str| v1["bbox"][name].as_f64();
    let (Some(west), Some(south), Some(east), Some(north)) = (
        corner("xmin"),
        corner("ymin"),
        corner("xmax"),
        corner("ymax"),
    ) else {
        return error(
            502,
            "id_index_unreadable",
            "the id index answered without a box",
        );
    };
    let (mut reads, mut bytes) = (0, 0);
    let mut held: Option<Found> = None;
    // A release pin at build time cannot prevent cached or fallback V1
    // responses from a different generation. Retain their locator only.
    let aligned = can_enrich_id(v1, expected_id_version);
    let canonical = canonical_id(id);
    if !v1["id"]
        .as_str()
        .is_some_and(|value| canonical_id(value) == canonical)
        || !(-180.0..=180.0).contains(&west)
        || !(-180.0..=180.0).contains(&east)
        || !(-90.0..=90.0).contains(&south)
        || !(south..=90.0).contains(&north)
    {
        return error(502, "id_index_unreadable", "unexpected id or invalid bbox");
    }
    if let Some(tables) = tables.filter(|_| aligned) {
        match reverse::by_id(
            storage,
            tables,
            &canonical,
            (south + north) / 2.0,
            if west <= east {
                (west + east) / 2.0
            } else {
                ((west + east) / 2.0).rem_euclid(360.0) - 180.0
            },
        )
        .await
        {
            Ok((found, stats)) => {
                held = found;
                reads = stats.reads;
                bytes = stats.bytes;
            }
            Err(message) => {
                return (
                    503,
                    json!({"error": "storage_unavailable", "message": message}),
                    0,
                    0,
                )
            }
        }
    }
    let mut one = match &held {
        Some(found) => feature(found, false),
        None => json!({
            "type": "Feature",
            "id": canonical,
            "geometry": Value::Null,
            "properties": {"geocoding": {"id": canonical}},
        }),
    };
    one["bbox"] = json!([west, south, east, north]);
    // What the id index knows of the id in Overture's own terms.
    for (ours, theirs) in [
        ("overture_type", "feature_type"),
        ("overture_theme", "theme"),
        ("last_seen_release", "last_seen_release"),
        ("overture_path", "overture_path"),
        ("exists_in_current_release", "exists_in_current_release"),
    ] {
        if !v1[theirs].is_null() {
            one["properties"]["geocoding"][ours] = v1[theirs].clone();
        }
    }
    let mut body = collection(vec![one], json!({"id": id}), data_version);
    if let Some(version) = v1["data_version"].as_str() {
        body["geocoding"]["id_index_version"] = json!(version);
    }
    body["geocoding"]["id_result"] = json!(if held.is_some() { "feature" } else { "locator" });
    (200, body, reads, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_route_of_the_contract_is_known() {
        assert_eq!(route("/v2/search"), Route::Search);
        assert_eq!(route("/v2/forward"), Route::Forward);
        assert_eq!(route("/proto/v2/forward"), Route::Forward);
        assert_eq!(route("/v2/reverse"), Route::Reverse);
        assert_eq!(route("/v2/id/abc-123"), Route::Id("abc-123"));
        assert_eq!(route("/v2/id/"), Route::Id(""));
        assert_eq!(route("/health"), Route::Health);
        assert_eq!(route("/"), Route::Page);
        assert_eq!(route("/robots.txt"), Route::Robots);
        assert_eq!(route("/diag"), Route::Diag);
        assert_eq!(route("/v1/search"), Route::V1("/search"));
        assert_eq!(route("/v1/id/abc"), Route::V1("/id/abc"));
    }

    #[test]
    fn anything_else_is_not_found() {
        for path in [
            "/v2",
            "/v2/",
            "/v2/id",
            "/v2/reverse/",
            "/v2/search/x",
            "/v3/search",
            "/search",
            "/reverse",
            "/id/abc",
            "/v1",
            "/v1/",
            "/v1/other",
            "/v2/Reverse",
            "",
        ] {
            assert_eq!(route(path), Route::NotFound, "{path}");
        }
    }

    #[test]
    fn ids_are_letters_digits_and_hyphens() {
        assert!(plausible_id("b1b2fb22-cf31-41b2-8b2c-42b200633bcc"));
        for id in ["", "a", "a/b", "a b", "../x", "a%2fb", &"a".repeat(65)] {
            assert!(!plausible_id(id), "{id}");
        }
    }
}
