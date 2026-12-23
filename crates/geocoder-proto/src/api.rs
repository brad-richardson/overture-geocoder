//! The HTTP answer for a forward query, shared by the local server and the
//! Worker: the same response shape as `/v2/forward`.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::search::{Index, Query, Storage};

/// (status, body, storage reads, storage bytes)
pub async fn forward<S: Storage>(
    index: &Index<S>,
    params: &HashMap<String, String>,
) -> (u16, Value, u64, u64) {
    let Some(text) = params.get("q") else {
        return (
            400,
            json!({"error": "invalid_request", "message": "q is required"}),
            0,
            0,
        );
    };
    let proximity = params.get("proximity").and_then(|value| {
        let (lon, lat) = value.split_once(',')?;
        Some((lon.trim().parse().ok()?, lat.trim().parse().ok()?))
    });
    let query = Query {
        text,
        proximity,
        autocomplete: params
            .get("autocomplete")
            .is_none_or(|value| value != "false"),
        limit: params
            .get("limit")
            .and_then(|value| value.parse().ok())
            .unwrap_or(10usize)
            .clamp(1, 50),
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
    let result = index.search(&query).await;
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
    (
        200,
        json!({"type": "FeatureCollection", "features": features,
               "metadata": {"mode": "text", "engine": "proto", "storage": breakdown, "rounds": rounds, "pass_reads": index.pass_reads(),
                            "answered_by": if index.name_answer() { "name table" } else { "search" }}}),
        reads,
        bytes,
    )
}
