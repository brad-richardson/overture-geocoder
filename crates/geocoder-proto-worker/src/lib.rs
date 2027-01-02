//! PROTOTYPE Worker: answers `/v2/forward` from the search-engine-layout
//! index in R2, reading it by byte range. Exists to measure real latency,
//! reads and CPU for that layout; it shares nothing with the production
//! Worker.

mod budget;
mod release;
mod telemetry;

use telemetry::Metrics;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context as TaskContext, Poll, Waker};
use std::time::Duration;

use futures_util::future::{join_all, select, Either, FutureExt, LocalBoxFuture, Shared};
use futures_util::StreamExt;

use geocoder_proto::api::{
    autocomplete_answer, forward, id_answer, parameters, plausible_id, response_headers,
    reverse_answer, route as path_route, search_answer, Route,
};
use geocoder_proto::reverse::ReverseTables;
use geocoder_proto::search::{Index, Storage, Tables};
use geocoder_proto::suggest::Cache as SuggestCache;
use worker::wasm_bindgen::JsValue;
use worker::wasm_bindgen_futures::spawn_local;
use worker::{
    event, Bucket, Cache, Context, Date, Delay, Env, Method, Request, RequestInit, Response,
    Result, Stub,
};

thread_local! {
    /// The in-memory tables of the index named by `INDEX_PREFIX`, loaded by
    /// the first request an isolate serves.
    static TABLES: RefCell<Option<(String, Rc<Tables>)>> = const { RefCell::new(None) };
    /// Opening autocomplete never loads the full search tables.
    static SUGGESTIONS: RefCell<Option<Rc<Suggestions>>> = const { RefCell::new(None) };
    /// The sparse indexes of the reverse files of the index named; `None`
    /// inside: that index has no reverse files.
    static REVERSE: RefCell<Option<(String, Option<Rc<ReverseTables>>)>> = const { RefCell::new(None) };
    static REVERSE_LOADING: Cell<u64> = const { Cell::new(0) };
}

/// Most bytes of index blocks an isolate keeps for later queries.
const BLOCK_CACHE_BYTES: usize = 8 << 20;
/// How long a request waits for another's load of the tables.
const LOAD_WAIT_MS: u64 = 8_000;
/// Wait before the one retry of a table file that did not read.
const LOAD_RETRY_WAIT_MS: u64 = 100;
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
    /// When the load of the tables now under way began (0: none is).
    static LOADING: Cell<u64> = const { Cell::new(0) };
    /// Why the last load of the tables failed, for the requests waiting on it.
    static LOAD_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    /// `rid=`: what became of the requests that named themselves, for
    /// measuring cancellation (`/diag?trace=1`). Nothing of the query.
    static TRACE: RefCell<Vec<(String, Trace)>> = const { RefCell::new(Vec::new()) };
    /// When this isolate served its first request: tells isolates apart.
    static ISOLATE: Cell<u64> = const { Cell::new(0) };
    /// Table-file reads that had to be tried again, in this isolate.
    static LOAD_RETRIES: Cell<u32> = const { Cell::new(0) };
}

/// One request that named itself with `rid=`.
#[derive(Clone, Copy, Default)]
struct Trace {
    /// Times the search asked whether to go on (before each read, pass and
    /// batch of scoring) and was told yes.
    asked: u64,
    /// Milliseconds into the request at which it was first told the client
    /// had gone (0: never).
    gone_ms: u64,
    /// Set when the handler ran to its end: status, reads, milliseconds.
    status: u16,
    reads: u64,
    ms: u64,
}

const TRACE_KEPT: usize = 4000;

fn trace(rid: &str, change: impl FnOnce(&mut Trace)) {
    TRACE.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((_, entry)) = kept.iter_mut().rev().find(|(name, _)| name == rid) {
            return change(entry);
        }
        if kept.len() >= TRACE_KEPT {
            kept.drain(..TRACE_KEPT / 2);
        }
        let mut entry = Trace::default();
        change(&mut entry);
        kept.push((rid.to_string(), entry));
    });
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
    metrics: Rc<Metrics>,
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
    fn new(gate: bool, metrics: &Rc<Metrics>) -> Rc<Self> {
        Rc::new(Self {
            metrics: Rc::clone(metrics),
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
type Bytes = std::result::Result<Vec<u8>, String>;
/// A request to R2 that several reads may wait on.
type SharedRequest = Shared<LocalBoxFuture<'static, Fetched>>;
/// A call to the lookup object that several reads wait on.
type SharedBatch = Shared<LocalBoxFuture<'static, Rc<Vec<Bytes>>>>;
/// Where each read of one step gets its bytes, in the order they were asked.
type SharedRoutes = Shared<LocalBoxFuture<'static, Rc<Vec<Source>>>>;

/// One read the search asked for.
#[derive(Clone)]
struct Want {
    file: String,
    offset: u64,
    length: u64,
}

impl Want {
    /// Its key in the data centre's cache.
    fn edge_key(&self, edge: &str) -> String {
        format!("{edge}{}/{}-{}", self.file, self.offset, self.length)
    }
}

/// A read waiting to be routed with the others asked for in the same step.
struct Asked {
    want: Want,
    /// The step's routes, and which of them is this read's.
    answer: Rc<RefCell<Option<(SharedRoutes, usize)>>>,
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

/// The small lookup files a Durable Object holds as well (see
/// `crates/geocoder-proto-lookup`). R2 has them too and answers whenever the
/// object does not.
const LOOKUP_FILES: [&str; 6] = [
    "terms-inline.dict",
    "fuzzy.bin",
    "areas.bin",
    "locality.bin",
    "pointers.bin",
    "names.bin",
];
/// The one of them that may be loaded into an object of its own, named by
/// the index version and this suffix.
const TYPO_FILE: &str = "fuzzy.bin";
const TYPOS_OBJECT_SUFFIX: &str = "#typos";
/// How long the lookup object gets before its reads go to R2 instead.
const LOOKUP_WAIT_MS: u64 = 400;
/// After it has failed or been too slow twice in a row, this isolate leaves
/// it alone this long (`geocoder_proto::patience`). One late answer only
/// stops the asking for the rest of that query: an object that was asleep
/// is awake for the next one.
const LOOKUP_REST_MS: u64 = 30_000;

thread_local! {
    /// What this isolate remembers of the lookup object between queries.
    static LOOKUP_PATIENCE: Cell<geocoder_proto::patience::Patience> =
        Cell::new(geocoder_proto::patience::Patience::default());
    /// Calls to the lookup object that ran out of time, left to finish
    /// after the answer has gone out: that is what wakes the object.
    static LOOKUP_LATE: RefCell<Vec<LateCall>> = const { RefCell::new(Vec::new()) };
}

type LateCall = std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>;

/// How long the data centre may keep a block. Blocks never change: a new
/// index has a new prefix, so new keys.
const EDGE_SECONDS: u32 = 30 * 24 * 3600;

// Edge writes keep a copy until the response is ready. A single fuzzy miss
// can read hundreds of blocks. Limit only the copies queued for the cache.
#[derive(Default)]
struct EdgeWrites {
    bytes: usize,
    pending: Vec<LocalBoxFuture<'static, ()>>,
}

impl EdgeWrites {
    const MAX_BYTES: usize = 2 << 20;
    const MAX_BLOCKS: usize = 96;

    fn enqueue(&mut self, block: &[u8], key: impl FnOnce() -> String) {
        if self.pending.len() >= Self::MAX_BLOCKS || block.len() > Self::MAX_BYTES - self.bytes {
            return;
        }
        self.bytes += block.len();
        let (key, block) = (key(), block.to_vec());
        self.pending.push(
            async move {
                if let Ok(mut response) = Response::from_bytes(block) {
                    let keep = format!("public, max-age={EDGE_SECONDS}, immutable");
                    if response.headers_mut().set("Cache-Control", &keep).is_ok() {
                        drop(Cache::default().put(key.as_str(), response).await);
                    }
                }
            }
            .boxed_local(),
        );
    }
}

/// Where reads go, in the order tried: the data centre's cache, the lookup
/// object (for its files), R2.
struct Net {
    bucket: Bucket,
    prefix: String,
    wire: Rc<Wire>,
    /// Send a slow request again after this many ms (`hedge=250`; 0 = never,
    /// the default). Measured 2026-12-22: at 250 ms it adds 3.8 requests per
    /// query and the duplicate answers first for 0.14 of them; no gain.
    duplicate_after: u64,
    /// Answer reads of one file that are at most this many bytes apart with
    /// one request (`merge=65536`; `merge=0` = each read is its own request).
    merge_gap: Option<u64>,
    /// Where blocks are kept in the data centre's cache: a made-up URL prefix
    /// holding the host and the index version, never anything of the query.
    /// `None` on workers.dev, where that cache does nothing, and with `edge=0`.
    edge: Option<String>,
    /// Lookups there that found the block, that did not, and ms spent asking.
    edge_hits: Cell<u64>,
    edge_misses: Cell<u64>,
    edge_ms: Cell<u64>,
    /// Blocks still being written there when the answer is ready.
    edge_writes: RefCell<EdgeWrites>,
    /// The lookup object of this index version (`lookup=0` leaves it out).
    lookup: Option<Stub>,
    /// A second object for the typo file alone, where the index is loaded
    /// that way (`LOOKUP_TYPOS_OBJECT = "1"`): one object holds 10 GB.
    lookup_typos: Option<Stub>,
    lookup_wait: u64,
    /// Calls to it, reads it answered, ms in those calls, and reads that went
    /// to R2 because it was slow, failed or not loaded for this index.
    lookup_calls: Cell<u64>,
    lookup_reads: Cell<u64>,
    lookup_ms: Cell<u64>,
    lookup_fell_back: Cell<u64>,
    /// A call of this query failed or was late: no more are made.
    lookup_gave_up: Cell<bool>,
}

fn add(counter: &Cell<u64>, by: u64) {
    counter.set(counter.get() + by);
}

struct R2Storage {
    net: Rc<Net>,
    /// Reads of this request answered from the isolate's block cache.
    cached: Cell<u64>,
    /// Whether to use the isolate's block cache (`mem=0` turns it off;
    /// `cache=0` turns off this and the data centre's cache, to measure what
    /// a query costs with nothing remembered).
    use_cache: bool,
    asked: RefCell<Vec<Asked>>,
    slot: Option<budget::Slot>,
}

impl R2Storage {
    fn new(
        bucket: Bucket,
        prefix: String,
        params: &HashMap<String, String>,
        host: Option<&str>,
        lookup: Option<Stub>,
        lookup_typos: Option<Stub>,
        metrics: &Rc<Metrics>,
    ) -> Self {
        let number = |name: &str| params.get(name).and_then(|value| value.parse::<u64>().ok());
        let edge = host
            .filter(|host| !host.ends_with(".workers.dev"))
            .filter(|_| number("cache") != Some(0) && number("edge") != Some(0))
            .map(|host| format!("https://{host}/__block/{prefix}"));
        Self {
            net: Rc::new(Net {
                bucket,
                prefix,
                wire: Wire::new(number("gate") == Some(1), metrics),
                duplicate_after: number("hedge").unwrap_or(0).min(5000),
                merge_gap: match number("merge") {
                    Some(0) => None,
                    gap => Some(gap.unwrap_or(MERGE_GAP).min(MERGED_MAX)),
                },
                edge,
                edge_hits: Cell::new(0),
                edge_misses: Cell::new(0),
                edge_ms: Cell::new(0),
                edge_writes: RefCell::default(),
                lookup: lookup.filter(|_| number("lookup") != Some(0)),
                lookup_typos: lookup_typos.filter(|_| number("lookup") != Some(0)),
                lookup_wait: number("lookup_wait")
                    .unwrap_or(LOOKUP_WAIT_MS)
                    .clamp(1, 5000),
                lookup_calls: Cell::new(0),
                lookup_reads: Cell::new(0),
                lookup_ms: Cell::new(0),
                lookup_fell_back: Cell::new(0),
                lookup_gave_up: Cell::new(false),
            }),
            cached: Cell::new(0),
            use_cache: number("cache") != Some(0) && number("mem") != Some(0),
            asked: RefCell::new(Vec::new()),
            slot: None,
        }
    }

    /// Hands the reads asked for in this step to one future that routes
    /// them together.
    fn plan(&self) {
        let asked = std::mem::take(&mut *self.asked.borrow_mut());
        if asked.is_empty() {
            return;
        }
        let wants = asked.iter().map(|one| one.want.clone()).collect();
        let routes = route(Rc::clone(&self.net), wants).boxed_local().shared();
        for (at, one) in asked.iter().enumerate() {
            *one.answer.borrow_mut() = Some((routes.clone(), at));
        }
    }
}

/// Where one read's bytes come from, once the step's reads have been routed.
#[derive(Clone)]
enum Source {
    /// The data centre's cache had it.
    Hit(Vec<u8>),
    /// The lookup object's call (or R2 behind it) answers it, at this place.
    Batch(SharedBatch, usize),
    /// An R2 request starting at this offset holds it.
    Range(SharedRequest, u64),
}

/// Routes the reads of one step: asks the data centre's cache for all of
/// them at once, then gives what is still missing to the lookup object (one
/// call for all its files' reads) or to R2 (neighbours sharing a request).
/// Each read then waits only for the request that holds its own bytes.
async fn route(net: Rc<Net>, wants: Vec<Want>) -> Rc<Vec<Source>> {
    let mut sources: Vec<Option<Source>> = vec![None; wants.len()];
    if let Some(edge) = &net.edge {
        let started = Date::now().as_millis();
        let found = join_all(wants.iter().map(|want| async move {
            match Cache::default()
                .get(want.edge_key(edge).as_str(), true)
                .await
            {
                Ok(Some(mut response)) => response.bytes().await.ok(),
                _ => None,
            }
            .filter(|bytes| bytes.len() as u64 == want.length)
        }))
        .await;
        add(
            &net.edge_ms,
            Date::now().as_millis().saturating_sub(started),
        );
        for (slot, found) in sources.iter_mut().zip(found) {
            add(
                if found.is_some() {
                    add(&net.wire.metrics.edge_hits, 1);
                    &net.edge_hits
                } else {
                    &net.edge_misses
                },
                1,
            );
            *slot = found.map(Source::Hit);
        }
    }
    let missing: Vec<usize> = (0..wants.len())
        .filter(|&at| sources[at].is_none())
        .collect();
    let (to_lookup, to_r2): (Vec<usize>, Vec<usize>) = missing
        .iter()
        .partition(|&&at| net.lookup.is_some() && LOOKUP_FILES.contains(&wants[at].file.as_str()));
    let pick = |ats: &[usize]| ats.iter().map(|&at| wants[at].clone()).collect::<Vec<_>>();
    // The typo file may live in an object of its own: its reads are then a
    // call of their own, beside the other.
    let (to_typos, to_lookup): (Vec<usize>, Vec<usize>) = to_lookup
        .into_iter()
        .partition(|&at| net.lookup_typos.is_some() && wants[at].file == TYPO_FILE);
    for (group, typos) in [(to_lookup, false), (to_typos, true)] {
        if group.is_empty() {
            continue;
        }
        let batch = lookup_or_r2(Rc::clone(&net), pick(&group), typos)
            .boxed_local()
            .shared();
        for (place, &at) in group.iter().enumerate() {
            sources[at] = Some(Source::Batch(batch.clone(), place));
        }
    }
    for (&at, (request, start)) in to_r2.iter().zip(requests(&net, &pick(&to_r2))) {
        sources[at] = Some(Source::Range(request, start));
    }
    Rc::new(
        sources
            .into_iter()
            .map(|source| source.expect("every read is routed"))
            .collect(),
    )
}

/// The lookup object's answers for `wants`, with R2 filling in whatever it
/// did not answer.
async fn lookup_or_r2(net: Rc<Net>, wants: Vec<Want>, typos: bool) -> Rc<Vec<Bytes>> {
    let looked = lookup(&net, wants.clone(), typos).await;
    let fallen: Vec<usize> = (0..wants.len())
        .filter(|&at| looked[at].is_none())
        .collect();
    let mut answers: Vec<Bytes> = looked
        .into_iter()
        .map(|bytes| bytes.ok_or_else(|| "read not answered".to_string()))
        .collect();
    if !fallen.is_empty() {
        add(&net.lookup_fell_back, fallen.len() as u64);
        let again: Vec<Want> = fallen.iter().map(|&at| wants[at].clone()).collect();
        let read = join_all(
            requests(&net, &again)
                .into_iter()
                .zip(&again)
                .map(|((request, start), want)| async move { cut(&request.await, start, want) }),
        )
        .await;
        for (&at, bytes) in fallen.iter().zip(read) {
            answers[at] = bytes;
        }
    }
    Rc::new(answers)
}

/// A read's bytes out of the request that holds them.
fn cut(fetched: &Fetched, start: u64, want: &Want) -> Bytes {
    match &**fetched {
        Ok(bytes) => {
            let from = ((want.offset - start) as usize).min(bytes.len());
            Ok(bytes[from..(from + want.length as usize).min(bytes.len())].to_vec())
        }
        Err(message) => Err(message.clone()),
    }
}

/// One call to the lookup object for all of `wants`. `None` for a read means
/// "ask R2": the object was slow, failed, or is not loaded for this index.
async fn lookup(net: &Rc<Net>, wants: Vec<Want>, typos: bool) -> Vec<Option<Vec<u8>>> {
    let asked = Date::now().as_millis();
    let has_stub = if typos {
        net.lookup_typos.is_some()
    } else {
        net.lookup.is_some()
    };
    let may_ask = LOOKUP_PATIENCE
        .with(Cell::get)
        .may_ask(asked, net.lookup_gave_up.get());
    if !has_stub || wants.is_empty() || !may_ask {
        return vec![None; wants.len()];
    }
    let ranges: Vec<serde_json::Value> = wants
        .iter()
        .map(|want| serde_json::json!([want.file, want.offset, want.length]))
        .collect();
    let body = serde_json::Value::Array(ranges).to_string();
    // Owns what it needs, so that it can outlive this query when late.
    let owner = Rc::clone(net);
    let call = async move {
        let stub = if typos {
            owner.lookup_typos.as_ref()
        } else {
            owner.lookup.as_ref()
        }
        .ok_or_else(|| worker::Error::RustError("no lookup object".into()))?;
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_body(Some(JsValue::from_str(&body)));
        let request =
            Request::new_with_init(&format!("https://lookup/get?v={}", owner.prefix), &init)?;
        let mut response = stub.fetch_with_request(request).await?;
        if response.status_code() != 200 {
            return Err(worker::Error::RustError(format!(
                "lookup answered {}",
                response.status_code()
            )));
        }
        let lengths = response.headers().get("X-Lengths")?.unwrap_or_default();
        Ok::<_, worker::Error>((lengths, response.bytes().await?))
    };
    let wait = Box::pin(Delay::from(Duration::from_millis(net.lookup_wait)));
    let answered = match select(Box::pin(call), wait).await {
        Either::Left((answered, _)) => answered.ok(),
        Either::Right((_, late)) => {
            // Let it finish after the answer has gone out (the handler
            // hands these to `wait_until`): the object wakes meanwhile.
            LOOKUP_LATE.with(|calls| {
                calls.borrow_mut().push(Box::pin(async move {
                    let _ = late.await;
                }));
            });
            None
        }
    };
    let took = Date::now().as_millis().saturating_sub(asked);
    add(&net.lookup_calls, 1);
    add(&net.lookup_ms, took);
    net.wire.sent.borrow_mut().push(Sent {
        file: "lookup".to_string(),
        asked: asked.saturating_sub(net.wire.began),
        waited: 0,
        took,
        bytes: wants.iter().map(|want| want.length).sum(),
        served: wants.len(),
        duplicated: false,
    });
    let Some((lengths, bytes)) = answered else {
        // The first failure of this query counts; no more calls in it.
        let counted = !net.lookup_gave_up.replace(true);
        LOOKUP_PATIENCE.with(|patience| {
            let mut held = patience.get();
            held.failed(Date::now().as_millis(), LOOKUP_REST_MS, counted);
            patience.set(held);
        });
        return vec![None; wants.len()];
    };
    LOOKUP_PATIENCE.with(|patience| {
        let mut held = patience.get();
        held.answered();
        patience.set(held);
    });
    let lengths: Vec<usize> = lengths
        .split(',')
        .filter_map(|length| length.parse().ok())
        .collect();
    if lengths.len() != wants.len() || lengths.iter().sum::<usize>() != bytes.len() {
        return vec![None; wants.len()];
    }
    add(&net.lookup_reads, wants.len() as u64);
    let mut at = 0;
    lengths
        .into_iter()
        .map(|length| {
            at += length;
            Some(bytes[at - length..at].to_vec())
        })
        .collect()
}

/// The R2 requests that hold `wants`, neighbours in one file sharing one:
/// for each read, its request and where that request starts.
fn requests(net: &Rc<Net>, wants: &[Want]) -> Vec<(SharedRequest, u64)> {
    let mut order: Vec<usize> = (0..wants.len()).collect();
    order.sort_by(|&a, &b| {
        (&wants[a].file, wants[a].offset).cmp(&(&wants[b].file, wants[b].offset))
    });
    // Each request: where it starts and ends, and the reads it serves.
    let mut planned: Vec<(u64, u64, Vec<usize>)> = Vec::new();
    for at in order {
        let want = &wants[at];
        let end = want.offset + want.length;
        match (planned.last_mut(), net.merge_gap) {
            (Some((start, last_end, served)), Some(gap))
                if wants[served[0]].file == want.file
                    && want.offset <= *last_end + gap
                    && end.max(*last_end) - *start <= MERGED_MAX =>
            {
                *last_end = end.max(*last_end);
                served.push(at);
            }
            _ => planned.push((want.offset, end, vec![at])),
        }
    }
    add(&net.wire.merged, (wants.len() - planned.len()) as u64);
    let mut out: Vec<Option<(SharedRequest, u64)>> = vec![None; wants.len()];
    for (start, end, served) in planned {
        let request = fetch(
            net.bucket.clone(),
            format!("{}{}", net.prefix, wants[served[0]].file),
            start,
            end - start,
            net.duplicate_after,
            Rc::clone(&net.wire),
            served.len(),
        )
        .boxed_local()
        .shared();
        for at in served {
            out[at] = Some((request.clone(), start));
        }
    }
    out.into_iter()
        .map(|one| one.expect("every read has a request"))
        .collect()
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
    // Count each dispatched GET, including failed and duplicate attempts.
    // One GET can satisfy several logical reads.
    add(&connection.0.metrics.r2_ranges, 1);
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
        let metrics = &self.net.wire.metrics;
        if let Some(slot) = &self.slot {
            if metrics.busy.get() || !slot.allow_read(metrics.logical_ranges.get()) {
                metrics.busy.set(true);
                return Err("search capacity exhausted".into());
            }
        }
        add(&metrics.logical_ranges, 1);
        let key = (format!("{}{file}", self.net.prefix), offset, length);
        if self.use_cache {
            if let Some(block) = BLOCKS.with(|blocks| blocks.borrow_mut().get(&key)) {
                add(&self.net.wire.metrics.memory_hits, 1);
                self.cached.set(self.cached.get() + 1);
                return Ok(block.to_vec());
            }
        }
        let want = Want {
            file: file.to_string(),
            offset,
            length: length as u64,
        };
        let answer = Rc::new(RefCell::new(None));
        self.asked.borrow_mut().push(Asked {
            want: want.clone(),
            answer: Rc::clone(&answer),
        });
        Step(false).await;
        self.plan();
        let (routes, at) = answer.borrow_mut().take().ok_or("read not planned")?;
        let source = routes.await[at].clone();
        let fresh = !matches!(source, Source::Hit(_));
        let bytes = match source {
            Source::Hit(bytes) => Ok(bytes),
            Source::Batch(batch, place) => batch.await[place].clone(),
            Source::Range(request, start) => cut(&request.await, start, &want),
        };
        // Keep it in the data centre's cache for the next query. A short read
        // (the end of a file) is not kept: a hit is checked by length.
        if let (true, Some(edge), Ok(block)) = (fresh, &self.net.edge, &bytes) {
            if block.len() == length {
                self.net
                    .edge_writes
                    .borrow_mut()
                    .enqueue(block, || want.edge_key(edge));
            }
        }
        if let (true, Ok(bytes)) = (self.use_cache, &bytes) {
            BLOCKS.with(|blocks| blocks.borrow_mut().put(key, Rc::new(bytes.clone())));
        }
        bytes
    }

    /// A whole file, for the tables. A read that fails is tried once more
    /// after a short wait: a passing R2 error must not cost the request.
    /// An error names the file and the step, never the query.
    async fn read_all(&self, file: &str) -> std::result::Result<Vec<u8>, String> {
        let mut last = String::new();
        for attempt in 0..2 {
            if attempt > 0 {
                LOAD_RETRIES.with(|count| count.set(count.get() + 1));
                Delay::from(Duration::from_millis(LOAD_RETRY_WAIT_MS)).await;
            }
            match self.whole(file).await {
                Ok(bytes) => return Ok(bytes),
                Err(error) => last = error,
            }
        }
        Err(format!("{file}: {last} (after one retry)"))
    }

    async fn size(&self, file: &str) -> std::result::Result<Option<u64>, String> {
        let mut last = String::new();
        for attempt in 0..2 {
            if attempt > 0 {
                LOAD_RETRIES.with(|count| count.set(count.get() + 1));
                Delay::from(Duration::from_millis(LOAD_RETRY_WAIT_MS)).await;
            }
            add(&self.net.wire.metrics.r2_metadata, 1);
            match self
                .net
                .bucket
                .head(format!("{}{file}", self.net.prefix))
                .await
            {
                Ok(object) => return Ok(object.map(|object| object.size())),
                Err(error) => last = error.to_string(),
            }
        }
        Err(format!("{file}: size: {last} (after one retry)"))
    }
}

impl R2Storage {
    async fn whole(&self, file: &str) -> std::result::Result<Vec<u8>, String> {
        add(&self.net.wire.metrics.r2_metadata, 1);
        let object = self
            .net
            .bucket
            .get(format!("{}{file}", self.net.prefix))
            .execute()
            .await
            .map_err(|error| format!("get: {error}"))?
            .ok_or_else(|| "object missing".to_string())?;
        // Piece by piece into one buffer of the known size. Taking the
        // body whole makes a second copy outside the search code's memory
        // (52 MB for the tables), which a fresh isolate cannot afford: it
        // was ended for memory (error 1102, a 503) before it answered.
        let size = object.size() as usize;
        let body = object.body().ok_or_else(|| "no body".to_string())?;
        let mut stream = body.stream().map_err(|error| format!("body: {error}"))?;
        let mut bytes = Vec::with_capacity(size);
        while let Some(piece) = stream.next().await {
            bytes.extend_from_slice(&piece.map_err(|error| format!("body: {error}"))?);
        }
        if bytes.len() != size {
            return Err(format!("body: {} of {size} bytes", bytes.len()));
        }
        Ok(bytes)
    }
}

/// Megabytes of memory the search code holds (it only ever grows): what a
/// fresh start costs, and how near the Worker's limit it runs.
#[cfg(target_arch = "wasm32")]
fn memory_mb() -> usize {
    core::arch::wasm32::memory_size(0) * 64 / 1024
}

/// Off the Worker (the workspace's native checks) there is no such figure.
#[cfg(not(target_arch = "wasm32"))]
fn memory_mb() -> usize {
    0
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
    let test_objects = R2Storage::new(
        storage.net.bucket.clone(),
        String::new(),
        &plain,
        None,
        None,
        None,
        &storage.net.wire.metrics,
    );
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
        "read_ms": storage.net.wire.sent.borrow().iter().map(|sent| sent.took).collect::<Vec<_>>(),
        "wait_ms": storage.net.wire.sent.borrow().iter().map(|sent| sent.waited).collect::<Vec<_>>(),
        "duplicates": storage.net.wire.duplicates.get(), "duplicate_wins": storage.net.wire.duplicate_wins.get(),
        "failures": failures,
    })
}

fn json(status: u16, body: &serde_json::Value) -> Result<Response> {
    let mut response = if status == 204 {
        Response::empty()?
    } else {
        Response::ok(body.to_string())?
    }
    .with_status(status);
    for (name, value) in response_headers(status, body) {
        response.headers_mut().set(name, value)?;
    }
    Ok(response)
}

fn error(status: u16, code: &str, message: &str) -> Result<Response> {
    json(status, &serde_json::json!({"error":code,"message":message}))
}

/// Bound both the initial fetch and the response body for the two public
/// routes backed by V1. A stalled dependency must not hold a request open.
async fn v1_json(target: String) -> std::result::Result<(u16, serde_json::Value), String> {
    let controller = worker::AbortController::default();
    let signal = controller.signal();
    let fetch = async move {
        let url = worker::Url::parse(&target).map_err(|e| e.to_string())?;
        let mut response = worker::Fetch::Url(url)
            .send_with_signal(&signal)
            .await
            .map_err(|e| e.to_string())?;
        let status = response.status_code();
        // The adapters validate the body and return 502 for unreadable data.
        // Division reverse also needs the version from a no-match response.
        let body = if matches!(status, 200 | 404) {
            response.json().await.unwrap_or(serde_json::Value::Null)
        } else {
            serde_json::Value::Null
        };
        Ok((status, body))
    };
    let timer = Delay::from(Duration::from_secs(5));
    match select(Box::pin(fetch), Box::pin(timer)).await {
        Either::Left((result, _)) => result,
        Either::Right((_, pending)) => {
            drop(pending);
            controller.abort();
            Err("V1 request timed out".into())
        }
    }
}

/// Each request must wake on its own I/O in workerd. Never wait for the
/// directory on another request's async mutex. Publish a fully loaded cache
/// and let a late task finish into its own slot after a timeout or switch.
struct Suggestions {
    prefix: String,
    started: u64,
    result: OnceCell<std::result::Result<SuggestCache, String>>,
}

impl Suggestions {
    fn waiting(&self, now: u64) -> bool {
        self.result.get().is_none() && now.saturating_sub(self.started) < LOAD_WAIT_MS
    }

    fn reusable(&self, prefix: &str, now: u64) -> bool {
        self.prefix == prefix && (self.waiting(now) || matches!(self.result.get(), Some(Ok(_))))
    }

    fn acquire(prefix: &str, now: u64) -> (Rc<Self>, bool) {
        SUGGESTIONS.with(|slot| {
            let mut slot = slot.borrow_mut();
            if let Some(current) = slot.as_ref().filter(|s| s.reusable(prefix, now)) {
                return (Rc::clone(current), false);
            }
            let next = Rc::new(Self {
                prefix: prefix.to_owned(),
                started: now,
                result: OnceCell::new(),
            });
            *slot = Some(Rc::clone(&next));
            (next, true)
        })
    }
}

/// Only load reverse files for reverse requests or a verified V1 pair.
async fn reverse_tables(
    storage: &R2Storage,
    prefix: &str,
) -> std::result::Result<Option<Rc<ReverseTables>>, String> {
    // Requests in the same isolate may share data, but must wake on
    // their own I/O. Waiting on another request's async mutex can fail
    // in workerd. Follow the forward loader and poll with a local timer.
    let started = loop {
        if let Some(tables) = REVERSE.with(|slot| {
            slot.borrow()
                .as_ref()
                .filter(|(loaded, _)| loaded == prefix)
                .map(|(_, tables)| tables.clone())
        }) {
            return Ok(tables);
        }
        let since = REVERSE_LOADING.with(Cell::get);
        let now = Date::now().as_millis();
        if since == 0 || now.saturating_sub(since) > LOAD_WAIT_MS {
            REVERSE_LOADING.with(|slot| slot.set(now));
            break now;
        }
        Delay::from(Duration::from_millis(20)).await;
    };
    let result = ReverseTables::load(storage)
        .await
        .map(|tables| tables.map(Rc::new));
    // A cancelled request can leave the marker behind. A replacement
    // owns the slot once the wait expires, even if this load finishes.
    if REVERSE_LOADING.with(Cell::get) == started {
        REVERSE_LOADING.with(|slot| slot.set(0));
        if let Ok(tables) = &result {
            REVERSE.with(|slot| *slot.borrow_mut() = Some((prefix.to_owned(), tables.clone())));
        }
    }
    result
}

fn cache_headers(headers: &worker::Headers, source: &R2Storage) -> Result<()> {
    let storage = &source.net;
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
    headers.set("X-Cache-Hits", &source.cached.get().to_string())?;
    headers.set("X-Memory-Mb", &memory_mb().to_string())
}

fn flush_edge(storage: &Net, ctx: &Context) {
    let writes = storage.edge_writes.take().pending;
    if !writes.is_empty() {
        ctx.wait_until(async move {
            geocoder_proto::search::join_all(writes).await;
        });
    }
}

#[event(fetch)]
async fn fetch(req: Request, env: Env, ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();
    let started = Date::now().as_millis();
    let dataset = env.analytics_engine("V2_METRICS").ok();
    let metrics = Rc::new(Metrics::default());
    let head = req.method() == Method::Head;
    // Keep runtime failures in the same CORS and JSON envelope. Never
    // stringify a platform exception here, since it may include the URL.
    let response = match serve(req, env, ctx, &metrics).await {
        Ok(response) => response,
        Err(_) => error(
            503,
            "service_unavailable",
            "service temporarily unavailable",
        )?,
    };
    if let Some(dataset) = dataset {
        metrics.record(
            &dataset,
            response.status_code(),
            Date::now().as_millis().saturating_sub(started),
        );
    }
    if head {
        Ok(response.into_parts().0.empty())
    } else {
        Ok(response)
    }
}

async fn serve(req: Request, env: Env, ctx: Context, metrics: &Rc<Metrics>) -> Result<Response> {
    let started = Date::now().as_millis();
    let url = req.url()?;
    metrics
        .workers_dev
        .set(url.host_str().is_some_and(|h| h.ends_with(".workers.dev")));
    metrics.active_searches.set(budget::Slot::active());
    let wanted = path_route(url.path());
    metrics.classify(wanted, false);
    let diagnostics = env
        .var("PROTOTYPE_DIAGNOSTICS")
        .is_ok_and(|v| v.to_string() == "1");
    if !wanted.enabled(diagnostics) {
        return error(404, "not_found", "unknown route");
    }
    match req.method() {
        Method::Options if wanted.is_contract() => return json(204, &serde_json::Value::Null),
        Method::Get | Method::Head => {}
        _ => return error(405, "method_not_allowed", "use GET or HEAD"),
    }

    match url.path() {
        "/health" => {
            let Ok(prefix) = release::resolve(&env, &ctx, metrics).await else {
                return error(503, "index_unavailable", "cannot resolve active index");
            };
            if !diagnostics {
                return json(
                    200,
                    &serde_json::json!({"status":"ok","engine":"proto","index":prefix}),
                );
            }
            return json(
                200,
                &serde_json::json!({"status": "ok", "engine": "proto", "index": prefix,
                    "lookup_object_bound": env.durable_object("LOOKUP").is_ok(),
                    "note": "each /v2/forward answer says how it was served: metadata.answered_by, and the X-Lookup header (fell_back counts reads sent to R2 because the lookup object did not answer)"}),
            );
        }
        // One plain page that asks v1 and v2 the same question from the
        // browser. Kept out of search engines; it stores and logs nothing.
        "/" => {
            let mut response = Response::from_html(include_str!("page.html"))?;
            let headers = response.headers_mut();
            headers.set("X-Robots-Tag", "noindex, nofollow")?;
            headers.set("Cache-Control", "public, max-age=300")?;
            headers.set("Referrer-Policy", "no-referrer")?;
            headers.set(
                "Content-Security-Policy",
                "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; \
                 connect-src 'self'; base-uri 'none'; form-action 'none'",
            )?;
            return Ok(response);
        }
        "/robots.txt" => {
            let mut response = Response::ok("User-agent: *\nDisallow: /\n")?;
            response
                .headers_mut()
                .set("X-Robots-Tag", "noindex, nofollow")?;
            return Ok(response);
        }
        _ => {}
    }
    let ip = req
        .headers()
        .get("CF-Connecting-IP")
        .ok()
        .flatten()
        .unwrap_or_else(|| "unknown".to_string());
    // Classify even invalid keystrokes before validating the text. Repeated
    // flags are ambiguous and will be rejected by parameters below.
    let mut flags = url.query_pairs().filter(|(key, _)| key == "autocomplete");
    let flag = flags.next().filter(|_| flags.next().is_none());
    let suggesting = wanted.suggestion_mode(flag.as_ref().map(|(_, v)| v.as_ref()));
    metrics.classify(wanted, suggesting);
    let binding = if suggesting {
        "SUGGEST_RATE_LIMITER"
    } else {
        "RATE_LIMITER"
    };
    // Fail closed on the public Worker if its configured rate limiter is
    // unavailable. Local diagnostic deployments can run without a binding.
    let limited = match env.rate_limiter(binding) {
        Ok(limiter) => limiter.limit(ip).await.map(|outcome| !outcome.success),
        Err(_) if diagnostics => Ok(false),
        Err(e) => Err(e),
    };
    if limited? {
        return error(429, "rate_limited", "rate limit exceeded");
    }
    let params = match parameters(wanted, url.query_pairs(), diagnostics) {
        Ok(params) => params,
        Err(message) => return error(400, "invalid_request", message),
    };
    if let Some(q) = params.get("q") {
        metrics.query_shape(
            q,
            ["bbox", "viewbox", "proximity"]
                .iter()
                .any(|key| params.contains_key(*key)),
        );
    }
    if matches!(wanted, Route::Id(id) if !plausible_id(id)) {
        return json(
            400,
            &serde_json::json!({"error": "invalid_request", "message": "not an Overture id"}),
        );
    }
    let origin = env
        .var("V1_ORIGIN")
        .map(|v| v.to_string())
        .unwrap_or_default();
    let origin = origin.trim_end_matches('/');
    if origin.is_empty() && matches!(wanted, Route::V1(_) | Route::Id(_)) {
        return error(501, "id_index_disabled", "no V1 service configured");
    }
    if let Route::V1(rest) = wanted {
        let mut target = format!("{origin}{rest}");
        if let Some(query) = url.query() {
            target.push('?');
            target.push_str(query);
        }
        let mut upstream = worker::Fetch::Url(worker::Url::parse(&target)?)
            .send()
            .await?;
        let status = upstream.status_code();
        let kind = upstream.headers().get("Content-Type")?;
        let version = upstream.headers().get("X-Data-Version")?;
        let mut response = Response::from_bytes(upstream.bytes().await?)?.with_status(status);
        let headers = response.headers_mut();
        if let Some(kind) = kind {
            headers.set("Content-Type", &kind)?;
        }
        if let Some(version) = version {
            headers.set("X-Data-Version", &version)?;
        }
        headers.set("X-Served-By", "v1 (passed through by the v2 prototype)")?;
        headers.set("X-Robots-Tag", "noindex, nofollow")?;
        headers.set("Access-Control-Allow-Origin", "*")?;
        return Ok(response);
    }
    if wanted == Route::Reverse && params.get("layer").is_some_and(|l| l == "division") {
        metrics.division_reverse();
        let (status, body, _, _) =
            geocoder_proto::api::division_answer(&params, origin, v1_json).await;
        metrics.results(&body);
        return json(status, &body);
    }
    let Ok(prefix) = release::resolve(&env, &ctx, metrics).await else {
        return error(503, "index_unavailable", "cannot resolve active index");
    };
    let host = url.host_str().map(str::to_string);
    if wanted.suggestions(&params) {
        let storage = Rc::new(R2Storage::new(
            env.bucket("INDEX_BUCKET")?,
            prefix.clone(),
            &params,
            host.as_deref(),
            None,
            None,
            metrics,
        ));
        let (slot, cold) = Suggestions::acquire(&prefix, Date::now().as_millis());
        if cold {
            let loader = Rc::clone(&storage);
            let pending = Rc::clone(&slot);
            // The first keystroke can be cancelled before the directory arrives.
            ctx.wait_until(async move {
                let _ = pending
                    .result
                    .set(SuggestCache::open(loader.as_ref()).await);
            });
        }
        // As for full search, let an in-flight page read release its memory
        // when the client disconnects. Avoid starting it for stale text.
        let signal = req.inner().signal();
        let reader = Rc::clone(&storage);
        let (task, answer) = async move {
            while slot.waiting(Date::now().as_millis()) && !signal.aborted() {
                Delay::from(Duration::from_millis(20)).await;
            }
            if signal.aborted() {
                return Some((499, serde_json::Value::Null, 0, 0));
            }
            let cache = slot.result.get()?.as_ref().ok()?;
            Some(
                autocomplete_answer(
                    reader.as_ref(),
                    cache,
                    &params,
                    prefix.trim_end_matches('/'),
                )
                .await,
            )
        }
        .remote_handle();
        ctx.wait_until(task);
        let Some((status, body, reads, bytes)) = answer.await else {
            return error(503, "storage_unavailable", "cannot load suggestions");
        };
        flush_edge(&storage.net, &ctx);
        metrics.results(&body);
        let mut response = json(status, &body)?;
        let headers = response.headers_mut();
        headers.set("X-Storage-Reads", &reads.to_string())?;
        headers.set("X-Storage-Bytes", &bytes.to_string())?;
        headers.set(
            "X-Query-Ms",
            &Date::now().as_millis().saturating_sub(started).to_string(),
        )?;
        if diagnostics {
            headers.set("X-Answered-By", "suggest")?;
            headers.set("X-Cold", if cold { "1" } else { "0" })?;
            cache_headers(headers, &storage)?;
        }
        return Ok(response);
    }
    // One lookup object per index version, named by it: a new index never
    // reads an old dictionary.
    let lookup = env
        .durable_object("LOOKUP")
        .ok()
        .and_then(|objects| objects.id_from_name(&prefix).ok()?.get_stub().ok());
    let lookup_typos = env
        .var("LOOKUP_TYPOS_OBJECT")
        .ok()
        .filter(|value| value.to_string() == "1")
        .and_then(|_| env.durable_object("LOOKUP").ok())
        .and_then(|objects| {
            objects
                .id_from_name(&format!("{prefix}{TYPOS_OBJECT_SUFFIX}"))
                .ok()?
                .get_stub()
                .ok()
        });
    let storage = R2Storage::new(
        env.bucket("INDEX_BUCKET")?,
        prefix.clone(),
        &params,
        host.as_deref(),
        lookup,
        lookup_typos,
        metrics,
    );
    if ISOLATE.with(Cell::get) == 0 {
        ISOLATE.with(|first| first.set(started));
    }
    if wanted == Route::Diag && params.get("trace").map(String::as_str) == Some("1") {
        let rows: Vec<serde_json::Value> = TRACE.with(|kept| {
            kept.borrow()
                .iter()
                .map(|(rid, entry)| {
                    serde_json::json!([
                        rid,
                        entry.asked,
                        entry.gone_ms,
                        entry.status,
                        entry.reads,
                        entry.ms
                    ])
                })
                .collect()
        });
        return json(
            200,
            &serde_json::json!({"isolate": ISOLATE.with(Cell::get), "memory_mb": memory_mb(),
                "columns": ["rid", "asked", "gone_ms", "status", "reads", "ms"], "requests": rows}),
        );
    }
    if wanted == Route::Diag {
        return json(200, &diag(&storage, &params).await);
    }
    // Reverse and id lookup: the contract's routes. They need none of the
    // forward tables, only the two sparse indexes of the reverse files.
    let id = match wanted {
        Route::Id(id) => Some(id.to_string()),
        _ => None,
    };
    if wanted == Route::Reverse || id.is_some() {
        let version = prefix.trim_end_matches('/');
        let (status, body, reads, bytes) = match id {
            None => match reverse_tables(&storage, &prefix).await {
                Ok(tables) => reverse_answer(&storage, tables.as_deref(), &params, version).await,
                Err(message) => (
                    503,
                    serde_json::json!({"error":"storage_unavailable","message":message}),
                    0,
                    0,
                ),
            },
            // v1's id index, asked through v1's public route; v1 is only read.
            Some(id) => {
                let Ok((status, v1)) = v1_json(format!("{origin}/id/{id}")).await else {
                    return error(502, "id_index_unavailable", "ID index unavailable");
                };
                match status {
                    200 => {
                        // Bind this pin to the active immutable prefix. A rollback
                        // or prefix-only switch invalidates it automatically.
                        let pin = env
                            .var("V1_ID_PIN")
                            .map(|v| v.to_string())
                            .unwrap_or_default();
                        let expected = pin
                            .split_once('@')
                            .filter(|(name, _)| *name == version)
                            .map(|(_, build)| build);
                        let tables = if geocoder_proto::api::can_enrich_id(&v1, expected) {
                            match reverse_tables(&storage, &prefix).await {
                                Ok(tables) => tables,
                                Err(message) => {
                                    return json(
                                        503,
                                        &serde_json::json!({"error":"storage_unavailable","message":message}),
                                    )
                                }
                            }
                        } else {
                            None
                        };
                        id_answer(&storage, tables.as_deref(), &id, &v1, version, expected).await
                    }
                    404 => (
                        404,
                        serde_json::json!({"error": "not_found", "message": "no such id"}),
                        0,
                        0,
                    ),
                    429 => return error(429, "rate_limited", "ID index rate limited"),
                    other => (
                        502,
                        serde_json::json!({"error": "id_index_unavailable",
                            "message": format!("the id index answered {other}")}),
                        0,
                        0,
                    ),
                }
            }
        };
        metrics.results(&body);
        let mut response = json(status, &body)?;
        let headers = response.headers_mut();
        headers.set("X-Storage-Reads", &reads.to_string())?;
        headers.set("X-Storage-Bytes", &bytes.to_string())?;
        headers.set(
            "X-Query-Ms",
            &Date::now().as_millis().saturating_sub(started).to_string(),
        )?;
        if diagnostics {
            cache_headers(headers, &storage)?;
        }
        flush_edge(&storage.net, &ctx);
        return Ok(response);
    }
    // The client's own name for this request (letters, digits, "-"), kept
    // only to say afterwards what became of it.
    let rid = params
        .get("rid")
        .filter(|rid| {
            (1..=40).contains(&rid.len())
                && rid
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        .cloned();
    if let Some(rid) = &rid {
        trace(rid, |_| ());
    }
    // `fresh=1`: load the tables again as a new isolate would (a test of
    // the load itself; the memory already taken is not given back).
    if params.get("fresh").map(String::as_str) == Some("1") {
        TABLES.with(|slot| *slot.borrow_mut() = None);
    }
    let held = TABLES.with(|slot| {
        slot.borrow()
            .as_ref()
            .filter(|(loaded, _)| *loaded == prefix)
            .map(|(_, tables)| Rc::clone(tables))
    });
    // One load at a time in an isolate, and it belongs to the isolate, not
    // to the request that happened to begin it: it runs under `waitUntil`,
    // so the client that began it may leave (a typed query is cancelled at
    // the next keystroke) and the requests waiting for the tables, which a
    // load of their own each would put over the memory limit, still get
    // them. Every request, the first included, waits here.
    let mut held = held;
    let mut waited = 0;
    let mut cold = false;
    if held.is_none() {
        let hold = |slot: &RefCell<Option<(String, Rc<Tables>)>>| {
            slot.borrow()
                .as_ref()
                .filter(|(loaded, _)| *loaded == prefix)
                .map(|(_, tables)| Rc::clone(tables))
        };
        let mut began_here = false;
        while held.is_none() {
            let since = LOADING.with(Cell::get);
            let now = Date::now().as_millis();
            if budget::remaining_ms(started, now) == 0 {
                metrics.table_wait_ms.set(now.saturating_sub(started));
                metrics.timed_out.set(true);
                return error(503, "search_timeout", "search deadline exceeded");
            }
            // No load under way, or one that has not finished in this time
            // and is taken for lost: begin one (once per request).
            if since == 0 || now.saturating_sub(since) > LOAD_WAIT_MS {
                if began_here {
                    break;
                }
                began_here = true;
                cold = true;
                LOADING.with(|since| since.set(now));
                LOAD_ERROR.with(|error| error.borrow_mut().take());
                let loader = R2Storage::new(
                    env.bucket("INDEX_BUCKET")?,
                    prefix.clone(),
                    &params,
                    host.as_deref(),
                    None,
                    None,
                    metrics,
                );
                let name = prefix.clone();
                ctx.wait_until(async move {
                    match Tables::load(&loader).await {
                        Ok(tables) => {
                            TABLES.with(|slot| *slot.borrow_mut() = Some((name, Rc::new(tables))));
                        }
                        Err(message) => {
                            LOAD_ERROR.with(|error| *error.borrow_mut() = Some(message));
                        }
                    }
                    LOADING.with(|since| since.set(0));
                });
            }
            Delay::from(Duration::from_millis(20)).await;
            held = TABLES.with(hold);
        }
        waited = Date::now().as_millis().saturating_sub(started);
    }
    metrics.table_wait_ms.set(waited);
    let tables = match held {
        Some(tables) => tables,
        None => {
            let message = LOAD_ERROR
                .with(|error| error.borrow().clone())
                .unwrap_or_else(|| "the tables did not load in time".to_string());
            // The reason, for `wrangler tail` and for the caller. It
            // names a file and a step; it holds nothing of the query.
            worker::console_log!("index tables did not load: {message}");
            let mut response = json(
                503,
                &serde_json::json!({"error": "index_unavailable", "message": message}),
            )?;
            let headers = response.headers_mut();
            headers.set("X-Unavailable", "index-tables")?;
            if diagnostics {
                headers.set("X-Memory-Mb", &memory_mb().to_string())?;
            }
            return Ok(response);
        }
    };
    let loaded = Date::now().as_millis();
    // Acquire only after the shared load. A cancelled waiter may never be
    // polled again. Transfer the slot to the waitUntil task without yielding.
    let Some(slot) = budget::Slot::acquire() else {
        metrics.busy.set(true);
        return error(503, "search_busy", "search capacity exhausted");
    };
    metrics.active_searches.set(budget::Slot::active());
    let mut storage = storage;
    storage.slot = Some(slot);
    let index = Index::new(storage, tables);
    // When the client goes away (a newer keystroke aborted this request)
    // the search starts nothing more: no storage read, no pass, no scoring.
    // `cancel=0` leaves it running to its end, to measure the difference.
    if params.get("cancel").map(String::as_str) != Some("0") {
        let signal = req.inner().signal();
        let counters = Rc::clone(metrics);
        let rid = rid.clone();
        index.set_stop(move || {
            let gone = signal.aborted();
            if let Some(rid) = &rid {
                let now = Date::now().as_millis().saturating_sub(started).max(1);
                trace(rid, |entry| {
                    if !gone {
                        entry.asked += 1;
                    } else if entry.gone_ms == 0 {
                        entry.gone_ms = now;
                    }
                });
            }
            gone || counters.busy.get()
        });
    } else if let Some(rid) = rid.clone() {
        index.set_stop(move || {
            trace(&rid, |entry| entry.asked += 1);
            false
        });
    }
    // The search runs under `waitUntil`. Without that, the platform simply
    // stops running this request the moment the client goes away (measured
    // on the prototype, 2026-12-22): nothing is told, nothing is dropped,
    // and what the search held stays allocated in the isolate. Under
    // `waitUntil` it is told (the signal above), starts nothing more, ends
    // and gives its memory back.
    let contract_shape = wanted == Route::Search;
    let version = prefix.clone();
    let search = {
        let rid = rid.clone();
        async move {
            let outcome = if contract_shape {
                search_answer(&index, &params, version.trim_end_matches('/')).await
            } else {
                forward(&index, &params).await
            };
            if let Some(rid) = &rid {
                trace(rid, |entry| {
                    entry.status = outcome.0;
                    entry.reads = outcome.2;
                    entry.ms = Date::now().as_millis().saturating_sub(started);
                });
            }
            (outcome, index)
        }
    };
    let (search, answer) = search.remote_handle();
    ctx.wait_until(search);
    // Dropping a pending RemoteHandle cancels the remote future under
    // waitUntil, releasing its storage and slot. Never report a partial
    // result or an artificial empty collection as a successful search.
    let remaining = budget::remaining_ms(started, Date::now().as_millis());
    let timer = Delay::from(Duration::from_millis(remaining));
    let ((status, body, reads, bytes), index) = match select(answer, Box::pin(timer)).await {
        Either::Left((answer, _)) if !metrics.busy.get() => answer,
        Either::Left(_) => return error(503, "search_busy", "search capacity exhausted"),
        Either::Right(((), pending)) => {
            drop(pending);
            metrics.timed_out.set(true);
            return error(503, "search_timeout", "search deadline exceeded");
        }
    };
    metrics.results(&body);
    let finished = Date::now().as_millis();
    let storage = &index.storage().net;
    flush_edge(storage, &ctx);
    let late: Vec<LateCall> = LOOKUP_LATE.with(|calls| std::mem::take(&mut *calls.borrow_mut()));
    if !late.is_empty() {
        ctx.wait_until(async move {
            geocoder_proto::search::join_all(late).await;
        });
    }
    let mut response = json(status, &body)?;
    let headers = response.headers_mut();
    headers.set("X-Storage-Reads", &reads.to_string())?;
    headers.set("X-Storage-Bytes", &bytes.to_string())?;
    headers.set("X-Query-Ms", &(finished - loaded).to_string())?;
    headers.set("X-Tables-Ms", &(loaded - started).to_string())?;
    if !diagnostics {
        return Ok(response);
    }
    let wire = &storage.wire;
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
    headers.set("X-Read-Ms", &read_ms.join(","))?;
    headers.set("X-Read-Log", &log.join(","))?;
    headers.set("X-Wire", &wire_summary)?;
    headers.set(
        "X-Answered-By",
        if body["geocoding"]["mode"] == "suggest" || body["metadata"]["answered_by"] == "suggest" {
            "suggest"
        } else if index.name_answer() {
            "name-table"
        } else {
            "search"
        },
    )?;
    headers.set(
        "X-Lookup",
        &format!(
            "on={} calls={} reads={} ms={} fell_back={}",
            u8::from(storage.lookup.is_some()),
            storage.lookup_calls.get(),
            storage.lookup_reads.get(),
            storage.lookup_ms.get(),
            storage.lookup_fell_back.get()
        ),
    )?;
    cache_headers(headers, index.storage())?;
    headers.set("X-Cold", if cold { "1" } else { "0" })?;
    headers.set("X-Load-Retries", &LOAD_RETRIES.with(Cell::get).to_string())?;
    headers.set("X-Load-Waited-Ms", &waited.to_string())?;
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::{EdgeWrites, Rc, SuggestCache, Suggestions, LOAD_WAIT_MS};

    #[test]
    fn cold_suggestions_share_only_the_current_load() {
        let (first, cold) = Suggestions::acquire("a/", 10);
        assert!(cold);
        let (waiting, cold) = Suggestions::acquire("a/", 11);
        assert!(!cold && Rc::ptr_eq(&first, &waiting));
        let deadline = 10 + LOAD_WAIT_MS;
        assert!(!waiting.waiting(deadline));
        let (retry, cold) = Suggestions::acquire("a/", deadline);
        assert!(cold && !Rc::ptr_eq(&first, &retry));
        // A late completion can't replace the retry.
        assert!(first.result.set(Ok(SuggestCache::default())).is_ok());
        assert!(Rc::ptr_eq(&retry, &Suggestions::acquire("a/", deadline).0));
        assert!(retry.result.set(Err("read failed".into())).is_ok());
        let (ready, cold) = Suggestions::acquire("a/", deadline + 1);
        assert!(cold);
        assert!(ready.result.set(Ok(SuggestCache::default())).is_ok());
        assert!(!Suggestions::acquire("a/", deadline * 3).1);
        assert!(Suggestions::acquire("b/", deadline * 3).1);
    }

    #[test]
    fn edge_queue_skips_over_budget_blocks_before_copying() {
        let mut writes = EdgeWrites::default();
        writes.enqueue(&vec![0; EdgeWrites::MAX_BYTES - 1], String::new);
        writes.enqueue(&[0, 1], || panic!("over byte limit"));
        writes.enqueue(&[1], String::new);
        assert_eq!(writes.bytes, EdgeWrites::MAX_BYTES);
        assert_eq!(writes.pending.len(), 2);

        let mut small = EdgeWrites::default();
        for _ in 0..EdgeWrites::MAX_BLOCKS {
            small.enqueue(&[1], String::new);
        }
        small.enqueue(&[1], || panic!("over block limit"));
        assert_eq!(small.pending.len(), EdgeWrites::MAX_BLOCKS);
    }
}
