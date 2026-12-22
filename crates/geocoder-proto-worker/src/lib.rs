//! PROTOTYPE Worker: answers `/v2/forward` from the search-engine-layout
//! index in R2, reading it by byte range. Exists to measure real latency,
//! reads and CPU for that layout; it shares nothing with the production
//! Worker.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::Duration;

use futures_util::future::{select, Either, FutureExt, LocalBoxFuture, Shared};

use geocoder_proto::api::forward;
use geocoder_proto::search::{Index, Storage, Tables};
use worker::wasm_bindgen_futures::spawn_local;
use worker::{event, Bucket, Cache, Context, Date, Delay, Env, Method, Request, Response, Result};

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

/// Requests to R2 that may be open at once when `gate=1`. The platform
/// already makes requests past six wait; holding the line here as well lets
/// the wait be counted. Measured 2026-12-22: 6.7 of 20.8 requests per query
/// wait, and doing it here or leaving it to the platform takes the same time.
const CONNECTIONS: usize = 6;
/// Reads of one file this close together share a request unless the query
/// says otherwise. Measured 2026-12-22 on 400 queries: 3.3 fewer requests per
/// query (of 20.8) and a shorter tail, results unchanged.
const MERGE_GAP: u64 = 256 << 10;
/// Longest single request that merging neighbouring ranges may produce.
const MERGED_MAX: u64 = 1 << 20;

/// One request sent to R2: file, when it was asked for (ms since the query
/// began), ms waiting for a connection, ms on the wire, bytes, how many of
/// the search's reads it served, and whether a duplicate was sent.
struct Sent {
    file: String,
    asked: u64,
    waited: u64,
    took: u64,
    bytes: u64,
    served: usize,
    duplicated: bool,
}

/// Counters and the connection gate, shared with requests in flight.
struct Wire {
    began: u64,
    gate: bool,
    free: Cell<usize>,
    waiting: RefCell<Vec<Waker>>,
    sent: RefCell<Vec<Sent>>,
    /// Requests that had to wait for a connection.
    queued: Cell<u64>,
    /// Duplicates sent for slow requests, and how many of them answered first.
    duplicates: Cell<u64>,
    duplicate_wins: Cell<u64>,
    /// Reads of the search that rode along in another read's request.
    merged: Cell<u64>,
}

impl Wire {
    fn new(gate: bool) -> Rc<Self> {
        Rc::new(Self {
            began: Date::now().as_millis(),
            gate,
            free: Cell::new(CONNECTIONS),
            waiting: RefCell::new(Vec::new()),
            sent: RefCell::new(Vec::new()),
            queued: Cell::new(0),
            duplicates: Cell::new(0),
            duplicate_wins: Cell::new(0),
            merged: Cell::new(0),
        })
    }

    /// Waits for a connection. Returns whether it had to wait.
    async fn connect(self: &Rc<Self>) -> (Connection, bool) {
        let mut waited = false;
        std::future::poll_fn(|context| {
            if !self.gate || self.free.get() > 0 {
                self.free.set(self.free.get().saturating_sub(1));
                Poll::Ready(())
            } else {
                waited = true;
                self.waiting.borrow_mut().push(context.waker().clone());
                Poll::Pending
            }
        })
        .await;
        (Connection(Rc::clone(self)), waited)
    }
}

struct Connection(Rc<Wire>);

impl Drop for Connection {
    fn drop(&mut self) {
        if self.0.gate {
            self.0.free.set(self.0.free.get() + 1);
        }
        for waker in self.0.waiting.borrow_mut().drain(..) {
            waker.wake();
        }
    }
}

type Fetched = Rc<std::result::Result<Vec<u8>, String>>;
/// A request several reads wait on.
type SharedRequest = Shared<LocalBoxFuture<'static, Fetched>>;

/// A read waiting to be planned with the others asked for at the same moment.
struct Asked {
    key: String,
    offset: u64,
    length: u64,
    /// The request that will answer it, and where that request starts.
    answer: Rc<RefCell<Option<(SharedRequest, u64)>>>,
}

/// Lets every read asked for in the same step register before any is sent.
struct Step(bool);

impl Future for Step {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, context: &mut TaskContext<'_>) -> Poll<()> {
        if self.0 {
            Poll::Ready(())
        } else {
            self.0 = true;
            context.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

struct R2Storage {
    bucket: Bucket,
    prefix: String,
    wire: Rc<Wire>,
    /// Reads of this request answered from the isolate's block cache.
    cached: Cell<u64>,
    /// Whether to use the isolate's block cache (`mem=0` turns it off;
    /// `cache=0` turns off this and the data centre's cache, to measure what
    /// a query costs with nothing remembered).
    use_cache: bool,
    /// Send a slow request again after this many ms (`hedge=250`; 0 = never,
    /// the default). Measured 2026-12-22: at 250 ms it adds 3.8 requests per
    /// query and the duplicate answers first for 0.14 of them; no gain.
    duplicate_after: u64,
    /// Answer reads of one file that are at most this many bytes apart with
    /// one request (`merge=65536`; `merge=0` = each read is its own request).
    merge_gap: Option<u64>,
    asked: RefCell<Vec<Asked>>,
    /// Where blocks are kept in the data centre's cache: a made-up URL prefix
    /// holding the host and the index version, never anything of the query.
    /// `None` on workers.dev, where that cache does nothing, and with `edge=0`.
    edge: Option<String>,
    /// Lookups there that found the block, that did not, and ms spent asking.
    edge_hits: Cell<u64>,
    edge_misses: Cell<u64>,
    edge_ms: Cell<u64>,
    /// Blocks still being written there when the answer is ready.
    edge_writes: RefCell<Vec<LocalBoxFuture<'static, ()>>>,
}

/// How long the data centre may keep a block. Blocks never change: a new
/// index has a new prefix, so new keys.
const EDGE_SECONDS: u32 = 30 * 24 * 3600;

impl R2Storage {
    fn new(
        bucket: Bucket,
        prefix: String,
        params: &HashMap<String, String>,
        host: Option<&str>,
    ) -> Self {
        let number = |name: &str| params.get(name).and_then(|value| value.parse::<u64>().ok());
        let edge = host
            .filter(|host| !host.ends_with(".workers.dev"))
            .filter(|_| number("cache") != Some(0) && number("edge") != Some(0))
            .map(|host| format!("https://{host}/__block/{prefix}"));
        Self {
            edge,
            edge_hits: Cell::new(0),
            edge_misses: Cell::new(0),
            edge_ms: Cell::new(0),
            edge_writes: RefCell::new(Vec::new()),
            bucket,
            prefix,
            wire: Wire::new(number("gate") == Some(1)),
            cached: Cell::new(0),
            use_cache: number("cache") != Some(0) && number("mem") != Some(0),
            duplicate_after: number("hedge").unwrap_or(0).min(5000),
            merge_gap: match number("merge") {
                Some(0) => None,
                gap => Some(gap.unwrap_or(MERGE_GAP).min(MERGED_MAX)),
            },
            asked: RefCell::new(Vec::new()),
        }
    }

    /// Plans the reads asked for in this step: sorts them by file and offset
    /// and gives neighbours one request.
    fn plan(&self, gap: u64) {
        let mut asked = std::mem::take(&mut *self.asked.borrow_mut());
        if asked.is_empty() {
            return;
        }
        asked.sort_by(|a, b| (&a.key, a.offset).cmp(&(&b.key, b.offset)));
        let mut at = 0;
        while at < asked.len() {
            let start = asked[at].offset;
            let mut end = start + asked[at].length;
            let mut next = at + 1;
            while next < asked.len()
                && asked[next].key == asked[at].key
                && asked[next].offset <= end + gap
                && (asked[next].offset + asked[next].length).max(end) - start <= MERGED_MAX
            {
                end = end.max(asked[next].offset + asked[next].length);
                next += 1;
            }
            let wire = &self.wire;
            wire.merged.set(wire.merged.get() + (next - at - 1) as u64);
            let request = fetch(
                self.bucket.clone(),
                asked[at].key.clone(),
                start,
                end - start,
                self.duplicate_after,
                Rc::clone(wire),
                next - at,
            )
            .boxed_local()
            .shared();
            for one in &asked[at..next] {
                *one.answer.borrow_mut() = Some((request.clone(), start));
            }
            at = next;
        }
    }
}

/// One range of one object, sent again if it is slow.
async fn fetch(
    bucket: Bucket,
    key: String,
    offset: u64,
    length: u64,
    duplicate_after: u64,
    wire: Rc<Wire>,
    served: usize,
) -> Fetched {
    let asked = Date::now().as_millis();
    let file = key.clone();
    let (connection, waited) = wire.connect().await;
    if waited {
        wire.queued.set(wire.queued.get() + 1);
    }
    let started = Date::now().as_millis();
    let first = Box::pin(send(
        bucket.clone(),
        key.clone(),
        offset,
        length,
        connection,
    ));
    let mut duplicated = false;
    let bytes = if duplicate_after == 0 {
        first.await
    } else {
        let timer = Box::pin(Delay::from(Duration::from_millis(duplicate_after)));
        match select(first, timer).await {
            Either::Left((bytes, _)) => bytes,
            Either::Right(((), first)) => {
                duplicated = true;
                wire.duplicates.set(wire.duplicates.get() + 1);
                let again = Rc::clone(&wire);
                let second = Box::pin(async move {
                    let (connection, _) = again.connect().await;
                    send(bucket, key.clone(), offset, length, connection).await
                });
                // Whichever loses is left to finish, so its connection is
                // given back rather than abandoned half-read.
                match select(first, second).await {
                    Either::Left((bytes, other)) => {
                        if bytes.is_ok() {
                            spawn_local(async move { drop(other.await) });
                            bytes
                        } else {
                            other.await
                        }
                    }
                    Either::Right((bytes, other)) => {
                        if bytes.is_ok() {
                            wire.duplicate_wins.set(wire.duplicate_wins.get() + 1);
                            spawn_local(async move { drop(other.await) });
                            bytes
                        } else {
                            other.await
                        }
                    }
                }
            }
        }
    };
    let now = Date::now().as_millis();
    wire.sent.borrow_mut().push(Sent {
        file: file.rsplit('/').next().unwrap_or_default().to_string(),
        asked: asked.saturating_sub(wire.began),
        waited: started.saturating_sub(asked),
        took: now.saturating_sub(started),
        bytes: length,
        served,
        duplicated,
    });
    Rc::new(bytes)
}

async fn send(
    bucket: Bucket,
    key: String,
    offset: u64,
    length: u64,
    connection: Connection,
) -> std::result::Result<Vec<u8>, String> {
    let _connection = connection;
    let object = bucket
        .get(key)
        .range(worker::Range::OffsetWithLength { offset, length })
        .execute()
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "object missing".to_string())?;
    let body = object.body().ok_or_else(|| "no body".to_string())?;
    body.bytes().await.map_err(|error| error.to_string())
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
        let edge_key = self
            .edge
            .as_ref()
            .map(|edge| format!("{edge}{file}/{offset}-{length}"));
        if let Some(edge_key) = &edge_key {
            let started = Date::now().as_millis();
            let found = match Cache::default().get(edge_key.as_str(), true).await {
                Ok(Some(mut response)) => response.bytes().await.ok(),
                _ => None,
            };
            self.edge_ms
                .set(self.edge_ms.get() + Date::now().as_millis().saturating_sub(started));
            if let Some(bytes) = found.filter(|bytes| bytes.len() == length) {
                self.edge_hits.set(self.edge_hits.get() + 1);
                BLOCKS.with(|blocks| blocks.borrow_mut().put(key, Rc::new(bytes.clone())));
                return Ok(bytes);
            }
            self.edge_misses.set(self.edge_misses.get() + 1);
        }
        let (fetched, start) = match self.merge_gap {
            None => (
                fetch(
                    self.bucket.clone(),
                    key.0.clone(),
                    offset,
                    length as u64,
                    self.duplicate_after,
                    Rc::clone(&self.wire),
                    1,
                )
                .await,
                offset,
            ),
            Some(gap) => {
                let answer = Rc::new(RefCell::new(None));
                self.asked.borrow_mut().push(Asked {
                    key: key.0.clone(),
                    offset,
                    length: length as u64,
                    answer: Rc::clone(&answer),
                });
                Step(false).await;
                self.plan(gap);
                let (request, start) = answer.borrow_mut().take().ok_or("read not planned")?;
                (request.await, start)
            }
        };
        let bytes = match &*fetched {
            Ok(bytes) => {
                let from = ((offset - start) as usize).min(bytes.len());
                Ok(bytes[from..(from + length).min(bytes.len())].to_vec())
            }
            Err(message) => Err(message.clone()),
        };
        if let (true, Ok(bytes)) = (self.use_cache, &bytes) {
            BLOCKS.with(|blocks| blocks.borrow_mut().put(key, Rc::new(bytes.clone())));
        }
        // A short read (the end of a file) is not kept: a hit is checked by length.
        if let (Some(edge_key), Ok(block)) = (edge_key, &bytes) {
            if block.len() == length {
                let block = block.clone();
                self.edge_writes.borrow_mut().push(
                    async move {
                        if let Ok(mut response) = Response::from_bytes(block) {
                            let cache_control =
                                format!("public, max-age={EDGE_SECONDS}, immutable");
                            if response
                                .headers_mut()
                                .set("Cache-Control", &cache_control)
                                .is_ok()
                            {
                                drop(Cache::default().put(edge_key.as_str(), response).await);
                            }
                        }
                    }
                    .boxed_local(),
                );
            }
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
    let mut plain = params.clone();
    plain.insert("cache".to_string(), "0".to_string());
    let test_objects = R2Storage::new(storage.bucket.clone(), String::new(), &plain, None);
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
        "read_ms": storage.wire.sent.borrow().iter().map(|sent| sent.took).collect::<Vec<_>>(),
        "wait_ms": storage.wire.sent.borrow().iter().map(|sent| sent.waited).collect::<Vec<_>>(),
        "duplicates": storage.wire.duplicates.get(), "duplicate_wins": storage.wire.duplicate_wins.get(),
        "failures": failures,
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
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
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
    let params: HashMap<String, String> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let host = url.host_str().map(str::to_string);
    let storage = R2Storage::new(
        env.bucket("INDEX_BUCKET")?,
        prefix.clone(),
        &params,
        host.as_deref(),
    );
    if url.path() == "/diag" {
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
    let index = Index::new(storage, tables);
    let (status, body, reads, bytes) = forward(&index, &params).await;
    let finished = Date::now().as_millis();
    let wire = &index.storage().wire;
    // Requests sent while the tables loaded are not the query's.
    let query_began = loaded.saturating_sub(wire.began);
    let sent = wire.sent.borrow();
    let sent: Vec<&Sent> = sent
        .iter()
        .filter(|sent| sent.asked >= query_began || !cold)
        .collect();
    let read_ms: Vec<String> = sent.iter().map(|sent| sent.took.to_string()).collect();
    // file:asked:waited:took:bytes:reads-served[:d if sent twice]
    let log: Vec<String> = sent
        .iter()
        .map(|sent| {
            format!(
                "{}:{}:{}:{}:{}:{}{}",
                sent.file.split('.').next().unwrap_or_default(),
                sent.asked.saturating_sub(query_began),
                sent.waited,
                sent.took,
                sent.bytes,
                sent.served,
                if sent.duplicated { ":d" } else { "" }
            )
        })
        .collect();
    let wire_summary = format!(
        "requests={} queued={} queue_ms={} duplicates={} duplicate_wins={} merged={}",
        sent.len() as u64 + wire.duplicates.get(),
        wire.queued.get(),
        sent.iter().map(|sent| sent.waited).sum::<u64>(),
        wire.duplicates.get(),
        wire.duplicate_wins.get(),
        wire.merged.get()
    );
    let mut response = json(status, &body)?;
    let headers = response.headers_mut();
    headers.set("X-Storage-Reads", &reads.to_string())?;
    headers.set("X-Storage-Bytes", &bytes.to_string())?;
    headers.set("X-Query-Ms", &(finished - loaded).to_string())?;
    headers.set("X-Tables-Ms", &(loaded - started).to_string())?;
    headers.set("X-Read-Ms", &read_ms.join(","))?;
    headers.set("X-Read-Log", &log.join(","))?;
    headers.set("X-Wire", &wire_summary)?;
    let storage = index.storage();
    headers.set(
        "X-Edge",
        &format!(
            "on={} hits={} misses={} lookup_ms={}",
            u8::from(storage.edge.is_some()),
            storage.edge_hits.get(),
            storage.edge_misses.get(),
            storage.edge_ms.get()
        ),
    )?;
    let writes = std::mem::take(&mut *storage.edge_writes.borrow_mut());
    if !writes.is_empty() {
        ctx.wait_until(async move {
            geocoder_proto::search::join_all(writes).await;
        });
    }
    headers.set("X-Cache-Hits", &index.storage().cached.get().to_string())?;
    headers.set("X-Cold", if cold { "1" } else { "0" })?;
    headers.set("Cache-Control", "no-store")?;
    Ok(response)
}
