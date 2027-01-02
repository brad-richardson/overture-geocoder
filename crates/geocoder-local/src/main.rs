//! Serve the prototype index from local files.
//!
//! This is an evaluation harness, not a production server: it is
//! single-threaded and binds to loopback by default. It runs the same search
//! code as the prototype Worker, so rankings and storage reads match what a
//! deploy of the same code and index would return. Latency does not: local
//! file reads take microseconds where an R2 range read takes 50-250 ms.
//!
//! ```text
//! geocoder-local --index /mnt/share/overture-local/proto/index-v7-2026-12-16.0
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use futures_executor::block_on;
use geocoder_proto::api::{
    autocomplete_answer, forward, id_answer, parameters, plausible_id, response_headers,
    reverse_answer, route, search_answer, Route,
};
use geocoder_proto::fs::FsStorage;
use geocoder_proto::reverse::ReverseTables;
use geocoder_proto::search::{Index, Tables};
use serde_json::json;
use tiny_http::{Header, Method, Response, Server};

struct Args {
    index: PathBuf,
    listen: String,
    /// Where v1's id index is asked (its public `/id/` route).
    id_index: String,
    id_version: Option<String>,
    division_origin: String,
    diagnostics: bool,
    defaults: HashMap<String, String>,
}

fn parse_args() -> Result<Args, String> {
    let mut values: HashMap<String, String> = HashMap::new();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let name = flag
            .strip_prefix("--")
            .ok_or_else(|| format!("unexpected argument {flag}"))?;
        let value = args
            .next()
            .ok_or_else(|| format!("--{name} needs a value"))?;
        values.insert(name.to_string(), value);
    }
    let index = values.remove("index").ok_or("--index is required")?;
    let listen = values
        .remove("listen")
        .unwrap_or_else(|| "127.0.0.1:8798".into());
    let division_origin = values.remove("division-origin").unwrap_or_default();
    let id_version = values.remove("id-version");
    // Keep the evaluation routes by default. --diagnostics 0 exercises
    // the Worker's public route and parameter allowlist on local files.
    let diagnostics = match values.remove("diagnostics").as_deref() {
        None | Some("1") => true,
        Some("0") => false,
        _ => return Err("--diagnostics must be 0 or 1".into()),
    };
    // A standalone index should work without making any upstream requests.
    let id_index = values.remove("id-index").unwrap_or_default();
    // `--set ordinals=0&completions=2`: parameters each diagnostic forward query gets unless
    // it gives its own, to run a test set with a switch thrown.
    let defaults = values
        .remove("set")
        .map(|text| {
            url::form_urlencoded::parse(text.as_bytes())
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect()
        })
        .unwrap_or_default();
    if let Some(unknown) = values.keys().next() {
        return Err(format!("unknown option --{unknown}"));
    }
    Ok(Args {
        index: PathBuf::from(index),
        listen,
        id_index,
        id_version,
        division_origin,
        diagnostics,
        defaults,
    })
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("static header")
}

fn fetch_v1(url: &str) -> Result<(u16, serde_json::Value), String> {
    let output = std::process::Command::new("curl")
        .args([
            "-sS",
            "-m",
            "15",
            "-A",
            "proto-eval",
            "-w",
            "\n%{http_code}",
            "--",
            url,
        ])
        .output()
        .map_err(|error| format!("curl: {error}"))?;
    if !output.status.success() {
        return Err("v1 unavailable".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, status) = text.rsplit_once('\n').ok_or("no answer from v1")?;
    let status = status.trim().parse().map_err(|_| "invalid status")?;
    Ok((status, serde_json::from_str(body).unwrap_or_default()))
}

/// Counts what is allocated, to say what the tables hold.
struct Counting;

static HELD: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed to the system allocator unchanged; the
// counters are only read for a log line.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let held = HELD.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        MOST.fetch_max(held, Ordering::Relaxed);
        // SAFETY: the caller's contract is the system allocator's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract is the system allocator's.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

// Use one header-safe label for health, the response body and X-Data-Version.
// Only expose the final component, even for --index . or a parent directory.
fn index_version(path: &Path) -> String {
    let Some(name) = path.file_name() else {
        return "local".to_owned();
    };
    let mut version = String::new();
    for &byte in name.as_encoded_bytes() {
        if byte.is_ascii_graphic() && byte != b'%' {
            version.push(char::from(byte));
        } else {
            version.push_str(&format!("%{byte:02X}"));
        }
    }
    version
}

#[test]
fn local_index_labels_survive_http_headers() {
    for (path, expected) in [
        (".", "local"),
        ("private/index-123/", "index-123"),
        ("private/São Paulo", "S%C3%A3o%20Paulo"),
        ("private/%20", "%2520"),
        ("private/a\nb", "a%0Ab"),
    ] {
        let version = index_version(Path::new(path));
        assert_eq!(version, expected);
        let body = json!({"geocoding": {"data_version": version}});
        assert!(response_headers(200, &body).contains(&("X-Data-Version", expected)));
    }
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("error: {message}\nusage: geocoder-local --index DIR [--listen ADDR]");
            std::process::exit(2);
        }
    };
    let tables = match block_on(Tables::load(&FsStorage::new(&args.index))) {
        Ok(tables) => Rc::new(tables),
        Err(message) => {
            eprintln!("error: index: {message}");
            std::process::exit(1);
        }
    };
    // What the tables cost in memory: by part, and as the allocator saw it
    // (held now, and the most held at once while they loaded).
    let parts: Vec<String> = tables
        .held()
        .into_iter()
        .filter(|(_, bytes)| *bytes > 0)
        .map(|(part, bytes)| format!("{part} {:.1}", bytes as f64 / 1e6))
        .collect();
    eprintln!(
        "tables in memory: {:.1} MB held, {:.1} MB at the most while loading ({})",
        HELD.load(Ordering::Relaxed) as f64 / 1e6,
        MOST.load(Ordering::Relaxed) as f64 / 1e6,
        parts.join(", ")
    );
    let reverse_tables = match block_on(ReverseTables::load(&FsStorage::new(&args.index))) {
        Ok(tables) => tables,
        Err(message) => {
            eprintln!("error: reverse files: {message}");
            std::process::exit(1);
        }
    };
    match &reverse_tables {
        Some(tables) => eprintln!(
            "reverse tables in memory: {:.1} MB",
            tables.held_bytes() as f64 / 1e6
        ),
        None => eprintln!("no reverse files in this index (run proto-reverse)"),
    }
    let data_version = index_version(&args.index);
    let server = match Server::http(&args.listen) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("error: cannot listen on {}: {error}", args.listen);
            std::process::exit(1);
        }
    };
    eprintln!("geocoder-local listening on http://{}", args.listen);

    let suggestions = geocoder_proto::suggest::Cache::default();
    for request in server.incoming_requests() {
        let started = Instant::now();
        let parsed = url::Url::parse(&format!("http://local{}", request.url()))
            .map_err(|_| "invalid URL")
            .and_then(|url| {
                let wanted = route(url.path());
                let params = if matches!(request.method(), Method::Get | Method::Head)
                    && wanted.enabled(args.diagnostics)
                {
                    parameters(wanted, url.query_pairs(), args.diagnostics)?
                } else {
                    HashMap::new()
                };
                Ok((url, params))
            });
        let (status, body, reads, bytes) = match (&parsed, request.method()) {
            (Ok((url, _)), _) if !route(url.path()).enabled(args.diagnostics) => (
                404,
                json!({"error":"not_found","message":"unknown route"}),
                0,
                0,
            ),
            (Ok((url, _)), Method::Options) if route(url.path()).is_contract() => {
                (204, serde_json::Value::Null, 0, 0)
            }
            (Ok((url, params)), Method::Get | Method::Head) => match route(url.path()) {
                Route::Forward => {
                    let mut options = args.defaults.clone();
                    options.extend(params.clone());
                    // A fresh view per query over the shared tables, as the
                    // Worker does.
                    let view = Index::new(FsStorage::new(&args.index), Rc::clone(&tables));
                    block_on(forward(&view, &options))
                }
                route @ (Route::Search | Route::Autocomplete) if route.suggestions(params) => {
                    block_on(autocomplete_answer(
                        &FsStorage::new(&args.index),
                        &suggestions,
                        params,
                        &data_version,
                    ))
                }
                Route::Search => {
                    let view = Index::new(FsStorage::new(&args.index), Rc::clone(&tables));
                    block_on(search_answer(&view, params, &data_version))
                }
                Route::Reverse => {
                    if params.get("layer").is_some_and(|l| l == "division") {
                        block_on(geocoder_proto::api::division_answer(
                            params,
                            &args.division_origin,
                            |url| async move { fetch_v1(&url) },
                        ))
                    } else {
                        block_on(reverse_answer(
                            &FsStorage::new(&args.index),
                            reverse_tables.as_ref(),
                            params,
                            &data_version,
                        ))
                    }
                }
                Route::Id(id) => {
                    if plausible_id(id) && args.id_index.is_empty() {
                        (
                            501,
                            json!({"error": "id_index_disabled","message":"no V1 service configured"}),
                            0,
                            0,
                        )
                    } else if plausible_id(id) {
                        match fetch_v1(&format!("{}{id}", args.id_index)) {
                            Ok((200, v1)) => block_on(id_answer(
                                &FsStorage::new(&args.index),
                                reverse_tables.as_ref(),
                                id,
                                &v1,
                                &data_version,
                                args.id_version.as_deref(),
                            )),
                            Ok((404, _)) => (
                                404,
                                json!({"error": "not_found", "message": "no such id"}),
                                0,
                                0,
                            ),
                            Ok((429, _)) => (
                                429,
                                json!({"error":"rate_limited","message":"ID index rate limited"}),
                                0,
                                0,
                            ),
                            _ => (
                                502,
                                json!({"error": "id_index_unavailable", "message": "ID index unavailable"}),
                                0,
                                0,
                            ),
                        }
                    } else {
                        (
                            400,
                            json!({"error": "invalid_request", "message": "not an Overture id"}),
                            0,
                            0,
                        )
                    }
                }
                Route::Health => (
                    200,
                    json!({"status": "ok", "engine": "proto", "index": data_version}),
                    0,
                    0,
                ),
                // The page, robots.txt, /diag and the pass to v1 are the
                // Worker's own.
                _ => (
                    404,
                    json!({"error": "not_found", "message":"unknown route"}),
                    0,
                    0,
                ),
            },
            (Ok(_), _) => (
                405,
                json!({"error": "method_not_allowed","message":"use GET or HEAD"}),
                0,
                0,
            ),
            (Err(message), _) => (
                400,
                json!({"error": "invalid_request", "message":message}),
                0,
                0,
            ),
        };
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut response = Response::from_string(if status == 204 {
            String::new()
        } else {
            body.to_string()
        })
        .with_status_code(status)
        .with_header(header("X-Storage-Reads", &reads.to_string()))
        .with_header(header("X-Storage-Bytes", &bytes.to_string()))
        .with_header(header("X-Query-Ms", &format!("{elapsed_ms:.2}")));
        for (name, value) in response_headers(status, &body) {
            response.add_header(header(name, value));
        }
        if let Err(error) = request.respond(response) {
            eprintln!("warning: response failed: {error}");
        }
    }
}
