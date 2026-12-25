//! Cloudflare Worker for Overture geocoding.
//!
//! Serves geocoding requests using R2-stored SQLite shards with edge caching.

use worker::*;

mod handlers;
mod stac;
mod telemetry;

use std::rc::Rc;

use telemetry::{RequestLabels, RequestMetrics};

/// Router data: the execution context (for background cache writes via
/// `waitUntil`) and this request's telemetry counters.
#[derive(Clone)]
pub struct RequestState {
    pub(crate) ctx: Rc<Context>,
    pub(crate) metrics: Rc<RequestMetrics>,
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    let started_at = Date::now().as_millis();
    console_error_panic_hook::set_once();

    // Capture telemetry inputs before the request and env move into the
    // router. A missing binding (preview/smoke Workers) disables telemetry.
    let dataset = env.analytics_engine(telemetry::TELEMETRY_BINDING).ok();
    let labels = dataset.as_ref().map(|_| request_labels(&req));
    let metrics = Rc::new(RequestMetrics::default());

    let result = handle_request(req, env, ctx, Rc::clone(&metrics), started_at).await;

    if let (Some(dataset), Some(labels)) = (dataset, labels) {
        // An `Err` here surfaces to the client as a runtime 500.
        let status = result.as_ref().map_or(500, Response::status_code);
        let total_ms = Date::now().as_millis().saturating_sub(started_at) as f64;
        telemetry::record(&dataset, &labels, &metrics, status, total_ms);
    }
    result
}

/// Fixed labels and coarse network attributes for telemetry. Reads the path
/// and `User-Agent` only to reduce them to a class; neither is stored. With
/// `ip_location=false` the network attributes are not read either.
fn request_labels(req: &Request) -> RequestLabels {
    let endpoint = req
        .url()
        .map(|url| request_endpoint(url.path()))
        .unwrap_or("other");
    let user_agent = req.headers().get("User-Agent").ok().flatten();
    let ip_location = req
        .url()
        .map(|url| handlers::uses_ip_location(&url.query_pairs().into_owned().collect()))
        .unwrap_or(false);
    let (country, colo, asn) = telemetry::network_labels(ip_location, || {
        let cf = req.cf();
        (
            cf.and_then(|cf| cf.country()),
            cf.map(|cf| cf.colo()),
            cf.and_then(|cf| cf.asn()),
        )
    });
    RequestLabels {
        endpoint,
        method: telemetry::method_class(req.method().as_ref()),
        client: telemetry::client_class(user_agent.as_deref()),
        country,
        colo,
        asn,
    }
}

async fn handle_request(
    req: Request,
    env: Env,
    ctx: Context,
    metrics: Rc<RequestMetrics>,
    started_at: u64,
) -> Result<Response> {
    // The explicit log message contains only a fixed endpoint class. Production
    // Workers Logs persistence is disabled because Cloudflare can enrich even
    // a fixed custom message with raw request URL metadata.
    let endpoint = request_endpoint(req.url()?.path());
    let preview_isolated = is_preview_environment(&env);
    let preview_catalog_override = env
        .var("CATALOG_KEY_OVERRIDE")
        .ok()
        .map(|value| value.to_string());

    let is_head = req.method() == Method::Head;

    if is_v2_path(req.url()?.path()) {
        // The v2 API was paused on 2026-09-02 and its implementation removed
        // (tag `v2-paused-2026-09`). Answer 404 before preflight, rate
        // limiting, routing, or any R2 read, exactly as the paused gate did.
        return finalize_response(
            Response::error("Not found", 404)?,
            endpoint,
            started_at,
            is_head,
        );
    }

    // Handle CORS preflight requests
    if req.method() == Method::Options {
        return finalize_response(preflight_response()?, endpoint, started_at, false);
    }

    // Detect HEAD requests: convert to GET for routing, strip body later
    let req = if is_head {
        Request::new_with_init(
            req.url()?.as_str(),
            RequestInit::new().with_method(Method::Get),
        )?
    } else {
        req
    };

    // Rate limiting: 60 requests per minute per IP
    let ip = req
        .headers()
        .get("CF-Connecting-IP")
        .ok()
        .flatten()
        .unwrap_or_else(|| "unknown".to_string());

    if let Ok(rate_limiter) = env.rate_limiter("RATE_LIMITER") {
        if let Ok(outcome) = rate_limiter.limit(ip).await {
            if !outcome.success {
                let mut resp = Response::error("Rate limit exceeded", 429)?;
                resp.headers_mut().set("Retry-After", "60")?;
                return finalize_response(resp, endpoint, started_at, is_head);
            }
        }
    }

    if preview_isolated
        && !preview_path_allowed(req.url()?.path(), preview_catalog_override.as_deref())
    {
        return finalize_response(
            Response::error("Not found", 404)?,
            endpoint,
            started_at,
            is_head,
        );
    }

    // Context rides along as router data so handlers can schedule
    // background cache writes via waitUntil.
    let router = Router::with_data(RequestState {
        ctx: Rc::new(ctx),
        metrics,
    })
    .get_async("/search", handlers::handle_search)
    .get_async("/reverse", handlers::handle_reverse)
    .get_async("/id/:gers_id", handlers::handle_id_lookup);

    let result = if preview_isolated {
        router.run(req, env).await
    } else {
        router
            .get_async("/health", handlers::handle_health)
            .get("/", handle_root)
            .run(req, env)
            .await
    };

    // Handler errors become 500s here (rather than via `?`) so browser
    // clients still get the CORS header instead of an opaque CORS failure.
    let response = match result {
        Ok(response) => response,
        Err(e) => {
            console_error!("Unhandled error: {:?}", e);
            Response::error("Internal error", 500)?
        }
    };

    finalize_response(response, endpoint, started_at, is_head)
}

/// Apply headers and timing consistently to normal, rejected, and HEAD
/// responses, so early rejections look exactly like routed responses.
fn finalize_response(
    mut response: Response,
    endpoint: &str,
    started_at_ms: u64,
    is_head: bool,
) -> Result<Response> {
    response
        .headers_mut()
        .set("Access-Control-Allow-Origin", "*")?;
    response
        .headers_mut()
        .set("Access-Control-Expose-Headers", "X-Data-Version")?;

    add_timing(&mut response, endpoint, started_at_ms)?;

    // For HEAD requests, return empty body with same status and headers
    if is_head {
        let status = response.status_code();
        let headers = response.headers().clone();
        let mut head_resp = Response::empty()?.with_status(status);
        for (key, value) in headers.entries() {
            head_resp.headers_mut().set(&key, &value)?;
        }
        return Ok(head_resp);
    }

    Ok(response)
}

fn is_preview_environment(env: &Env) -> bool {
    env.var("ENVIRONMENT")
        .ok()
        .is_some_and(|value| matches!(value.to_string().as_str(), "preview" | "smoke"))
}

fn is_v2_path(path: &str) -> bool {
    path == "/v2" || path.starts_with("/v2/")
}

const ROOT_DOCUMENT: &str = concat!(
    r#"{"name":"overture-geocoder","version":""#,
    env!("CARGO_PKG_VERSION"),
    r#"","endpoints":["/search","/reverse","/id/:id"]}"#,
);

fn handle_root(_: Request, _: RouteContext<RequestState>) -> Result<Response> {
    Response::ok(ROOT_DOCUMENT)
}

/// An isolated preview/smoke Worker serves only what its smoke needs. The one
/// remaining smoke is the ID index smoke (`wrangler.id-smoke.toml`); any other
/// preview configuration serves nothing.
fn preview_path_allowed(path: &str, catalog_override: Option<&str>) -> bool {
    catalog_override == Some("smoketest-id/catalog.json")
        && path.strip_prefix("/id/").is_some_and(uuid_path_segment)
}

fn uuid_path_segment(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

/// Return a fixed, privacy-safe endpoint label for request timing logs.
fn request_endpoint(path: &str) -> &'static str {
    match path {
        "/search" => "search",
        "/reverse" => "reverse",
        "/health" => "health",
        "/" => "root",
        path if path.starts_with("/id/") => "id",
        _ => "other",
    }
}

/// Add a standard request-duration metric without modifying response bodies.
///
/// `Server-Timing` lets clients distinguish application time from transport
/// time. The custom message intentionally contains no request data. Production
/// log persistence is disabled as well because platform-added metadata can
/// contain request URLs even when the custom message does not.
fn add_timing(response: &mut Response, endpoint: &str, started_at_ms: u64) -> Result<()> {
    let total_ms = Date::now().as_millis().saturating_sub(started_at_ms) as f64;
    response
        .headers_mut()
        .set("Server-Timing", &format_server_timing(total_ms))?;
    console_log!(
        "request endpoint={} status={} total_ms={:.1}",
        endpoint,
        response.status_code(),
        total_ms
    );
    Ok(())
}

fn format_server_timing(total_ms: f64) -> String {
    // A single decimal is adequate for edge-request monitoring and prevents
    // needlessly variable header values from fragmenting downstream caches.
    format!("total;dur={total_ms:.1}")
}

/// Response for CORS preflight (OPTIONS) requests.
fn preflight_response() -> Result<Response> {
    let headers = Headers::new();
    headers.set("Access-Control-Allow-Origin", "*").unwrap();
    headers
        .set("Access-Control-Allow-Methods", "GET, HEAD, OPTIONS")
        .unwrap();
    headers
        .set("Access-Control-Allow-Headers", "Content-Type")
        .unwrap();
    headers.set("Access-Control-Max-Age", "86400").unwrap();
    Ok(Response::empty()?.with_status(204).with_headers(headers))
}

#[cfg(test)]
mod tests {
    use super::{
        format_server_timing, is_v2_path, preview_path_allowed, request_endpoint, ROOT_DOCUMENT,
    };

    #[test]
    fn classifies_known_endpoints_without_retaining_path_parameters() {
        assert_eq!(request_endpoint("/search"), "search");
        assert_eq!(request_endpoint("/reverse"), "reverse");
        assert_eq!(request_endpoint("/id/abc-123"), "id");
        assert_eq!(request_endpoint("/v2/forward"), "other");
        assert_eq!(request_endpoint("/v2/ids/abc-123"), "other");
        assert_eq!(request_endpoint("/unexpected"), "other");
    }

    #[test]
    fn formats_standard_total_duration_metric() {
        assert_eq!(format_server_timing(12.34), "total;dur=12.3");
    }

    #[test]
    fn v2_pause_covers_the_namespace_without_matching_similar_paths() {
        for path in [
            "/v2",
            "/v2/",
            "/v2/forward",
            "/v2/reverse",
            "/v2/ids/id",
            "/v2/anything/else",
        ] {
            assert!(is_v2_path(path), "expected v2 path: {path}");
        }
        for path in ["/", "/v2ish", "/V2/forward", "/search"] {
            assert!(!is_v2_path(path), "unexpected v2 path: {path}");
        }
    }

    #[test]
    fn production_discovery_omits_paused_v2_routes() {
        assert!(ROOT_DOCUMENT.contains(r#""endpoints":["/search","/reverse","/id/:id"]"#));
        assert!(!ROOT_DOCUMENT.contains("/v2/"));
    }

    #[test]
    fn preview_without_the_id_smoke_catalog_serves_nothing() {
        for path in [
            "/",
            "/health",
            "/search",
            "/reverse",
            "/id/00000000-0000-4000-8000-000000000000",
            "/v2/forward",
            "/v2/reverse",
            "/v2/ids/id",
        ] {
            assert!(!preview_path_allowed(path, None));
        }
    }

    #[test]
    fn id_smoke_preview_exposes_only_nonempty_legacy_id_route() {
        for path in [
            "/id/00000000-0000-4000-8000-000000000000",
            "/id/ABCDEF00-0000-4000-8000-000000000000",
        ] {
            assert!(preview_path_allowed(
                path,
                Some("smoketest-id/catalog.json")
            ));
        }
        for path in [
            "/",
            "/health",
            "/search",
            "/reverse",
            "/id",
            "/id/",
            "/id/id",
            "/id/foo/bar",
            "/id//",
            "/id/00000000-0000-4000-8000-000000000000/extra",
            "/id/00000000-0000-4000-8000-00000000000%2F",
            "/v2/forward",
            "/v2/reverse",
            "/v2/ids/id",
            "/v2/features/id",
            "/unexpected",
        ] {
            assert!(!preview_path_allowed(
                path,
                Some("smoketest-id/catalog.json")
            ));
        }
        for catalog_override in [
            "smoketest-shards/catalog.json",
            "smoketest-id/catalog.json/extra",
            "prefix/smoketest-id/catalog.json",
        ] {
            assert!(!preview_path_allowed(
                "/id/00000000-0000-4000-8000-000000000000",
                Some(catalog_override)
            ));
        }
    }
}
