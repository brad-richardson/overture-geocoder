//! PROTOTYPE Worker: answers `/v2/forward` from the search-engine-layout
//! index in R2, reading it by byte range. Exists to measure real latency,
//! reads and CPU for that layout; it shares nothing with the production
//! Worker.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use geocoder_proto::api::forward;
use geocoder_proto::search::{Index, Storage, Tables};
use worker::{event, Bucket, Context, Date, Env, Method, Request, Response, Result};

thread_local! {
    /// The in-memory tables of the index named by `INDEX_PREFIX`, loaded by
    /// the first request an isolate serves.
    static TABLES: RefCell<Option<(String, Rc<Tables>)>> = const { RefCell::new(None) };
}

/// Most bytes of index blocks an isolate keeps for later queries.
const BLOCK_CACHE_BYTES: usize = 16 << 20;
/// Larger reads are not kept.
const BLOCK_CACHE_MAX_ENTRY: usize = 256 << 10;

/// Blocks this isolate has read, for the queries after this one: dictionary
/// blocks of common words, pages of well-known place names, the records of a
/// result asked for again. Least recently used go first.
/// Object key, offset, length.
type BlockKey = (String, u64, usize);

#[derive(Default)]
struct BlockCache {
    blocks: HashMap<BlockKey, (Rc<Vec<u8>>, u64)>,
    bytes: usize,
    clock: u64,
}

impl BlockCache {
    fn get(&mut self, key: &BlockKey) -> Option<Rc<Vec<u8>>> {
        self.clock += 1;
        let clock = self.clock;
        self.blocks.get_mut(key).map(|(block, used)| {
            *used = clock;
            Rc::clone(block)
        })
    }

    fn put(&mut self, key: BlockKey, block: Rc<Vec<u8>>) {
        if block.len() > BLOCK_CACHE_MAX_ENTRY {
            return;
        }
        self.clock += 1;
        self.bytes += block.len();
        if let Some((old, _)) = self.blocks.insert(key, (block, self.clock)) {
            self.bytes -= old.len();
        }
        if self.bytes > BLOCK_CACHE_BYTES {
            // Drop the least recently used quarter.
            let mut ages: Vec<u64> = self.blocks.values().map(|(_, used)| *used).collect();
            ages.sort_unstable();
            let cut = ages[ages.len() / 4];
            self.blocks.retain(|_, (_, used)| *used > cut);
            self.bytes = self.blocks.values().map(|(block, _)| block.len()).sum();
        }
    }
}

thread_local! {
    static BLOCKS: RefCell<BlockCache> = RefCell::new(BlockCache::default());
}

struct R2Storage {
    bucket: Bucket,
    prefix: String,
    /// Milliseconds spent in each range read of this request.
    timings: RefCell<Vec<u64>>,
    /// Reads of this request answered from the isolate's block cache.
    cached: std::cell::Cell<u64>,
    /// Whether to use the block cache (`cache=0` turns it off, to measure
    /// what a query costs with nothing remembered).
    use_cache: bool,
}

impl Storage for R2Storage {
    async fn read(
        &self,
        file: &str,
        offset: u64,
        length: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        let key = (format!("{}{file}", self.prefix), offset, length);
        if self.use_cache {
            if let Some(block) = BLOCKS.with(|blocks| blocks.borrow_mut().get(&key)) {
                self.cached.set(self.cached.get() + 1);
                return Ok(block.to_vec());
            }
        }
        let started = Date::now().as_millis();
        let bytes = self.read_range(file, offset, length).await;
        self.timings
            .borrow_mut()
            .push(Date::now().as_millis().saturating_sub(started));
        if let (true, Ok(bytes)) = (self.use_cache, &bytes) {
            BLOCKS.with(|blocks| blocks.borrow_mut().put(key, Rc::new(bytes.clone())));
        }
        bytes
    }

    async fn read_all(&self, file: &str) -> std::result::Result<Vec<u8>, String> {
        let object = self
            .bucket
            .get(format!("{}{file}", self.prefix))
            .execute()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("{file} missing"))?;
        let body = object.body().ok_or_else(|| "no body".to_string())?;
        body.bytes().await.map_err(|error| error.to_string())
    }

    async fn size(&self, file: &str) -> std::result::Result<Option<u64>, String> {
        Ok(self
            .bucket
            .head(format!("{}{file}", self.prefix))
            .await
            .map_err(|error| error.to_string())?
            .map(|object| object.size()))
    }
}

impl R2Storage {
    async fn read_range(
        &self,
        file: &str,
        offset: u64,
        length: usize,
    ) -> std::result::Result<Vec<u8>, String> {
        let object = self
            .bucket
            .get(format!("{}{file}", self.prefix))
            .range(worker::Range::OffsetWithLength {
                offset,
                length: length as u64,
            })
            .execute()
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "object missing".to_string())?;
        let body = object.body().ok_or_else(|| "no body".to_string())?;
        body.bytes().await.map_err(|error| error.to_string())
    }
}

/// Time raw range reads, to tell what one read costs from what the search
/// does with it: `/diag?file=postings.bin&length=57344&n=12&mode=seq|par`.
/// Offsets are spread evenly over the file.
async fn diag(storage: &R2Storage, params: &HashMap<String, String>) -> serde_json::Value {
    const FILES: [&str; 7] = [
        "postings.bin",
        "records.bin",
        "terms.dict",
        "areas.bin",
        "fuzzy.bin",
        "numbers.bin",
        "locality.bin",
    ];
    let file = params.get("file").map_or("postings.bin", String::as_str);
    // Test objects under `diag/` are addressed by their whole key.
    let test_objects = R2Storage {
        bucket: storage.bucket.clone(),
        prefix: String::new(),
        timings: RefCell::new(Vec::new()),
        cached: std::cell::Cell::new(0),
        use_cache: false,
    };
    let (storage, file) = match params.get("key") {
        Some(key) if key.starts_with("diag/") => (&test_objects, key.as_str()),
        _ => (storage, file),
    };
    if !FILES.contains(&file) && !file.starts_with("diag/") {
        return serde_json::json!({"error": "unknown file"});
    }
    let number = |name: &str, default: u64, max: u64| {
        params
            .get(name)
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(default)
            .clamp(1, max)
    };
    let length = number("length", 57_344, 1 << 20);
    let file = if params.contains_key("spread") && !file.starts_with("diag/") {
        return serde_json::json!({"error": "spread is for diag/ keys"});
    } else {
        file
    };
    let count = number("n", 12, 24);
    let seed = number("seed", 1, u64::MAX);
    // `spread=K&first=F`: read object `<key><F+i mod K>` for the i-th read, to
    // time many small objects instead of ranges of one.
    let spread = params
        .get("spread")
        .and_then(|value| value.parse::<u64>().ok());
    let first = number("first", 1, u64::MAX) - 1;
    let keys: Vec<String> = (0..count)
        .map(|at| match spread {
            Some(objects) => format!("{file}{}", (first + at) % objects.max(1)),
            None => file.to_string(),
        })
        .collect();
    let size = match storage.size(&keys[0]).await {
        Ok(Some(size)) => size,
        _ => return serde_json::json!({"error": "no such object"}),
    };
    let offsets: Vec<u64> = (0..count)
        .map(|at| {
            let mixed = (at + 1)
                .wrapping_mul(seed)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
            mixed % (size - length).max(1)
        })
        .collect();
    let started = Date::now().as_millis();
    let parallel = params.get("mode").is_some_and(|mode| mode == "par");
    let mut failures = 0;
    if parallel {
        let reads = offsets
            .iter()
            .zip(&keys)
            .map(|(&offset, key)| storage.read(key, offset, length as usize));
        for result in geocoder_proto::search::join_all(reads).await {
            failures += usize::from(result.is_err());
        }
    } else {
        for (&offset, key) in offsets.iter().zip(&keys) {
            failures += usize::from(storage.read(key, offset, length as usize).await.is_err());
        }
    }
    serde_json::json!({
        "file": file, "size": size, "length": length, "parallel": parallel,
        "total_ms": Date::now().as_millis().saturating_sub(started),
        "read_ms": *storage.timings.borrow(), "failures": failures,
    })
}

fn json(status: u16, body: &serde_json::Value) -> Result<Response> {
    let mut response = Response::ok(body.to_string())?.with_status(status);
    response
        .headers_mut()
        .set("Content-Type", "application/geo+json; charset=utf-8")?;
    Ok(response)
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();
    let started = Date::now().as_millis();
    if !matches!(req.method(), Method::Get | Method::Head) {
        return Response::error("Method not allowed", 405);
    }
    let url = req.url()?;
    let prefix = env.var("INDEX_PREFIX")?.to_string();
    match url.path() {
        "/health" => {
            return json(
                200,
                &serde_json::json!({"status": "ok", "engine": "proto", "index": prefix}),
            )
        }
        "/v2/forward" | "/proto/v2/forward" | "/diag" => {}
        _ => return Response::error("Not found", 404),
    }
    let ip = req
        .headers()
        .get("CF-Connecting-IP")
        .ok()
        .flatten()
        .unwrap_or_else(|| "unknown".to_string());
    if let Ok(limiter) = env.rate_limiter("RATE_LIMITER") {
        if let Ok(outcome) = limiter.limit(ip).await {
            if !outcome.success {
                let mut response = Response::error("Rate limit exceeded", 429)?;
                response.headers_mut().set("Retry-After", "60")?;
                return Ok(response);
            }
        }
    }
    let storage = R2Storage {
        bucket: env.bucket("INDEX_BUCKET")?,
        prefix: prefix.clone(),
        timings: RefCell::new(Vec::new()),
        cached: std::cell::Cell::new(0),
        use_cache: !url
            .query_pairs()
            .any(|(key, value)| key == "cache" && value == "0"),
    };
    if url.path() == "/diag" {
        let params: HashMap<String, String> = url
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        return json(200, &diag(&storage, &params).await);
    }
    let held = TABLES.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(loaded, _)| *loaded == prefix)
            .map(|(_, tables)| Rc::clone(tables))
    });
    let cold = held.is_none();
    let tables = match held {
        Some(tables) => tables,
        None => match Tables::load(&storage).await {
            Ok(tables) => {
                let tables = Rc::new(tables);
                TABLES.with(|slot| *slot.borrow_mut() = Some((prefix, Rc::clone(&tables))));
                tables
            }
            Err(message) => {
                return json(
                    503,
                    &serde_json::json!({"error": "index_unavailable", "message": message}),
                )
            }
        },
    };
    let loaded = Date::now().as_millis();
    let params: HashMap<String, String> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let index = Index::new(storage, tables);
    let (status, body, reads, bytes) = forward(&index, &params).await;
    let finished = Date::now().as_millis();
    let read_ms: Vec<String> = index
        .storage()
        .timings
        .borrow()
        .iter()
        .map(u64::to_string)
        .collect();
    let mut response = json(status, &body)?;
    let headers = response.headers_mut();
    headers.set("X-Storage-Reads", &reads.to_string())?;
    headers.set("X-Storage-Bytes", &bytes.to_string())?;
    headers.set("X-Query-Ms", &(finished - loaded).to_string())?;
    headers.set("X-Tables-Ms", &(loaded - started).to_string())?;
    headers.set("X-Read-Ms", &read_ms.join(","))?;
    headers.set("X-Cache-Hits", &index.storage().cached.get().to_string())?;
    headers.set("X-Cold", if cold { "1" } else { "0" })?;
    headers.set("Cache-Control", "no-store")?;
    Ok(response)
}
