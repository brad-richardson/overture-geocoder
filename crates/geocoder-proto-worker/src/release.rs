//! Resolve a single immutable generation per request. An explicit null rolls
//! back to the configured index. Keep a warm value briefly during R2 outages.
use std::rc::Rc;

use futures_util::{lock::Mutex, FutureExt};
use worker::{Bucket, Context, Date, Env, Error, Result};

const ACTIVE: &str = "candidates/active-v1.json";
const REFRESH_MS: u64 = 60_000;
const MAX_STALE_MS: u64 = 300_000;

#[derive(Default)]
struct Cached {
    prefix: Option<String>,
    loaded: u64,
    retry: u64,
}

thread_local! {
    static ACTIVE_INDEX: Rc<Mutex<Cached>> = Rc::new(Mutex::new(Cached::default()));
}

fn invalid() -> Error {
    Error::RustError("invalid V2 release pointer".into())
}

async fn read(bucket: Bucket, fallback: &str) -> Result<String> {
    let Some(object) = bucket.get(ACTIVE).execute().await? else {
        return Ok(fallback.into());
    };
    if object.size() > 4096 {
        return Err(invalid());
    }
    let bytes = object.body().ok_or_else(invalid)?.bytes().await?;
    parse(&bytes, fallback)
}

fn parse(bytes: &[u8], fallback: &str) -> Result<String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if value["version"] != 1 {
        return Err(invalid());
    }
    let field = value.get("prefix").ok_or_else(invalid)?;
    if field.is_null() {
        return Ok(fallback.into());
    }
    let prefix = field.as_str().ok_or_else(invalid)?;
    let name = prefix
        .strip_prefix("candidates/")
        .and_then(|s| s.strip_suffix('/'))
        .ok_or_else(invalid)?;
    let parts: Vec<_> = name.split('.').collect();
    if name.len() > 96
        || parts.len() != 4
        || parts[0].len() != 10
        || !parts[0].bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
        || parts[1..]
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(invalid());
    }
    Ok(prefix.to_owned())
}

#[cfg(test)]
#[test]
fn promotion_evidence_does_not_change_the_serving_prefix() {
    let first = "candidates/2026-12-16.0.123.1/";
    let second = "candidates/2026-12-16.0.456.1/";
    let mut pointer = serde_json::json!({
        "version": 1, "prefix": second, "previous": first, "change": "a".repeat(32),
        "snapshot": "b".repeat(64), "previous_snapshot": "c".repeat(64)
    });
    assert_eq!(
        parse(pointer.to_string().as_bytes(), first).unwrap(),
        second
    );
    pointer["prefix"] = serde_json::Value::Null;
    assert_eq!(parse(pointer.to_string().as_bytes(), first).unwrap(), first);
    pointer["prefix"] = serde_json::json!("candidates/invalid/");
    assert!(parse(pointer.to_string().as_bytes(), first).is_err());
}

pub async fn resolve(env: &Env, ctx: &Context, metrics: &Rc<super::Metrics>) -> Result<String> {
    let fallback = env.var("INDEX_PREFIX")?.to_string();
    if !env
        .var("FOLLOW_V2_RELEASE")
        .is_ok_and(|x| x.to_string() == "1")
    {
        return Ok(fallback);
    }
    let metrics = Rc::clone(metrics);
    let state = ACTIVE_INDEX.with(Rc::clone);
    let bucket = env.bucket("INDEX_BUCKET")?;
    let (refresh, response) = async move {
        let mut slot = state.lock().await;
        let now = Date::now().as_millis();
        if now >= slot.retry {
            super::add(&metrics.r2_metadata, 1);
            match read(bucket, &fallback).await {
                Ok(prefix) => {
                    slot.prefix = Some(prefix);
                    slot.loaded = now;
                    slot.retry = now + REFRESH_MS;
                }
                Err(_) => {
                    worker::console_log!("V2 release pointer refresh failed");
                    slot.retry = now + 5000;
                }
            }
        }
        if now.saturating_sub(slot.loaded) > MAX_STALE_MS {
            return Err(invalid());
        }
        slot.prefix.clone().ok_or_else(invalid)
    }
    .remote_handle();
    ctx.wait_until(refresh);
    response.await
}
