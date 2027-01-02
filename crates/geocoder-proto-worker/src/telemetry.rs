//! Optional V2 request metrics. Only fixed route labels and numeric counters
//! reach the dataset. Keep the column order in docs/v2/monitoring.md in sync.
use std::cell::Cell;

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

    fn doubles(&self, status: u16, elapsed_ms: u64, wasm_mib: usize) -> [f64; 8] {
        [
            f64::from(status),
            elapsed_ms as f64,
            wasm_mib as f64,
            self.logical_ranges.get() as f64,
            self.r2_ranges.get() as f64,
            self.r2_metadata.get() as f64,
            self.memory_hits.get() as f64,
            self.edge_hits.get() as f64,
        ]
    }

    pub fn record(&self, dataset: &AnalyticsEngineDataset, status: u16, elapsed_ms: u64) {
        let route = self.endpoint.get();
        let label = if route.is_empty() { "other" } else { route };
        let point = AnalyticsEngineDataPointBuilder::new()
            .indexes([label])
            .add_blob(label)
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
            [200., 123., 88., 10., 1., 2., 3., 4.]
        );
        assert_eq!(
            Metrics::default().doubles(429, 1, 4),
            [429., 1., 4., 0., 0., 0., 0., 0.]
        );
    }
}
