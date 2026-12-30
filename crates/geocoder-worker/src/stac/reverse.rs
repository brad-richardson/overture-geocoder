//! Reverse geocoding: adapts STAC collection metadata into geocoder-core's
//! coordinate -> country routing, then queries the selected shards.
//!
//! The pure routing/geometry logic lives in [`geocoder_core::routing`] so the
//! CLI and offline evaluation exercise the exact production routing. This
//! module only maps the Worker-specific `StacCollection` into the primitive
//! `(shard_id, bbox)` pairs that core consumes.

use geocoder_core::routing::{ReverseRouteSelection, ReverseRoutingDebug, ReverseRoutingOutcome};
use geocoder_core::ReverseResult;
use worker::*;

use super::catalog::{with_version_fallback, StacCollection};
use super::{not_found, ShardLoader};

pub struct ReverseSearchResult {
    pub result: Option<ReverseResult>,
    pub version: String,
    pub routing: ReverseRoutingDebug,
}

/// HEAD can fill gaps in coverage, but cannot override a complete set of
/// polygon misses (for example, water inside a country's bounding box).
fn needs_head(bbox_count: usize, polygon_misses: usize) -> bool {
    bbox_count == 0 || polygon_misses < bbox_count
}

impl ShardLoader {
    /// Adapt a reverse `StacCollection` into core's routing seam: iterate the
    /// embedded items as `(shard_id, bbox)` pairs and let core decide.
    fn select_reverse_route(
        collection: &StacCollection,
        lat: f64,
        lon: f64,
    ) -> ReverseRouteSelection {
        let mut route = geocoder_core::routing::select_reverse_route(
            collection
                .items
                .iter()
                .map(|(shard_id, item)| (shard_id.as_str(), item.bbox.as_ref())),
            lat,
            lon,
        );
        // Old collections have no geometry flags. Go directly to HEAD
        // on overlaps instead of downloading up to three unusable shards.
        route
            .exact_candidates
            .retain(|id| collection.items[id].has_wkb);
        route
    }

    /// Reverse geocode a lat/lon coordinate.
    /// Falls back to older versions if the latest version's shards are unavailable.
    pub async fn reverse_geocode(&self, lat: f64, lon: f64) -> Result<ReverseSearchResult> {
        with_version_fallback!(self, "reverse", version, {
            self.try_reverse_geocode(version, lat, lon).await
        })
    }

    /// Attempt reverse geocode against a specific version.
    async fn try_reverse_geocode(
        &self,
        version: &str,
        lat: f64,
        lon: f64,
    ) -> Result<ReverseSearchResult> {
        let reverse_collection = self.load_reverse_collection(version).await?;

        // A unique country bbox routes straight to that shard. An ambiguous
        // overlap (aggregate territory bboxes) tries the candidate shards that
        // carry exact polygons, smallest bbox first: a polygon that contains
        // the point settles the country, and a bbox-only shard is never
        // trusted. HEAD remains available when coverage is incomplete.
        let mut routing = Self::select_reverse_route(&reverse_collection, lat, lon);
        let mut polygon_misses = 0;
        for country in routing.shards.iter().chain(&routing.exact_candidates) {
            let has_geometry = reverse_collection.items[country].has_wkb;
            match self
                .query_reverse_shard(version, country, &reverse_collection, lat, lon)
                .await
            {
                Ok(Some(result)) => {
                    if !routing.exact_candidates.is_empty() {
                        routing.debug.outcome = ReverseRoutingOutcome::ExactCountryShard;
                        routing.debug.selected_country = Some(country.clone());
                    }
                    return Ok(ReverseSearchResult {
                        result: Some(result),
                        version: version.to_string(),
                        routing: routing.debug,
                    });
                }
                Ok(None) => {
                    if has_geometry {
                        polygon_misses += 1;
                    }
                }
                Err(e) => {
                    console_log!(
                        "Warning: country reverse shard {} unavailable: {:?}",
                        country,
                        e
                    );
                }
            }
        }

        let res = if needs_head(routing.debug.bbox_candidate_count, polygon_misses) {
            self.query_reverse_shard(version, "HEAD", &reverse_collection, lat, lon)
                .await?
        } else {
            None
        };
        routing.debug.selected_country = None;
        routing.debug.outcome = if res.is_some() {
            ReverseRoutingOutcome::GlobalFallback
        } else {
            ReverseRoutingOutcome::Unresolved
        };
        Ok(ReverseSearchResult {
            result: res,
            version: version.to_string(),
            routing: routing.debug,
        })
    }

    async fn query_reverse_shard(
        &self,
        version: &str,
        shard_id: &str,
        collection: &StacCollection,
        lat: f64,
        lon: f64,
    ) -> Result<Option<ReverseResult>> {
        // Get item metadata from embedded items in reverse-collection.json
        let item = self
            .get_embedded_item(collection, shard_id)
            .ok_or_else(|| not_found(format!("reverse shard {} in collection", shard_id)))?;

        let shard_key = format!("{}/{}", version, item.href.trim_start_matches("./"));
        let (db, _) = self.load_shard_db(&shard_key, item.has_wkb).await?;
        if item.has_wkb && !db.has_wkb() {
            return Err(Error::RustError(format!(
                "Missing polygon metadata in {shard_key}"
            )));
        }

        let result = db
            .reverse_geocode(lat, lon)
            .map_err(|e| Error::RustError(format!("Reverse geocode failed: {}", e)))?;

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stac::catalog::collection_with_bboxes;
    use geocoder_core::routing::ReverseCountryDecision;

    #[test]
    fn head_is_only_a_fallback_for_incomplete_polygon_coverage() {
        assert!(needs_head(0, 0)); // no country bounds
        assert!(needs_head(2, 0)); // legacy country shards
        assert!(needs_head(4, 3)); // candidate cap
        assert!(needs_head(2, 1)); // one unavailable
        assert!(!needs_head(1, 1));
        assert!(!needs_head(2, 2));
    }

    // The exhaustive routing/geometry cases live in `geocoder_core::routing`.
    // These tests only cover the Worker adapter: that it reads STAC bboxes and
    // honors the HEAD skip while wiring the collection into core.

    #[test]
    fn adapter_routes_stac_collection_and_skips_head() {
        let collection = collection_with_bboxes(&[
            // A world-spanning HEAD must not route or add ambiguity.
            ("HEAD", Some([-180.0, -90.0, 180.0, 90.0])),
            ("JP", Some([122.0, 20.0, 154.0, 46.0])),
            ("US", Some([-125.0, 24.0, -66.0, 50.0])),
        ]);

        let route = ShardLoader::select_reverse_route(&collection, 35.68, 139.65);
        assert_eq!(route.shards, vec!["JP"]);
        assert_eq!(
            route.debug.country_decision,
            ReverseCountryDecision::UniqueBbox
        );
        assert_eq!(route.debug.selected_country, Some("JP".to_string()));
    }

    #[test]
    fn adapter_falls_through_on_ambiguous_overlap() {
        let collection = collection_with_bboxes(&[
            ("CA", Some([-141.0, 41.0, -52.0, 83.0])),
            ("US", Some([-125.0, 24.0, -66.0, 50.0])),
        ]);

        let route = ShardLoader::select_reverse_route(&collection, 45.0, -100.0);
        assert!(route.shards.is_empty());
        assert_eq!(
            route.debug.country_decision,
            ReverseCountryDecision::AmbiguousBbox
        );
        assert_eq!(route.debug.bbox_candidates, vec!["CA", "US"]);
        assert!(route.exact_candidates.is_empty());
    }

    #[test]
    fn overlap_only_probes_country_shards_advertising_polygons() {
        let mut collection = collection_with_bboxes(&[
            ("BT", Some([88.7, 26.7, 92.2, 28.4])),
            ("CN", Some([73.5, 18.0, 135.1, 53.6])),
            ("IN", Some([68.0, 6.0, 97.5, 35.7])),
        ]);
        for id in ["CN", "BT"] {
            collection.items.get_mut(id).unwrap().has_wkb = true;
        }
        let route = ShardLoader::select_reverse_route(&collection, 27.4716, 89.6386);
        assert_eq!(route.exact_candidates, vec!["BT", "CN"]);
        assert_eq!(route.debug.bbox_candidate_count, 3);
    }
}
