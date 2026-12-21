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

struct R2Storage {
    bucket: Bucket,
    prefix: String,
}

impl Storage for R2Storage {
    async fn read(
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
        "/v2/forward" | "/proto/v2/forward" => {}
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
    };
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
    let mut response = json(status, &body)?;
    let headers = response.headers_mut();
    headers.set("X-Storage-Reads", &reads.to_string())?;
    headers.set("X-Storage-Bytes", &bytes.to_string())?;
    headers.set("X-Query-Ms", &(finished - loaded).to_string())?;
    headers.set("X-Tables-Ms", &(loaded - started).to_string())?;
    headers.set("X-Cold", if cold { "1" } else { "0" })?;
    headers.set("Cache-Control", "no-store")?;
    Ok(response)
}
