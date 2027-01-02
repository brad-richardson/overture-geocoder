//! Optional V2 request metrics. Only fixed route labels and numeric counters
//! reach the dataset. Keep the column order in docs/v2/monitoring.md in sync.
use std::cell::Cell;
use std::collections::HashMap;

use super::budget::Slot;
use geocoder_proto::api::Route;
use worker::{AnalyticsEngineDataPointBuilder, AnalyticsEngineDataset};

/// One instance per request, including any table load it starts.
#[derive(Default)]
pub(super) struct Metrics {
    endpoint: Cell<&'static str>,
    pub logical_ranges: Cell<u64>,
    pub r2_ranges: Cell<u64>,
    pub r2_metadata: Cell<u64>,
    pub memory_hits: Cell<u64>,
    pub edge_hits: Cell<u64>,
    pub active_searches: Cell<u32>,
    pub table_wait_ms: Cell<u64>,
    pub busy: Cell<bool>,
    pub timed_out: Cell<bool>,
    pub workers_dev: Cell<bool>,
    shape: Cell<&'static str>,
    outcome: Cell<&'static str>,
    layer: Cell<&'static str>,
    count: Cell<Option<usize>>,
}

impl Metrics {
    pub fn classify(&self, route: Route<'_>, suggesting: bool) {
        self.endpoint.set(match route {
            Route::Autocomplete => "autocomplete",
            Route::Search if suggesting => "autocomplete",
            Route::Search => "search",
            Route::Reverse => "reverse",
            Route::Id(_) => "id",
            Route::Health => "health",
            _ => "other",
        });
    }

    pub fn division_reverse(&self) {
        self.endpoint.set("division_reverse");
    }

    pub fn admit_search(&self) -> Option<Slot> {
        // The isolate may have filled up during the shared table load.
        let slot = Slot::acquire();
        self.active_searches.set(Slot::active());
        self.busy.set(slot.is_none());
        slot
    }

    pub fn query_shape(&self, params: &HashMap<String, String>) {
        let Some(text) = params.get("q") else { return };
        let spatial = ["bbox", "viewbox", "proximity"]
            .iter()
            .any(|key| params.contains_key(*key))
            || (params.contains_key("lon") && params.contains_key("lat"));
        self.shape
            .set(match (text.chars().any(char::is_numeric), spatial) {
                (true, true) => "number_spatial",
                (true, false) => "number",
                (false, true) => "text_spatial",
                (false, false) => "text",
            });
    }

    // Never copy text from the response, even for fields normally controlled
    // by our reader. Some results come from an upstream service.
    pub fn results(&self, body: &serde_json::Value) {
        let Some(features) = body["features"].as_array() else {
            return;
        };
        self.count.set(Some(features.len()));
        let Some(first) = features.first() else {
            self.outcome.set("empty");
            return;
        };
        let props = &first["properties"]["geocoding"];
        self.layer.set(match props["layer"].as_str() {
            Some("address") => "address",
            Some("street") => "street",
            Some("division") => "division",
            Some("poi") => "poi",
            Some("building") => "building",
            Some("postcode") => "postcode",
            _ => "other",
        });
        self.outcome.set(match props["match"].as_str() {
            Some("strict") => "strict",
            Some("one_typo") => "one_typo",
            Some("ignored_locality") => "ignored_locality",
            _ => "hit",
        });
    }

    fn outcome(&self, status: u16) -> &'static str {
        if self.timed_out.get() {
            return "timeout";
        }
        if self.busy.get() {
            return "busy";
        }
        match status {
            429 => "limited",
            499 => "cancelled",
            400..=599 => "error",
            _ if self.outcome.get().is_empty() => "other",
            _ => self.outcome.get(),
        }
    }

    fn doubles(&self, status: u16, elapsed_ms: u64, wasm_mib: usize) -> [f64; 11] {
        [
            f64::from(status),
            elapsed_ms as f64,
            wasm_mib as f64,
            self.logical_ranges.get() as f64,
            self.r2_ranges.get() as f64,
            self.r2_metadata.get() as f64,
            self.memory_hits.get() as f64,
            self.edge_hits.get() as f64,
            self.count.get().map_or(-1., |n| n as f64),
            self.active_searches.get() as f64,
            self.table_wait_ms.get() as f64,
        ]
    }

    pub fn record(&self, dataset: &AnalyticsEngineDataset, status: u16, elapsed_ms: u64) {
        let route = self.endpoint.get();
        let label = if route.is_empty() { "other" } else { route };
        let point = AnalyticsEngineDataPointBuilder::new()
            .indexes([label])
            .add_blob(label)
            .add_blob(self.outcome(status))
            .add_blob(self.layer.get())
            .add_blob(self.shape.get())
            .add_blob(if self.workers_dev.get() {
                "workers_dev"
            } else {
                "custom"
            })
            .doubles(self.doubles(status, elapsed_ms, super::memory_mb()))
            .build();
        // Metrics are never required to serve a response.
        let _ = dataset.write_data_point(&point);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_discard_identifiers_and_group_the_legacy_suggestion_route() {
        let metrics = Metrics::default();
        for (route, suggesting, expected) in [
            (Route::Id("sensitive-id"), false, "id"),
            (Route::V1("/id/sensitive-id"), false, "other"),
            (Route::NotFound, false, "other"),
            (Route::Search, true, "autocomplete"),
            (Route::Autocomplete, false, "autocomplete"),
            (Route::Search, false, "search"),
            (Route::Reverse, false, "reverse"),
        ] {
            metrics.classify(route, suggesting);
            assert_eq!(metrics.endpoint.get(), expected);
        }
        metrics.division_reverse();
        assert_eq!(metrics.endpoint.get(), "division_reverse");
    }

    #[test]
    fn cached_and_merged_reads_are_distinct_from_r2_operations() {
        let metrics = Metrics::default();
        metrics.logical_ranges.set(10);
        metrics.memory_hits.set(3);
        metrics.edge_hits.set(4);
        metrics.r2_ranges.set(1);
        metrics.r2_metadata.set(2);
        assert_eq!(
            metrics.doubles(200, 123, 88),
            [200., 123., 88., 10., 1., 2., 3., 4., -1., 0., 0.]
        );
        assert_eq!(
            Metrics::default().doubles(429, 1, 4),
            [429., 1., 4., 0., 0., 0., 0., 0., -1., 0., 0.]
        );
    }

    #[test]
    fn outcomes_use_only_known_labels_and_distinguish_failure_from_no_match() {
        let m = Metrics::default();
        m.query_shape(&HashMap::from([
            ("q".into(), "123 private-pearl".into()),
            ("bbox".into(), "private".into()),
        ]));
        assert_eq!(m.shape.get(), "number_spatial");
        m.results(
            &serde_json::json!({"features": [{"properties":{"geocoding":{
                "match":"sensitive", "layer":"sensitive", "label":"private-pearl"
            }}}]}),
        );
        assert_eq!(m.outcome(200), "hit");
        assert_eq!(m.layer.get(), "other");
        assert_eq!(m.count.get(), Some(1));
        let empty = Metrics::default();
        empty.results(&serde_json::json!({"features":[]}));
        assert_eq!(empty.outcome(200), "empty");
        assert_eq!(empty.doubles(200, 2, 1)[8], 0.);
        assert_eq!(empty.outcome(429), "limited");
        assert_eq!(empty.outcome(503), "error");
        empty.busy.set(true);
        assert_eq!(empty.outcome(503), "busy");
        empty.timed_out.set(true);
        assert_eq!(empty.outcome(503), "timeout");
    }

    #[test]
    fn proximity_aliases_have_the_same_shape() {
        let m = Metrics::default();
        let mut params = HashMap::from([("q".into(), "private".into())]);
        for key in ["proximity", "viewbox", "bbox"] {
            params.insert(key.into(), "private".into());
            m.query_shape(&params);
            assert_eq!(m.shape.get(), "text_spatial");
            params.remove(key);
        }
        params.insert("lat".into(), "private".into());
        m.query_shape(&params);
        assert_eq!(m.shape.get(), "text");
        params.insert("lon".into(), "private".into());
        m.query_shape(&params);
        assert_eq!(m.shape.get(), "text_spatial");
    }

    #[test]
    fn rejected_waiter_measures_occupancy_at_admission() {
        let waiter = Metrics::default();
        let slots: Vec<_> = std::iter::from_fn(Slot::acquire).collect();
        assert!(waiter.admit_search().is_none());
        assert!(waiter.busy.get());
        assert_eq!(waiter.active_searches.get() as usize, slots.len());
    }
}
