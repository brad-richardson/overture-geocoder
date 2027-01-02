//! Optional autocomplete tier. One sparse directory and one range-readable
//! file of self-contained Snappy pages. Nothing here runs on submit.
use crate::format::{split_row, FIELD_EXTRA, FIELD_KIND};
use crate::search::{haversine_km, Hit, Numbered, Query, Storage};
use futures_util::lock::Mutex;
use std::collections::HashSet;
use std::rc::Rc;

pub(crate) use crate::text::prefix_key as key;

/// Shared by requests for one immutable version. Serialize cold loads, remember
/// an absent tier, and retry storage failures on the next request.
#[derive(Default)]
pub struct Cache(Mutex<Option<Option<Rc<Directory>>>>);

impl Cache {
    /// Build a private cache before sharing it across Worker requests. A
    /// directory can be absent on an older generation (cached as None).
    pub async fn open<S: Storage>(storage: &S) -> Result<Self, String> {
        let cache = Self::default();
        cache.load(storage).await?;
        Ok(cache)
    }

    pub(crate) async fn load<S: Storage>(
        &self,
        storage: &S,
    ) -> Result<Option<Rc<Directory>>, String> {
        let mut slot = self.0.lock().await;
        if let Some(loaded) = slot.as_ref() {
            return Ok(loaded.clone());
        }
        let meta: serde_json::Value = serde_json::from_slice(&storage.read_all("meta.json").await?)
            .map_err(|e| e.to_string())?;
        let loaded = match meta.get("suggestions") {
            None if meta.is_object() => None,
            Some(version) if version == VERSION => Some(Rc::new(Directory::parse(
                &storage.read_all("suggest.idx").await?,
            )?)),
            _ => return Err("unsupported suggestion index".into()),
        };
        *slot = Some(loaded.clone());
        Ok(loaded)
    }
}

pub(crate) const VERSION: &str = "prefix-v1";
const MAX_RAW: usize = 512 * 1024;

type Page = (String, u64, usize);
pub(crate) struct Directory {
    leaves: Vec<Page>,
    summaries: Vec<Page>,
}

impl Directory {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let mut leaves: Vec<Page> = Vec::new();
        let mut summaries: Vec<Page> = Vec::new();
        let mut offset = 0u64;
        for line in std::str::from_utf8(bytes)
            .map_err(|_| "invalid suggestion index")?
            .lines()
        {
            let mut parts = line.splitn(3, '\t');
            let pages = match parts.next() {
                Some("L") if summaries.is_empty() => &mut leaves,
                Some("S") => &mut summaries,
                _ => return Err("invalid suggestion page type".into()),
            };
            let len = parts
                .next()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|n| (1..=snap::raw::max_compress_len(MAX_RAW)).contains(n))
                .ok_or("invalid suggestion page size")?;
            let last = parts
                .next()
                .filter(|k| !k.is_empty())
                .ok_or("empty suggestion key")?;
            if pages.last().is_some_and(|p| p.0.as_str() > last) {
                return Err("unsorted suggestion index".into());
            }
            pages.push((last.to_owned(), offset, len));
            offset += len as u64;
        }
        if leaves.is_empty() {
            return Err("empty suggestion index".into());
        }
        Ok(Self { leaves, summaries })
    }

    /// If a prefix spans a page boundary, there is a summary for exactly
    /// that prefix. Otherwise all matches are in the first possible leaf.
    pub(crate) fn find(&self, prefix: &str) -> Option<(u64, usize)> {
        if prefix.is_empty() {
            return None;
        }
        let page = match self
            .summaries
            .binary_search_by(|p| p.0.as_str().cmp(prefix))
        {
            Ok(i) => &self.summaries[i],
            Err(_) => self
                .leaves
                .get(self.leaves.partition_point(|p| p.0.as_str() < prefix))?,
        };
        Some((page.1, page.2))
    }
}

pub(crate) fn rank(page: &[u8], prefix: &str, query: &Query<'_>) -> Result<Vec<Hit>, String> {
    let err = "invalid suggestion page";
    if !(1..=MAX_RAW).contains(&snap::raw::decompress_len(page).map_err(|_| err)?) {
        return Err(err.into());
    }
    let raw = snap::raw::Decoder::new()
        .decompress_vec(page)
        .map_err(|_| err)?;
    let mut hits = Vec::new();
    for line in std::str::from_utf8(&raw).map_err(|_| err)?.lines() {
        let (name, rest) = line.split_once('\t').ok_or(err)?;
        if !name.starts_with(prefix) {
            continue;
        }
        let (priority, record) = rest.split_once('\t').ok_or(err)?;
        let f = split_row(record).ok_or(err)?;
        let lat = f[8].parse::<f64>().map_err(|_| err)?;
        let lon = f[9].parse::<f64>().map_err(|_| err)?;
        let kind = f[FIELD_KIND];
        if !matches!(kind, "street" | "division" | "poi")
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
        {
            return Err(err.into());
        }
        if !query.filters.matches(kind, f[3], lon, lat) {
            continue;
        }
        let distance_km = query.proximity.map(|(x, y)| haversine_km(y, x, lat, lon));
        let mut score = f64::from(priority.parse::<i32>().map_err(|_| err)?);
        if name == prefix {
            score += 24.0;
        }
        if let Some(km) = distance_km {
            let near = 5.0 / (5.0 + km);
            score += 180.0
                * query
                    .viewbox
                    .map_or(near, |view| view.weight(lon, lat, near));
        }
        hits.push(Hit {
            id: f[0].into(),
            name: f[1].into(),
            brand: f[2].into(),
            category: f[3].into(),
            locality: f[4].into(),
            region: f[5].into(),
            country: f[6].into(),
            lat,
            lon,
            score,
            distance_km,
            match_kind: "prefix",
            kind: kind.into(),
            prominence: f[7].parse().map_err(|_| err)?,
            locality_matched: false,
            exact_reading: None,
            extra: f[FIELD_EXTRA].into(),
            postcode: String::new(),
            numbered: Numbered::No,
            housenumber: String::new(),
            unit: String::new(),
            street: String::new(),
        });
    }
    hits.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
    let mut seen = HashSet::new();
    hits.retain(|h| seen.insert(h.id.clone()));
    hits.truncate(query.limit);
    Ok(hits)
}

#[cfg(not(target_arch = "wasm32"))]
pub mod build;
