//! Privacy-preserving request telemetry via Workers Analytics Engine.
//!
//! One data point per request, built only from fixed, low-cardinality labels
//! and counters. It never contains query text, coordinates, GERS IDs, request
//! paths, IP addresses, or raw user agents; Workers Logs stay disabled.
//!
//! With `ip_location=false` in the request, country, colo and ASN are not read
//! and their columns hold `XX`, `unknown` and `0`.
//!
//! The Workers clock only advances on I/O, so per-phase CPU time cannot be
//! measured in-process. The counters record what drives CPU instead: how many
//! shard databases were deserialized and how many bytes they were.
//!
//! Column layout (append only; SQL addresses columns by position):
//!
//! | column  | meaning                                                    |
//! |---------|------------------------------------------------------------|
//! | index1  | endpoint class (`search`, `reverse`, `id`, `health`, ...)   |
//! | blob1   | endpoint class                                             |
//! | blob2   | method class (`GET`, `HEAD`, `OPTIONS`, `other`)           |
//! | blob3   | client class (see [`client_class`])                        |
//! | blob4   | country code, or `XX`                                      |
//! | blob5   | Cloudflare location (colo), or `unknown`                   |
//! | blob6   | network ASN as text, or `0`                                |
//! | double1 | HTTP status                                                |
//! | double2 | total request time, ms                                     |
//! | double3 | shard DBs served from the isolate cache                    |
//! | double4 | shard DBs deserialized (isolate cache misses)              |
//! | double5 | bytes of shard DBs deserialized                            |
//! | double6 | edge (Cache API) hits                                      |
//! | double7 | bytes read from the edge cache                             |
//! | double8 | R2 reads                                                   |
//! | double9 | bytes read from R2                                         |

use std::cell::Cell;

use worker::{AnalyticsEngineDataPointBuilder, AnalyticsEngineDataset};

/// Wrangler binding name of the Analytics Engine dataset.
pub(crate) const TELEMETRY_BINDING: &str = "TELEMETRY";

/// Per-request counters, shared between the request entry point and the shard
/// loader. `Cell` suffices: a request's futures run on one thread.
#[derive(Debug, Default)]
pub struct RequestMetrics {
    db_cache_hits: Cell<u32>,
    db_loads: Cell<u32>,
    db_load_bytes: Cell<u64>,
    edge_hits: Cell<u32>,
    edge_bytes: Cell<u64>,
    r2_reads: Cell<u32>,
    r2_bytes: Cell<u64>,
}

impl RequestMetrics {
    pub(crate) fn db_cache_hit(&self) {
        self.db_cache_hits.set(self.db_cache_hits.get() + 1);
    }

    pub(crate) fn db_loaded(&self, bytes: usize) {
        self.db_loads.set(self.db_loads.get() + 1);
        self.db_load_bytes
            .set(self.db_load_bytes.get() + bytes as u64);
    }

    pub(crate) fn edge_hit(&self, bytes: usize) {
        self.edge_hits.set(self.edge_hits.get() + 1);
        self.edge_bytes.set(self.edge_bytes.get() + bytes as u64);
    }

    pub(crate) fn r2_read(&self, bytes: usize) {
        self.r2_reads.set(self.r2_reads.get() + 1);
        self.r2_bytes.set(self.r2_bytes.get() + bytes as u64);
    }

    fn doubles(&self, status: u16, total_ms: f64) -> [f64; 9] {
        [
            f64::from(status),
            total_ms,
            f64::from(self.db_cache_hits.get()),
            f64::from(self.db_loads.get()),
            self.db_load_bytes.get() as f64,
            f64::from(self.edge_hits.get()),
            self.edge_bytes.get() as f64,
            f64::from(self.r2_reads.get()),
            self.r2_bytes.get() as f64,
        ]
    }
}

/// Request facts captured before the request is handed to the router. Every
/// field is a fixed label or a coarse network attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestLabels {
    pub endpoint: &'static str,
    pub method: &'static str,
    pub client: &'static str,
    pub country: String,
    pub colo: String,
    pub asn: u32,
}

/// Reduce a `User-Agent` to a fixed class. The raw value is never stored.
pub(crate) fn client_class(user_agent: Option<&str>) -> &'static str {
    let Some(ua) = user_agent.map(str::trim).filter(|ua| !ua.is_empty()) else {
        return "none";
    };
    let ua = ua.to_ascii_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| ua.contains(needle));
    if has(&["uptimerobot", "pingdom", "statuscake", "betteruptime"]) {
        "monitor"
    } else if has(&["bot", "crawl", "spider", "linkcheck", "scan", "slurp"]) {
        "bot"
    } else if has(&[
        "curl/",
        "wget/",
        "python",
        "httpx",
        "aiohttp",
        "node",
        "undici",
        "axios",
        "go-http-client",
        "okhttp",
        "java/",
        "ruby",
        "libwww",
    ]) {
        "script"
    } else if ua.starts_with("mozilla/") {
        "browser"
    } else {
        "other"
    }
}

/// Collapse the method to a fixed label so an arbitrary verb cannot become a
/// stored value.
pub(crate) fn method_class(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "HEAD" => "HEAD",
        "OPTIONS" => "OPTIONS",
        _ => "other",
    }
}

/// Country codes are two ASCII letters; anything else is stored as `XX`.
pub(crate) fn country_label(country: Option<String>) -> String {
    country
        .filter(|code| code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(|code| code.to_ascii_uppercase())
        .unwrap_or_else(|| "XX".to_string())
}

/// Colo codes are short airport-style identifiers; bound what can be stored.
pub(crate) fn colo_label(colo: Option<String>) -> String {
    colo.filter(|code| {
        (1..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphanumeric())
    })
    .unwrap_or_else(|| "unknown".to_string())
}

/// Country, colo and ASN labels. `read` is not called at all when the caller
/// asked for `ip_location=false`; the stored values are then the same as for a
/// request without any network attributes.
pub(crate) fn network_labels(
    ip_location: bool,
    read: impl FnOnce() -> (Option<String>, Option<String>, Option<u32>),
) -> (String, String, u32) {
    let (country, colo, asn) = if ip_location {
        read()
    } else {
        (None, None, None)
    };
    (country_label(country), colo_label(colo), asn.unwrap_or(0))
}

fn blobs(labels: &RequestLabels) -> [String; 6] {
    [
        labels.endpoint.to_string(),
        labels.method.to_string(),
        labels.client.to_string(),
        labels.country.clone(),
        labels.colo.clone(),
        labels.asn.to_string(),
    ]
}

/// Write one data point. Best effort: telemetry must never fail a request.
pub(crate) fn record(
    dataset: &AnalyticsEngineDataset,
    labels: &RequestLabels,
    metrics: &RequestMetrics,
    status: u16,
    total_ms: f64,
) {
    let point = AnalyticsEngineDataPointBuilder::new()
        .indexes([labels.endpoint])
        .blobs(blobs(labels))
        .doubles(metrics.doubles(status, total_ms))
        .build();
    let _ = dataset.write_data_point(&point);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_agents_reduce_to_fixed_classes() {
        assert_eq!(client_class(None), "none");
        assert_eq!(client_class(Some("  ")), "none");
        assert_eq!(
            client_class(Some("Mozilla/5.0+(compatible; UptimeRobot/2.0)")),
            "monitor"
        );
        assert_eq!(client_class(Some("PublicDirectoryLinkCheck/1.0")), "bot");
        assert_eq!(
            client_class(Some("Mozilla/5.0 (compatible; Googlebot/2.1)")),
            "bot"
        );
        assert_eq!(client_class(Some("curl/8.7.1")), "script");
        assert_eq!(client_class(Some("python-httpx/0.28")), "script");
        assert_eq!(
            client_class(Some("Mozilla/5.0 (Windows NT 10.0) Chrome/140")),
            "browser"
        );
        assert_eq!(client_class(Some("SomethingElse/1.0")), "other");
    }

    #[test]
    fn labels_are_bounded() {
        assert_eq!(method_class("GET"), "GET");
        assert_eq!(method_class("PROPFIND"), "other");
        assert_eq!(country_label(Some("us".into())), "US");
        assert_eq!(country_label(Some("USA!".into())), "XX");
        assert_eq!(country_label(None), "XX");
        assert_eq!(colo_label(Some("BOS".into())), "BOS");
        assert_eq!(colo_label(Some("not a colo".into())), "unknown");
        assert_eq!(colo_label(None), "unknown");
    }

    #[test]
    fn network_attributes_are_not_read_without_ip_location() {
        let nothing = ("XX".to_string(), "unknown".to_string(), 0);
        assert_eq!(network_labels(false, || panic!("read")), nothing);
        assert_eq!(network_labels(true, || (None, None, None)), nothing);
        assert_eq!(
            network_labels(true, || (Some("us".into()), Some("BOS".into()), Some(701))),
            ("US".to_string(), "BOS".to_string(), 701)
        );
    }

    #[test]
    fn data_point_holds_only_labels_and_counters() {
        let labels = RequestLabels {
            endpoint: "search",
            method: "GET",
            client: "browser",
            country: "US".into(),
            colo: "BOS".into(),
            asn: 7018,
        };
        assert_eq!(
            blobs(&labels),
            ["search", "GET", "browser", "US", "BOS", "7018"].map(String::from)
        );

        let metrics = RequestMetrics::default();
        metrics.db_cache_hit();
        metrics.db_loaded(1_000);
        metrics.db_loaded(500);
        metrics.edge_hit(1_000);
        metrics.r2_read(500);
        metrics.r2_read(0);
        assert_eq!(
            metrics.doubles(200, 12.5),
            [200.0, 12.5, 1.0, 2.0, 1500.0, 1.0, 1000.0, 2.0, 500.0]
        );
    }
}
