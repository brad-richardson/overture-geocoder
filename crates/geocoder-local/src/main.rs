//! Serve `/v2/forward` from a build on the local filesystem.
//!
//! This is an evaluation harness, not a production server: it is
//! single-threaded, binds to loopback by default, and skips release admission.
//! It runs the Worker's own query code, so rankings match what a deploy of the
//! same code and data would return.
//!
//! ```text
//! geocoder-local --root /mnt/share/overture-local/serve-root \
//!     --core-version 2026-11-25.0 \
//!     --places-routing slice-local/families/places/routing.json \
//!     --overture-release 2026-12-16.0 --build local-1216
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use geocoder_worker::local::{LocalConfig, LocalGeocoder};
use serde_json::json;
use tiny_http::{Header, Method, Response, Server};

struct Args {
    config: LocalConfig,
    listen: String,
    proto_index: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut values: HashMap<String, String> = HashMap::new();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let name = flag
            .strip_prefix("--")
            .ok_or_else(|| format!("unexpected argument {flag}"))?;
        let value = args
            .next()
            .ok_or_else(|| format!("--{name} needs a value"))?;
        values.insert(name.to_string(), value);
    }
    let mut take = |name: &str| values.remove(name);
    let root = take("root").ok_or("--root is required")?;
    let core_version = take("core-version").ok_or("--core-version is required")?;
    let places_routing_key = take("places-routing");
    let overture_release = take("overture-release").unwrap_or_else(|| "unknown".into());
    let geocoder_build = take("build").unwrap_or_else(|| "local".into());
    let listen = take("listen").unwrap_or_else(|| "127.0.0.1:8799".into());
    let proto_index = take("proto-index").map(PathBuf::from);
    if let Some(unknown) = values.keys().next() {
        return Err(format!("unknown option --{unknown}"));
    }
    Ok(Args {
        config: LocalConfig {
            root: PathBuf::from(root),
            core_version,
            places_routing_key,
            overture_release,
            geocoder_build,
        },
        listen,
        proto_index,
    })
}

/// Answer `/proto/v2/forward` from the prototype index, in the same response
/// shape as `/v2/forward` so the benchmark runner needs no changes. Places
/// only: the prototype has no divisions lane.
fn proto_forward(
    index: &geocoder_proto::search::Index,
    params: &HashMap<String, String>,
) -> (u16, serde_json::Value, u64, u64) {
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
    let query = geocoder_proto::search::Query {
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
    index.take_stats();
    let hits = index.search(&query);
    let (reads, bytes) = index.take_stats();
    let breakdown: serde_json::Map<String, serde_json::Value> = index
        .take_breakdown()
        .into_iter()
        .map(|(what, (reads, bytes))| (what, json!([reads, bytes])))
        .collect();
    let features: Vec<serde_json::Value> = hits
        .iter()
        .map(|hit| {
            json!({
                "type": "Feature",
                "id": hit.id,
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
            })
        })
        .collect();
    (
        200,
        json!({"type": "FeatureCollection", "features": features,
               "metadata": {"mode": "text", "engine": "proto", "storage": breakdown}}),
        reads,
        bytes,
    )
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header is valid")
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("error: {message}");
            eprintln!(
                "usage: geocoder-local --root DIR --core-version V \
                 [--places-routing KEY] [--overture-release R] [--build B] \
                 [--proto-index DIR] [--listen ADDR]"
            );
            std::process::exit(2);
        }
    };
    let build = args.config.geocoder_build.clone();
    let overture_release = args.config.overture_release.clone();
    let geocoder = match LocalGeocoder::open(args.config) {
        Ok(geocoder) => geocoder,
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    };
    let proto = match args
        .proto_index
        .as_deref()
        .map(geocoder_proto::search::Index::open)
    {
        Some(Ok(index)) => Some(index),
        Some(Err(message)) => {
            eprintln!("error: prototype index: {message}");
            std::process::exit(1);
        }
        None => None,
    };
    let server = match Server::http(&args.listen) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("error: cannot listen on {}: {error}", args.listen);
            std::process::exit(1);
        }
    };
    eprintln!("geocoder-local listening on http://{}", args.listen);

    for request in server.incoming_requests() {
        let started = Instant::now();
        let parsed = url::Url::parse(&format!("http://local{}", request.url()));
        let (status, body, reads, bytes) = match (&parsed, request.method()) {
            (Ok(url), Method::Get | Method::Head) => match url.path() {
                "/v2/forward" => {
                    let params: HashMap<String, String> = url
                        .query_pairs()
                        .map(|(key, value)| (key.into_owned(), value.into_owned()))
                        .collect();
                    let response = geocoder.forward(&params);
                    (
                        response.status,
                        response.body,
                        response.storage_reads,
                        response.storage_bytes,
                    )
                }
                "/proto/v2/forward" => match &proto {
                    Some(index) => {
                        let params: HashMap<String, String> = url
                            .query_pairs()
                            .map(|(key, value)| (key.into_owned(), value.into_owned()))
                            .collect();
                        proto_forward(index, &params)
                    }
                    None => (404, json!({"error": "not_found"}), 0, 0),
                },
                "/health" => (
                    200,
                    json!({"status": "ok", "version": build, "overture_release": overture_release}),
                    0,
                    0,
                ),
                _ => (404, json!({"error": "not_found"}), 0, 0),
            },
            (Ok(_), _) => (405, json!({"error": "method_not_allowed"}), 0, 0),
            (Err(_), _) => (400, json!({"error": "invalid_request"}), 0, 0),
        };
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let response = Response::from_string(body.to_string())
            .with_status_code(status)
            .with_header(header(
                "Content-Type",
                "application/geo+json; charset=utf-8",
            ))
            .with_header(header("X-Data-Version", &build))
            .with_header(header("X-Geocoder-Build", &build))
            .with_header(header("X-Overture-Release", &overture_release))
            .with_header(header("X-Storage-Reads", &reads.to_string()))
            .with_header(header("X-Storage-Bytes", &bytes.to_string()))
            .with_header(header("X-Query-Ms", &format!("{elapsed_ms:.2}")));
        if let Err(error) = request.respond(response) {
            eprintln!("warning: response failed: {error}");
        }
    }
}
