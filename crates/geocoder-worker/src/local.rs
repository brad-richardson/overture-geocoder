//! Native entry point for running the `/v2/forward` free-text query path
//! against a build on the local filesystem.
//!
//! This exists so search-quality experiments can be scored without a deploy.
//! It runs the same retrieval, scoring, and cross-lane merge code the Worker
//! runs; only storage (files instead of R2 and the Cache API) and release
//! admission (stated directly instead of read from the catalog) differ.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::stac::cache_native::{read_stats, reset_read_stats};
use crate::stac::{ShardLoader, UserLocation};
use crate::v2::{
    forward_text, local_has_structured_address, local_parse_types, local_release, TextOutcome,
    V2Release,
};

/// Where a local build lives and what it is.
pub struct LocalConfig {
    /// Directory whose layout mirrors the bucket's object keys.
    pub root: PathBuf,
    /// Divisions core version directory under `root`, e.g. `2026-11-25.0`.
    pub core_version: String,
    /// Key of the promoted Places `routing.json`, relative to `root`.
    /// `None` serves divisions only.
    pub places_routing_key: Option<String>,
    pub overture_release: String,
    pub geocoder_build: String,
}

/// One query's answer plus what it cost in storage reads.
pub struct LocalResponse {
    pub status: u16,
    pub body: Value,
    pub storage_reads: u64,
    pub storage_bytes: u64,
}

pub struct LocalGeocoder {
    loader: ShardLoader,
    release: V2Release,
}

impl LocalGeocoder {
    pub fn open(config: LocalConfig) -> Result<Self, String> {
        if !config.root.join(&config.core_version).is_dir() {
            return Err(format!(
                "divisions core {} not found under {}",
                config.core_version,
                config.root.display()
            ));
        }
        if let Some(key) = &config.places_routing_key {
            if !key.ends_with("/routing.json") || !config.root.join(key).is_file() {
                return Err(format!(
                    "Places routing object {key} not found under {}",
                    config.root.display()
                ));
            }
        }
        let release = local_release(
            &config.core_version,
            config.places_routing_key.as_deref(),
            &config.overture_release,
            &config.geocoder_build,
        );
        Ok(Self {
            loader: ShardLoader::local(config.root),
            release,
        })
    }

    /// Answer one free-text forward query. `params` are the URL query
    /// parameters of `/v2/forward`, already percent-decoded.
    pub fn forward(&self, params: &HashMap<String, String>) -> LocalResponse {
        reset_read_stats();
        let (status, body) = self.forward_inner(params);
        let (storage_reads, storage_bytes) = read_stats();
        LocalResponse {
            status,
            body,
            storage_reads,
            storage_bytes,
        }
    }

    fn forward_inner(&self, params: &HashMap<String, String>) -> (u16, Value) {
        let types = match local_parse_types(params.get("types")) {
            Ok(types) => types,
            Err(message) => return error_body("invalid_request", &message, 400),
        };
        if local_has_structured_address(params) {
            return error_body(
                "capability_unavailable",
                "structured address lookup is not served by the local harness",
                503,
            );
        }
        let mut location = UserLocation::default();
        // Production derives a country bias from the Cloudflare geo headers.
        // The harness has no caller location unless a case states one.
        if let Some(country) = params.get("ip_country") {
            location.country = Some(country.to_uppercase());
        }
        let outcome = futures::executor::block_on(forward_text(
            &self.loader,
            &self.release,
            params,
            &types,
            location,
        ));
        match outcome {
            Ok(TextOutcome::Body(body)) => (200, body),
            Ok(TextOutcome::Error {
                code,
                message,
                status,
            }) => error_body(code, &message, status),
            Err(error) => error_body("internal_error", &format!("{error:?}"), 500),
        }
    }
}

fn error_body(code: &str, message: &str, status: u16) -> (u16, Value) {
    (status, json!({"error": code, "message": message}))
}
