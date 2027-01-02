//! A POI can have the exact venue name and a misplaced point. Check
//! independent building evidence before preferring a more specific name.
use super::{
    haversine_km, tokenize_query, Candidate, HashSet, Hit, Index, Interpretation, Mode, Query,
    Scope, Storage, FLAG_NAME_TOKENS_MASK,
};

// Same reach as the building-to-place name join during projection.
const ON_SITE_KM: f64 = 0.15;
// Keep an exact POI already at or near the venue, including large sites.
const DISTANT_KM: f64 = 0.5;

impl<S: Storage> Index<S> {
    pub(super) async fn prefer_landmark(
        &self,
        hits: &mut Vec<Hit>,
        candidates: &[Candidate],
        readings: &[Interpretation],
        query: &Query<'_>,
        scope: &Scope<'_>,
    ) {
        let Some(top) = hits.first() else { return };
        if top.kind != "poi"
            || !matches!(
                top.category.as_str(),
                "monument"
                    | "tourist_attraction"
                    | "museum"
                    | "art_museum"
                    | "history_museum"
                    | "castle"
                    | "palace"
                    | "opera_and_ballet"
                    | "theatre"
                    | "stadium_arena"
                    | "cathedral"
            )
        {
            return;
        }
        let Some(index) = top.exact_reading else {
            return;
        };
        let reading = &readings[index];
        if reading.number.is_some() || reading.postcode.is_some() {
            return;
        }
        let words = &reading.sequence;
        // The building projector emits zero source bits and a height prior
        // of 110–150. Use those as hints only. Recheck the actual record,
        // including its aliases and any town in the query.
        let Some(anchor) = candidates.iter().find(|c| {
            let e = c.entry;
            e.signals == 0
                && (110..=150).contains(&e.prominence)
                && usize::from(e.flags) == words.len()
                && c.interpretation == index
        }) else {
            return;
        };
        let point = anchor.entry;
        if haversine_km(top.lat, top.lon, point.lat(), point.lon()) < DISTANT_KM {
            return;
        }
        let mut batch = vec![anchor.clone()];
        if let Some(place) = candidates.iter().find(|c| {
            let e = c.entry;
            c.interpretation == anchor.interpretation
                && e.signals != 0
                && e.flags <= FLAG_NAME_TOKENS_MASK
                && e.prominence >= 100
                && haversine_km(point.lat(), point.lon(), e.lat(), e.lon()) <= ON_SITE_KM
        }) {
            batch.push(place.clone());
        } else if !query.filters.buildings() {
            return;
        }

        // Verify at most two finalists under the existing record budget.
        // Keep evidence separate so a filtered building never counts
        // towards the result limit and a failed check leaves hits intact.
        let mut evidence = Vec::new();
        self.verify_batch(
            &batch,
            readings,
            &Query {
                filters: query.filters.with_buildings(),
                ..*query
            },
            Mode::Strict,
            scope,
            &mut evidence,
            &mut HashSet::new(),
        )
        .await;
        let Some(building) = evidence.first().filter(|h| {
            h.kind == "building"
                && h.exact_reading == Some(index)
                && matches!(
                    h.category.as_str(),
                    "entertainment" | "stadium" | "civic" | "museum"
                )
        }) else {
            return;
        };
        let onsite = evidence.get(1).filter(|h| {
            h.kind == "poi"
                && h.category == top.category
                && haversine_km(building.lat, building.lon, h.lat, h.lon) <= ON_SITE_KM
                && tokenize_query(&h.name)
                    .windows(words.len())
                    .any(|w| w == words)
        });
        // Generic civic buildings need a second, on-site observation.
        if building.category == "civic" && onsite.is_none() {
            return;
        }
        let mut preferred = if query.filters.buildings() {
            building.clone()
        } else if let Some(poi) = onsite {
            poi.clone()
        } else {
            return;
        };
        // One presence signal above its namesake. Keep the original
        // geometry, layer and ID together and return the winner only once.
        preferred.score = top.score + 0.01;
        hits.retain(|h| h.id != preferred.id);
        hits.insert(0, preferred);
    }
}
