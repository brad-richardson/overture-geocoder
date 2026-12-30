//! R2, edge (Cache API), and isolate-level caching primitives.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use bytes::Bytes;
use geocoder_core::Database;
use worker::js_sys::Uint8Array;
use worker::wasm_bindgen_futures::JsFuture;
use worker::*;

use super::{not_found, ShardLoader};

// Cache TTLs for different resource types
pub(crate) const CATALOG_CACHE_TTL: u64 = 300; // 5 minutes - need fresh version pointers
                                               // SQLite shards and collection JSON under a {version}/ prefix are never
                                               // rewritten (versioned paths = natural invalidation), so cache them at
                                               // the edge for a week.
pub(crate) const IMMUTABLE_CACHE_TTL: u64 = 7 * 24 * 3600;
// The id-index is NOT immutable: patch-id-stage rebuilds
// {version}/id-index/*.parquet and re-uploads id-meta.json in place with no
// cache purge. A stale cached footer combined with a rewritten file yields
// garbage range reads (non-retriable 500s), so bound the exposure to an
// hour instead of a week.
pub(crate) const ID_INDEX_CACHE_TTL: u64 = 3600;

// Cache key prefix (uses custom domain for Cache API to work)
const CACHE_PREFIX: &str = "https://geocoder.bradr.dev/__cache/";

const NEGATIVE_CACHE_TTL: u64 = 30; // 30 seconds - avoids hammering R2 for missing objects

// Isolate-level (in-memory) cache limits. Workers isolates persist across
// requests; keeping deserialized shard databases in memory lets warm
// requests skip the Cache API round trip and the SQLite deserialize copy.
//
// The byte budget is the real memory bound (isolates have 128 MB, and wasm
// linear memory never shrinks, so it is kept well under half). The entry cap
// only stops the Vec scans from growing: most country shards are 0.1-2 MB, so
// the old cap of 4 evicted long before the byte budget mattered, and a single
// search touches HEAD plus one or two country shards.
const DB_CACHE_MAX_BYTES: usize = 48 * 1024 * 1024;
// Repeatedly replacing variable-sized polygons fragments the wasm heap.
// Reserve additional headroom for SQLite and the runtime's body buffers.
const POLYGON_CACHE_MAX_BYTES: usize = 24 * 1024 * 1024;
const DB_CACHE_MAX_ENTRIES: usize = 32;
// Catalog/collection JSON memo TTL. Short: this bounds how stale the
// version pointer can be within one isolate.
pub(crate) const TEXT_MEMO_TTL_MS: u64 = 60_000;
const TEXT_MEMO_MAX_ENTRIES: usize = 64;
const TEXT_MEMO_MAX_BYTES: usize = 4 * 1024 * 1024;

thread_local! {
    /// Deserialized shard databases keyed by versioned R2 key (immutable
    /// content). Vec ordered LRU-last; evicted by byte budget + entry count.
    static DB_CACHE: RefCell<Vec<(String, Rc<Database>, usize)>> =
        const { RefCell::new(Vec::new()) };
    /// Small JSON texts (catalog/collections/id-meta) with expiry timestamps.
    static TEXT_MEMO: RefCell<HashMap<String, (Option<String>, u64)>> =
        RefCell::new(HashMap::new());
}

/// Keep full shard bodies in the runtime until SQLite has allocated its
/// destination. A Vec plus a deferred edge-cache copy of a 14 MiB shard
/// can push a busy isolate past its memory budget.
struct ShardReader(Uint8Array);

impl std::io::Read for ShardReader {
    fn read(&mut self, dest: &mut [u8]) -> std::io::Result<usize> {
        let n = dest.len().min(self.0.length() as usize);
        self.0.subarray(0, n as u32).copy_to(&mut dest[..n]);
        self.0 = self.0.subarray(n as u32, self.0.length());
        Ok(n)
    }
}

async fn response_buffer(response: Response) -> Result<Uint8Array> {
    let response = web_sys::Response::from(response);
    let buffer = JsFuture::from(response.array_buffer()?).await?;
    Ok(Uint8Array::new(&buffer))
}

impl ShardLoader {
    async fn cache_put_bytes_background(&self, cache_key: String, bytes: Bytes, ttl: u64) {
        self.cache_put_background(cache_key, ttl, move || Response::from_bytes(bytes.to_vec()))
            .await;
    }

    /// Construct the cache response in the deferred future so copying the
    /// body does not delay the caller. Cache writes are best effort.
    async fn cache_put_background(
        &self,
        cache_key: String,
        ttl: u64,
        make_response: impl FnOnce() -> Result<Response> + 'static,
    ) {
        let put = async move {
            let result: Result<()> = async {
                let headers = Headers::new();
                headers.set("Cache-Control", &format!("s-maxage={}", ttl))?;
                headers.set("Content-Type", "application/octet-stream")?;
                let response = make_response()?.with_headers(headers);
                let request = Request::new(&cache_key, Method::Get)?;
                Cache::default().put(&request, response).await
            }
            .await;
            if let Err(e) = result {
                console_log!("Cache PUT failed for {}: {:?}", cache_key, e);
            }
        };
        match &self.ctx {
            Some(ctx) => ctx.wait_until(put),
            None => put.await,
        }
    }

    /// Fetch from R2 with edge caching via Cache API.
    ///
    /// Caches both positive results (with the caller's TTL) and negative results
    /// (object not found, with a short TTL) to avoid hammering R2 during deployments.
    pub(crate) async fn cached_get(&self, key: &str, ttl: u64) -> Result<Option<Bytes>> {
        Ok(self
            .cached_buffer(key, ttl)
            .await?
            .map(|bytes| Bytes::from(bytes.to_vec())))
    }

    async fn cached_buffer(&self, key: &str, ttl: u64) -> Result<Option<Uint8Array>> {
        let cache_key = format!("{}{}", CACHE_PREFIX, key);
        let request = Request::new(&cache_key, Method::Get)?;
        if let Some(response) = self.cache.get(&request, false).await? {
            let bytes = response_buffer(response).await?;
            self.metrics.edge_hit(bytes.length() as usize);
            // Empty body is our negative-cache sentinel.
            return Ok((bytes.length() != 0).then_some(bytes));
        }

        if let Some(obj) = self.bucket.get(key).execute().await? {
            let body = obj
                .body()
                .ok_or_else(|| Error::RustError("Empty object".into()))?;
            let bytes = response_buffer(Response::from_body(body.response_body()?)?).await?;
            self.metrics.r2_read(bytes.length() as usize);
            let cached = bytes.clone();
            self.cache_put_background(cache_key, ttl, move || {
                Ok(web_sys::Response::new_with_opt_js_u8_array(Some(&cached))?.into())
            })
            .await;
            return Ok(Some(bytes));
        }
        self.metrics.r2_read(0);

        // Cache the negative result (empty body sentinel) with a short TTL to avoid
        // repeated R2 GETs for objects that don't exist yet during deployments
        self.cache_put_bytes_background(cache_key, Bytes::new(), NEGATIVE_CACHE_TTL)
            .await;

        Ok(None)
    }

    /// Range-read part of an R2 object with edge caching (id-index TTL:
    /// patch runs can rewrite these files in place).
    /// Used for parquet row groups, which are re-read often by ID lookups.
    pub(crate) async fn cached_range_read(
        &self,
        key: &str,
        offset: u64,
        length: u64,
    ) -> Result<Option<Bytes>> {
        let cache_key = format!("{}{}__r{}-{}", CACHE_PREFIX, key, offset, length);

        let request = Request::new(&cache_key, Method::Get)?;
        if let Some(mut response) = self.cache.get(&request, false).await? {
            let bytes = response.bytes().await?;
            self.metrics.edge_hit(bytes.len());
            if bytes.is_empty() {
                return Ok(None);
            }
            if bytes.len() as u64 != length {
                return Err(Error::RustError(
                    "Cached range length differs from requested extent".into(),
                ));
            }
            console_log!("Cache HIT range: {} ({}..{})", key, offset, offset + length);
            return Ok(Some(Bytes::from(bytes)));
        }

        let obj = self
            .bucket
            .get(key)
            .range(worker::Range::OffsetWithLength { offset, length })
            .execute()
            .await?;
        let Some(obj) = obj else {
            self.metrics.r2_read(0);
            self.cache_put_bytes_background(cache_key, Bytes::new(), NEGATIVE_CACHE_TTL)
                .await;
            return Ok(None);
        };
        let body = obj
            .body()
            .ok_or_else(|| Error::RustError("Empty range body".into()))?;
        let bytes = Bytes::from(body.bytes().await?);
        self.metrics.r2_read(bytes.len());
        if bytes.len() as u64 != length {
            return Err(Error::RustError(
                "R2 range length differs from requested extent".into(),
            ));
        }
        self.cache_put_bytes_background(cache_key, bytes.clone(), ID_INDEX_CACHE_TTL)
            .await;

        Ok(Some(bytes))
    }

    /// Fetch small JSON text with an isolate-level memo in front of the edge
    /// cache. Saves a Cache API round trip per request for catalog/collection
    /// metadata; the memo TTL bounds staleness within an isolate.
    pub(crate) async fn memoized_get_text(&self, key: &str, ttl: u64) -> Result<Option<String>> {
        let now = Date::now().as_millis();
        let memoized = TEXT_MEMO.with(|memo| {
            memo.borrow()
                .get(key)
                .filter(|(_, expires)| *expires > now)
                .map(|(text, _)| text.clone())
        });
        if let Some(text) = memoized {
            return Ok(text);
        }

        let text = self.cached_get_text(key, ttl).await?;
        TEXT_MEMO.with(|memo| {
            let mut memo = memo.borrow_mut();
            let incoming_bytes = text.as_ref().map_or(0, String::len);
            if incoming_bytes <= TEXT_MEMO_MAX_BYTES {
                bound_text_memo(&mut memo, key, now, incoming_bytes);
                memo.insert(key.to_string(), (text.clone(), now + TEXT_MEMO_TTL_MS));
            }
        });
        Ok(text)
    }

    /// Fetch text from R2 with caching.
    pub(crate) async fn cached_get_text(&self, key: &str, ttl: u64) -> Result<Option<String>> {
        match self.cached_get(key, ttl).await? {
            Some(bytes) => {
                let text = std::str::from_utf8(&bytes)
                    .map_err(|e| Error::RustError(format!("Invalid UTF-8: {}", e)))?;
                Ok(Some(text.to_owned()))
            }
            None => Ok(None),
        }
    }

    /// Fetch parquet suffix (footer) from R2 with edge caching.
    ///
    /// Returns (file_size, tail_bytes) on success, None if the object doesn't exist.
    /// The cache value is: 8 bytes (file_size as u64 LE) + raw suffix bytes.
    /// `suffix_size` defaults to 32KB which covers typical parquet footers;
    /// callers retry with a larger size when the footer overflows it.
    pub(crate) async fn cached_suffix_read(
        &self,
        key: &str,
        suffix_size: u64,
    ) -> Result<Option<(u64, Bytes)>> {
        let cache_key = format!("{}{}__suffix{}", CACHE_PREFIX, key, suffix_size);

        // Try cache first
        let request = Request::new(&cache_key, Method::Get)?;
        if let Some(mut response) = self.cache.get(&request, false).await? {
            let bytes = response.bytes().await?;
            self.metrics.edge_hit(bytes.len());
            if bytes.is_empty() {
                console_log!("Cache HIT (negative suffix): {}", key);
                return Ok(None);
            }
            if bytes.len() > 8 {
                let file_size = u64::from_le_bytes(bytes[..8].try_into().unwrap());
                let tail_bytes = Bytes::from(bytes[8..].to_vec());
                console_log!("Cache HIT suffix: {} ({}B)", key, tail_bytes.len());
                return Ok(Some((file_size, tail_bytes)));
            }
        }

        console_log!("Cache MISS suffix: {}", key);

        // Fetch suffix from R2
        let obj = self
            .bucket
            .get(key)
            .range(worker::Range::Suffix {
                suffix: suffix_size,
            })
            .execute()
            .await?;
        let obj = match obj {
            Some(o) => o,
            None => {
                // Negative cache
                self.metrics.r2_read(0);
                self.cache_put_bytes_background(cache_key, Bytes::new(), NEGATIVE_CACHE_TTL)
                    .await;
                return Ok(None);
            }
        };
        let file_size = obj.size();
        let body = obj
            .body()
            .ok_or_else(|| Error::RustError("Empty body on suffix read".into()))?;
        let tail_bytes = Bytes::from(body.bytes().await?);
        self.metrics.r2_read(tail_bytes.len());

        // Store in cache: 8 bytes file_size + suffix bytes
        let mut cache_bytes = Vec::with_capacity(8 + tail_bytes.len());
        cache_bytes.extend_from_slice(&file_size.to_le_bytes());
        cache_bytes.extend_from_slice(&tail_bytes);
        self.cache_put_bytes_background(cache_key, Bytes::from(cache_bytes), ID_INDEX_CACHE_TTL)
            .await;

        Ok(Some((file_size, tail_bytes)))
    }

    /// Load a shard database, preferring the isolate-level cache, then the
    /// edge cache, then R2. Returns the database and its serialized size.
    pub(crate) async fn load_shard_db(
        &self,
        shard_key: &str,
        has_polygons: bool,
    ) -> Result<(Rc<Database>, usize)> {
        let budget = if has_polygons {
            POLYGON_CACHE_MAX_BYTES
        } else {
            DB_CACHE_MAX_BYTES
        };
        let cached = DB_CACHE.with(|c| {
            let mut cache = c.borrow_mut();
            cache
                .iter()
                .position(|(k, _, _)| k == shard_key)
                .map(|pos| {
                    // Move to MRU position (end of the Vec)
                    let entry = cache.remove(pos);
                    let hit = (Rc::clone(&entry.1), entry.2);
                    cache.push(entry);
                    hit
                })
        });
        if let Some((db, size)) = cached {
            console_log!("DB cache HIT: {}", shard_key);
            self.metrics.db_cache_hit();
            return Ok((db, size));
        }

        let shard_bytes = self
            .cached_buffer(shard_key, IMMUTABLE_CACHE_TTL)
            .await?
            .ok_or_else(|| not_found(format!("shard {}", shard_key)))?;
        let size = shard_bytes.length() as usize;

        // No await between eviction and insertion. Another request may have
        // filled the cache while we fetched the buffer.
        DB_CACHE.with(|c| {
            let mut cache = c.borrow_mut();
            if let Some((_, db, size)) = cache.iter().find(|(key, _, _)| key == shard_key) {
                return Ok((Rc::clone(db), *size));
            }
            while !cache.is_empty()
                && (cache.len() >= DB_CACHE_MAX_ENTRIES
                    || cache.iter().map(|(_, _, s)| *s).sum::<usize>() + size > budget)
            {
                cache.remove(0);
            }
            let db = Rc::new(
                Database::from_reader(ShardReader(shard_bytes), size).map_err(|e| {
                    Error::RustError(format!(
                        "Failed to open shard database {}: {}",
                        shard_key, e
                    ))
                })?,
            );
            self.metrics.db_loaded(size);
            if db_cacheable(size, budget) {
                cache.push((shard_key.to_string(), Rc::clone(&db), size));
            }
            Ok((db, size))
        })
    }
}

fn db_cacheable(size: usize, budget: usize) -> bool {
    size <= budget
}

fn bound_text_memo(
    memo: &mut HashMap<String, (Option<String>, u64)>,
    incoming_key: &str,
    now: u64,
    incoming_bytes: usize,
) {
    memo.retain(|_, (_, expires)| *expires > now);
    // The caller inserts the incoming value immediately afterward. Remove a
    // previous value for that key so replacement with a larger body is also
    // charged against the byte budget.
    memo.remove(incoming_key);
    while memo.len() >= TEXT_MEMO_MAX_ENTRIES
        || memo
            .values()
            .map(|(text, _)| text.as_ref().map_or(0, String::len))
            .sum::<usize>()
            .saturating_add(incoming_bytes)
            > TEXT_MEMO_MAX_BYTES
    {
        if let Some(oldest) = memo
            .iter()
            .min_by_key(|(_, (_, expires))| *expires)
            .map(|(key, _)| key.clone())
        {
            memo.remove(&oldest);
        } else {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        bound_text_memo, db_cacheable, DB_CACHE_MAX_BYTES, POLYGON_CACHE_MAX_BYTES,
        TEXT_MEMO_MAX_BYTES, TEXT_MEMO_MAX_ENTRIES,
    };

    #[test]
    fn text_memo_is_strictly_bounded_after_expiry_cleanup() {
        let mut memo = (0..TEXT_MEMO_MAX_ENTRIES)
            .map(|index| {
                (
                    format!("key-{index}"),
                    (Some(String::new()), index as u64 + 10),
                )
            })
            .collect::<HashMap<_, _>>();
        bound_text_memo(&mut memo, "incoming", 0, 0);
        assert_eq!(memo.len(), TEXT_MEMO_MAX_ENTRIES - 1);
        assert!(!memo.contains_key("key-0"));

        memo.insert("incoming".into(), (None, 100));
        bound_text_memo(&mut memo, "incoming", 50, 0);
        memo.insert("incoming".into(), (None, 100));
        assert!(memo.len() <= TEXT_MEMO_MAX_ENTRIES);
    }

    #[test]
    fn maximum_text_replacement_evicts_every_other_retained_body() {
        let mut memo = HashMap::from([
            ("incoming".into(), (Some("old".into()), 30)),
            ("oldest".into(), (Some("a".repeat(1024)), 10)),
            ("newer".into(), (Some("b".repeat(1024)), 20)),
        ]);
        bound_text_memo(&mut memo, "incoming", 0, TEXT_MEMO_MAX_BYTES);
        memo.insert(
            "incoming".into(),
            (Some("x".repeat(TEXT_MEMO_MAX_BYTES)), 100),
        );
        assert_eq!(memo.len(), 1);
        assert_eq!(
            memo.values()
                .map(|(text, _)| text.as_ref().map_or(0, String::len))
                .sum::<usize>(),
            TEXT_MEMO_MAX_BYTES
        );
    }

    #[test]
    fn oversize_database_is_not_admitted_to_the_isolate_cache() {
        for budget in [DB_CACHE_MAX_BYTES, POLYGON_CACHE_MAX_BYTES] {
            assert!(db_cacheable(budget, budget));
            assert!(!db_cacheable(budget + 1, budget));
        }
    }
}
