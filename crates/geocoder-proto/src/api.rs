//! V2 HTTP request validation and results shared by the local server and Worker.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::search::{Hit, Index, Query, Storage};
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
    /// `/v2/autocomplete`: selective prefix suggestions.
    Autocomplete,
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
        "/v2/autocomplete" => Route::Autocomplete,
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

impl Route<'_> {
    pub fn is_contract(self) -> bool {
        matches!(
            self,
            Self::Search | Self::Autocomplete | Self::Reverse | Self::Id(_)
        )
    }

    /// Keep the explicit old switch as an alias. Route it before opening
    /// the large search tables, just like a direct autocomplete request.
    pub fn suggestions(self, params: &HashMap<String, String>) -> bool {
        self.suggestion_mode(params.get("autocomplete").map(String::as_str))
    }

    /// The Worker also needs this decision before validating the query.
    pub fn suggestion_mode(self, flag: Option<&str>) -> bool {
        self == Self::Autocomplete || (self == Self::Search && matches!(flag, Some("true" | "1")))
    }

    /// The browser comparison and V1 proxy belong to the trial deployment.
    pub fn enabled(self, diagnostics: bool) -> bool {
        self.is_contract()
            || matches!(self, Self::Health | Self::Robots)
            || (diagnostics && self != Self::NotFound)
    }
}

/// Parse the URL once. A map alone would silently discard repeated filters.
/// Check the public request before loading an index or contacting V1.
pub fn parameters<'a>(
    route: Route<'_>,
    pairs: impl IntoIterator<Item = (std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>)>,
    diagnostics: bool,
) -> Result<HashMap<String, String>, &'static str> {
    let mut params = HashMap::new();
    for (key, value) in pairs {
        if params
            .insert(key.into_owned(), value.into_owned())
            .is_some()
            && route.is_contract()
        {
            return Err("each parameter may appear only once");
        }
    }
    if !supported_parameters(route, &params)
        || (route.is_contract() && params.contains_key("debug") && !diagnostics)
    {
        return Err("unsupported parameter");
    }
    if route.is_contract()
        && params
            .get("debug")
            .is_some_and(|s| !matches!(s.as_str(), "0" | "1"))
    {
        return Err("debug must be 0 or 1");
    }
    if matches!(route, Route::Search | Route::Autocomplete) {
        parse_query(route, &params)?;
    }
    Ok(params)
}

fn validate_text(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() {
        return Err("q must contain text");
    }
    if text.chars().count() > 200 {
        return Err("q must contain at most 200 characters");
    }
    // This tokenizer is independent of the index loaded in the isolate.
    if crate::text::tokens_as_written(text).len() > 24 {
        return Err("q must contain at most 24 search terms");
    }
    Ok(())
}

/// Keep browser-visible semantics identical in both HTTP adapters. Versions
/// come from the answering collection, including the V1 division adapter.
pub fn response_headers(status: u16, body: &Value) -> Vec<(&'static str, &str)> {
    const METHODS: &str = "GET, HEAD, OPTIONS";
    let mut headers = vec![
        ("Access-Control-Allow-Origin", "*"),
        (
            "Access-Control-Expose-Headers",
            "X-Data-Version, Retry-After",
        ),
        ("Cache-Control", "no-store"),
    ];
    if status == 204 {
        headers.extend([
            ("Access-Control-Allow-Methods", METHODS),
            ("Access-Control-Allow-Headers", "Accept, Content-Type"),
            ("Access-Control-Max-Age", "86400"),
        ]);
        return headers;
    }
    let kind = if body["type"] == "FeatureCollection" {
        "application/geo+json; charset=utf-8"
    } else {
        "application/json; charset=utf-8"
    };
    headers.push(("Content-Type", kind));
    if let Some(version) = body["geocoding"]["data_version"].as_str() {
        if !version.is_empty() && version.bytes().all(|b| b.is_ascii_graphic()) {
            headers.push(("X-Data-Version", version));
        }
    }
    match status {
        405 => headers.push(("Allow", METHODS)),
        429 => headers.push(("Retry-After", "60")),
        503 => headers.push(("Retry-After", "1")),
        _ => {}
    }
    headers
}

/// (status, body, storage reads, storage bytes)
pub async fn forward<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
) -> (u16, Value, u64, u64) {
    forward_as(index, params, None).await
}

/// Submitted search. The HTTP adapters dispatch the legacy suggestion
/// flag earlier so it can share the same cache as the dedicated endpoint.
pub async fn search_answer<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
    data_version: &str,
) -> (u16, Value, u64, u64) {
    if Route::Search.suggestions(params) {
        return autocomplete_answer(
            index.storage(),
            &crate::suggest::Cache::default(),
            params,
            data_version,
        )
        .await;
    }
    forward_as(index, params, Some(data_version)).await
}

fn search_collection(
    hits: &[Hit],
    query: &Query<'_>,
    params: &HashMap<String, String>,
    data_version: &str,
) -> Value {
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
            if hit.kind == "division" {
                if let Some(extent) = Viewbox::parse(&hit.extra) {
                    one["bbox"] = json!(extent.bounds());
                }
            }
            one["properties"]["geocoding"]["match"] = json!(hit.match_kind);
            one
        })
        .collect();
    let mut asked =
        json!({"text": query.text, "limit": query.limit, "autocomplete": query.autocomplete});
    if let Some((lon, lat)) = query.proximity {
        asked["lon"] = json!(lon);
        asked["lat"] = json!(lat);
    }
    if let Some(viewbox) = query.viewbox {
        asked["viewbox"] = json!(viewbox.bounds());
    }
    echo_filters(&mut asked, params, query.filters.bbox);
    let mut body = collection(features, asked, data_version);
    body["geocoding"]["mode"] = json!(if query.autocomplete {
        "suggest"
    } else {
        "search"
    });
    body
}

/// Only the compact directory and the selected page are needed here.
/// The adapters have already validated the route-specific parameter names.
pub async fn autocomplete_answer<S: Storage>(
    storage: &S,
    cache: &crate::suggest::Cache,
    params: &HashMap<String, String>,
    data_version: &str,
) -> (u16, Value, u64, u64) {
    let route = if Route::Search.suggestions(params) {
        Route::Search
    } else {
        Route::Autocomplete
    };
    let query = match parse_query(route, params) {
        Ok(q) => q,
        Err(message) => return error(400, "invalid_request", message),
    };
    let directory = match cache.load(storage).await {
        Ok(Some(directory)) => directory,
        Ok(None) => {
            return error(
                501,
                "autocomplete_disabled",
                "this index has no suggestions",
            )
        }
        Err(_) => return error(503, "storage_unavailable", "cannot load suggestions"),
    };
    let key = crate::suggest::key(query.text);
    let mut reads = 0;
    let mut bytes = 0;
    let mut breakdown = json!({});
    let hits = if let Some((offset, len)) = directory
        .find(&key)
        .filter(|_| query.filters.allows_suggestions())
    {
        reads = 1;
        bytes = len as u64;
        breakdown["suggest"] = json!([reads, bytes]);
        let page = storage.read("suggest.bin", offset, len).await;
        match page
            .as_ref()
            .ok()
            .filter(|p| p.len() == len)
            .and_then(|p| crate::suggest::rank(p, &key, &query).ok())
        {
            Some(hits) => hits,
            None => {
                return (
                    503,
                    json!({"error":"storage_unavailable","message":"cannot read suggestions"}),
                    reads,
                    bytes,
                )
            }
        }
    } else {
        Vec::new()
    };
    let mut body = search_collection(&hits, &query, params, data_version);
    if params.get("debug").is_some_and(|v| v == "1") {
        body["debug"] = json!({"reads":reads,"bytes":bytes,"rounds":reads,"storage":breakdown,
            "pass_reads":[], "answered_by":"suggest"});
    }
    (200, body, reads, bytes)
}

/// Validate before letting the Worker apply any diagnostic cache controls.
fn supported_parameters(route: Route<'_>, params: &HashMap<String, String>) -> bool {
    params.keys().all(|key| match route {
        Route::Search if key == "autocomplete" => true,
        Route::Search | Route::Autocomplete => matches!(
            key.as_str(),
            "q" | "bbox"
                | "layer"
                | "types"
                | "viewbox"
                | "proximity"
                | "lat"
                | "lon"
                | "limit"
                | "debug"
        ),
        Route::Reverse => matches!(
            key.as_str(),
            "lat" | "lon" | "limit" | "radius" | "layer" | "bbox" | "debug"
        ),
        Route::Id(_) => false,
        _ => true,
    })
}

fn parse_query<'a>(
    route: Route<'_>,
    params: &'a HashMap<String, String>,
) -> Result<Query<'a>, &'static str> {
    let text = params.get("q").ok_or("q is required")?;
    let diagnostic = route == Route::Forward;
    let autocomplete = if diagnostic {
        params
            .get("autocomplete")
            .is_none_or(|v| !matches!(v.as_str(), "false" | "0"))
    } else {
        validate_text(text)?;
        if !supported_parameters(route, params) {
            return Err("unsupported search parameter");
        }
        if params
            .get("autocomplete")
            .is_some_and(|s| !matches!(s.as_str(), "true" | "false" | "1" | "0"))
        {
            return Err("autocomplete must be true, false, 1 or 0");
        }
        route.suggestions(params)
    };
    let limit = match (diagnostic, autocomplete, params.get("limit")) {
        (true, _, raw) => raw
            .and_then(|s| s.parse().ok())
            .unwrap_or(10usize)
            .clamp(1, 50),
        (false, true, None) => 5,
        (false, false, None) => 10,
        (false, true, Some(s)) => s
            .parse()
            .ok()
            .filter(|n| (1..=10).contains(n))
            .ok_or("limit must be between 1 and 10")?,
        (false, false, Some(s)) => s
            .parse()
            .ok()
            .filter(|n| (1..=40).contains(n))
            .ok_or("limit must be between 1 and 40")?,
    };
    let bbox = bounds(params)?;
    if bbox.is_some() && params.contains_key("viewbox") {
        return Err("choose a hard bbox or a soft viewbox");
    }
    let filters = crate::filters::Filters::parse(
        params.get("layer").map(String::as_str),
        params.get("types").map(String::as_str),
        bbox,
    )?;
    let viewbox = match params.get("viewbox") {
        None => None,
        Some(_) if params.contains_key("proximity") => {
            return Err("use either viewbox or proximity");
        }
        Some(raw) => {
            let Some(bounds) = Viewbox::parse(raw) else {
                return Err("viewbox must be west,south,east,north with valid coordinates and positive area");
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
            None => return Err("proximity must be longitude,latitude"),
        },
        (Some(lon), Some(lat), None) if viewbox.is_none() => match pair(lon, lat) {
            Some(point) => Some(point),
            None => return Err("invalid longitude or latitude"),
        },
        _ => return Err("use a lat/lon pair, proximity or viewbox"),
    };
    Ok(Query {
        text,
        proximity: viewbox
            .map(Viewbox::center)
            .or(proximity)
            .or_else(|| bbox.map(Viewbox::center)),
        filters,
        viewbox,
        autocomplete,
        limit,
    })
}

async fn forward_as<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
    contract: Option<&str>,
) -> (u16, Value, u64, u64) {
    let route = if contract.is_some() {
        Route::Search
    } else {
        Route::Forward
    };
    let query = match parse_query(route, params) {
        Ok(q) => q,
        Err(message) => return error(400, "invalid_request", message),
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
    let tiered = index.tiered(query.autocomplete);
    let answered_by = if tiered {
        "suggest"
    } else if index.name_answer() {
        "name table"
    } else {
        "search"
    };
    if let Some(data_version) = contract {
        let mut body = search_collection(&hits, &query, params, data_version);
        if params.get("debug").is_some_and(|value| value == "1") {
            body["debug"] = json!({"reads": reads, "bytes": bytes, "rounds": rounds,
                "storage": breakdown, "pass_reads": index.pass_reads(),
                "answered_by": answered_by});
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
                            "answered_by": answered_by}});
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

fn bounds(params: &HashMap<String, String>) -> Result<Option<Viewbox>, &'static str> {
    params
        .get("bbox")
        .map(|s| {
            Viewbox::parse(s).ok_or(
                "bbox must be west,south,east,north with valid coordinates and positive area",
            )
        })
        .transpose()
}

fn echo_filters(asked: &mut Value, params: &HashMap<String, String>, bbox: Option<Viewbox>) {
    if let Some(b) = bbox {
        asked["bbox"] = json!(b.bounds());
    }
    for k in ["layer", "types"] {
        if let Some(v) = params.get(k) {
            asked[k] = json!(v);
        }
    }
}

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
            "attribution": "© OpenStreetMap contributors, Overture Maps Foundation",
            "licence": "https://docs.overturemaps.org/attribution/",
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
    let (lat, lon) = match coordinates(params) {
        Ok(point) => point,
        Err(msg) => return error(400, "invalid_request", msg),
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
    let bbox = match bounds(params) {
        Ok(value) => value,
        Err(message) => return error(400, "invalid_request", message),
    };
    let layers = match params.get("layer") {
        None => Layers::DEFAULT,
        Some(list) => match Layers::parse(list) {
            Some(layers) => layers,
            None => {
                return error(
                    400,
                    "invalid_request",
                    "choose division alone or a comma list of address, street, poi, building",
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
        bbox,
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
            echo_filters(&mut body["geocoding"]["query"], params, bbox);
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

/// Resolve the original coordinate through the existing division service.
/// Keep the upstream version and hierarchy separate from V2 point results.
/// Request debug so even a no-match carries the generation that answered it.
pub async fn division_answer<F, Fut>(
    params: &HashMap<String, String>,
    origin: &str,
    fetch: F,
) -> (u16, Value, u64, u64)
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Result<(u16, Value), String>>,
{
    if params.get("layer").map(String::as_str) != Some("division")
        || !supported_parameters(Route::Reverse, params)
        || params.contains_key("radius")
        || params.get("limit").is_some_and(|n| n != "1")
    {
        return error(
            400,
            "invalid_request",
            "division lookup returns one hierarchy and takes no radius",
        );
    }
    let (lat, lon) = match coordinates(params) {
        Ok(point) => point,
        Err(msg) => return error(400, "invalid_request", msg),
    };
    let bbox = match bounds(params) {
        Ok(value) => value,
        Err(msg) => return error(400, "invalid_request", msg),
    };
    let origin = origin.trim_end_matches('/');
    if origin.is_empty() {
        return error(
            501,
            "division_index_disabled",
            "no division service configured",
        );
    }
    let url = format!("{origin}/reverse?lat={lat}&lon={lon}&debug=true");
    let (status, result) = match fetch(url).await {
        Ok((429, _)) => return error(429, "rate_limited", "division service rate limited"),
        Ok(pair @ (200 | 404, _)) => pair,
        _ => return error(502, "division_unavailable", "division service failed"),
    };
    let invalid = || error(502, "division_unreadable", "invalid division response");
    let Some(version) = result["data_version"]
        .as_str()
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_graphic()))
    else {
        return invalid();
    };
    let mut features = Vec::new();
    if status == 200 {
        let Some((item, x, y)) = division_feature(&result) else {
            return invalid();
        };
        if bbox.is_none_or(|b| b.contains(x, y)) {
            features.push(item);
        }
    } else if !result["error"].is_string() {
        return invalid();
    }
    let mut asked = json!({"lat":lat,"lon":lon,"limit":1});
    echo_filters(&mut asked, params, bbox);
    let mut body = collection(features, asked, version);
    body["geocoding"]["source"] = json!("v1/reverse");
    if params.get("debug").is_some_and(|s| s == "1") {
        body["debug"] = result["debug"].clone();
    }
    (200, body, 0, 0)
}

fn division_feature(result: &Value) -> Option<(Value, f64, f64)> {
    let id = result["gers_id"].as_str()?;
    let subtype = result["subtype"].as_str()?;
    let name = result["primary_name"].as_str()?;
    let lat = result["lat"].as_f64()?;
    let lon = result["lon"].as_f64()?;
    let distance = result["distance_km"].as_f64()?;
    let hierarchy = result["hierarchy"].as_array()?;
    for entry in hierarchy {
        for key in ["gers_id", "subtype", "name"] {
            entry[key].as_str()?;
        }
    }
    let bounds = result["boundingbox"].as_array()?;
    let [w, s, e, n] = bounds.as_slice() else {
        return None;
    };
    let (w, s, e, n) = (w.as_f64()?, s.as_f64()?, e.as_f64()?, n.as_f64()?);
    if !plausible_id(id)
        || subtype.is_empty()
        || name.is_empty()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
        || !(-180.0..=180.0).contains(&w)
        || !(-180.0..=180.0).contains(&e)
        || !(-90.0..=90.0).contains(&s)
        || !(s..=90.0).contains(&n)
        || distance < 0.0
    {
        return None;
    }
    let mut item = feature(
        &Found {
            id: id.to_owned(),
            name: name.to_owned(),
            kind: "division".into(),
            category: subtype.to_owned(),
            lat,
            lon,
            ..Found::default()
        },
        false,
    );
    item["bbox"] = json!(bounds);
    let geo = &mut item["properties"]["geocoding"];
    geo["distance"] = json!(distance);
    geo["confidence"] = json!(result["confidence"].as_str()?);
    geo["hierarchy"] = json!(hierarchy);
    Some((item, lon, lat))
}

fn coordinates(params: &HashMap<String, String>) -> Result<(f64, f64), &'static str> {
    let number = |key| params.get(key).and_then(|s| s.trim().parse::<f64>().ok());
    let lat = number("lat")
        .filter(|v| (-90.0..=90.0).contains(v))
        .ok_or("lat must be between -90 and 90")?;
    let lon = number("lon")
        .filter(|v| (-180.0..=180.0).contains(v))
        .ok_or("lon must be between -180 and 180")?;
    Ok((lat, lon))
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
    // Missing registry metadata is allowed. Reject a malformed record before
    // enrichment so a successful response always has the advertised types.
    for key in [
        "feature_type",
        "theme",
        "last_seen_release",
        "overture_path",
        "data_version",
    ] {
        if !v1[key].is_null() && !v1[key].is_string() {
            return error(502, "id_index_unreadable", "invalid ID metadata");
        }
    }
    let current = &v1["exists_in_current_release"];
    if !current.is_null() && !current.is_boolean() {
        return error(502, "id_index_unreadable", "invalid ID metadata");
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
    fn public_route_and_parameter_guards() {
        for path in [
            "/diag",
            "/v2/forward",
            "/proto/v2/forward",
            "/v1/search",
            "/",
        ] {
            assert!(!route(path).enabled(false));
            assert!(route(path).enabled(true));
        }
        for path in [
            "/v2/autocomplete",
            "/v2/search",
            "/v2/reverse",
            "/v2/id/abc",
        ] {
            assert!(route(path).enabled(false));
        }
        let query = ("q".into(), "Boston".into());
        let debug = ("debug".into(), "1".into());
        assert!(parameters(Route::Search, [query.clone(), debug.clone()], false).is_err());
        assert!(parameters(Route::Search, [query.clone(), debug], true).is_ok());
        assert!(parameters(Route::Search, [query.clone(), query], true).is_err());
        assert!(validate_text(&"é".repeat(200)).is_ok());
        assert!(validate_text(&"é".repeat(201)).is_err());
        assert!(validate_text(&"road-".repeat(24)).is_ok());
        assert!(validate_text(&"road-".repeat(25)).is_err());
        assert!(validate_text(&"東".repeat(27)).is_err());
    }

    #[test]
    fn browser_headers_and_backoff() {
        let headers = response_headers(204, &Value::Null);
        assert!(headers.contains(&("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS")));
        for (status, wait) in [(429, "60"), (503, "1")] {
            let headers = response_headers(status, &Value::Null);
            assert!(headers.contains(&("Access-Control-Allow-Origin", "*")));
            assert!(headers.contains(&("Retry-After", wait)));
            assert!(headers.contains(&(
                "Access-Control-Expose-Headers",
                "X-Data-Version, Retry-After"
            )));
        }
        let body = collection(vec![], Value::Null, "build-1");
        assert!(response_headers(200, &body).contains(&("X-Data-Version", "build-1")));
    }

    #[test]
    fn every_route_of_the_contract_is_known() {
        assert_eq!(route("/v2/autocomplete"), Route::Autocomplete);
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
