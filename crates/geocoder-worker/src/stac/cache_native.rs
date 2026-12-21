//! Native (non-wasm) storage primitives: the read API `cache.rs` exposes over
//! R2 and the Cache API, served from a local directory instead.
//!
//! The directory mirrors the bucket's object keys, so every caller — routing,
//! head and routed range lookups, the division shards — runs unchanged. There
//! is no edge cache; each call is one file read, and the per-thread counters
//! below record how many reads and bytes a query cost, which is the closest
//! native proxy for the range requests a production query would make.

use std::cell::Cell;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};

use bytes::Bytes;
use sha2::{Digest, Sha256};
use worker::{Error, Result};

use super::cache::{validate_at_most_prefix_length, CacheRangeRead};
use super::{not_found, ShardLoader};

thread_local! {
    static READS: Cell<u64> = const { Cell::new(0) };
    static READ_BYTES: Cell<u64> = const { Cell::new(0) };
}

/// Storage reads and bytes since the last [`reset_read_stats`].
pub(crate) fn read_stats() -> (u64, u64) {
    (READS.with(Cell::get), READ_BYTES.with(Cell::get))
}

pub(crate) fn reset_read_stats() {
    READS.with(|reads| reads.set(0));
    READ_BYTES.with(|bytes| bytes.set(0));
}

fn record_read(bytes: usize) {
    READS.with(|reads| reads.set(reads.get() + 1));
    READ_BYTES.with(|total| total.set(total.get() + bytes as u64));
}

fn io_error(key: &str, error: std::io::Error) -> Error {
    Error::RustError(format!("local read of {key} failed: {error}"))
}

impl ShardLoader {
    fn open_local(&self, key: &str) -> Result<Option<(File, u64)>> {
        // Object keys never traverse upward; refuse anything that would
        // escape the serving root.
        if key.split('/').any(|part| part == "..") || key.starts_with('/') {
            return Err(Error::RustError(format!("refusing unsafe key {key}")));
        }
        match File::open(self.local_root.join(key)) {
            Ok(file) => {
                let metadata = file.metadata().map_err(|error| io_error(key, error))?;
                if !metadata.is_file() {
                    return Ok(None);
                }
                Ok(Some((file, metadata.len())))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(io_error(key, error)),
        }
    }

    /// Read up to `length` bytes starting at `offset`; short at end of file.
    fn read_local_extent(&self, key: &str, offset: u64, length: u64) -> Result<Option<Vec<u8>>> {
        let Some((mut file, size)) = self.open_local(key)? else {
            return Ok(None);
        };
        let available = size.saturating_sub(offset).min(length);
        let mut bytes = vec![0_u8; available as usize];
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| io_error(key, error))?;
        file.read_exact(&mut bytes)
            .map_err(|error| io_error(key, error))?;
        record_read(bytes.len());
        Ok(Some(bytes))
    }

    pub(crate) async fn immutable_object_identity(
        &self,
        key: &str,
        max_bytes: u64,
    ) -> Result<(u64, String)> {
        let (_, size) = self.open_local(key)?.ok_or_else(|| not_found(key))?;
        if size == 0 || size > max_bytes {
            return Err(Error::RustError(format!(
                "Immutable object {key} is outside its identity-stream size cap"
            )));
        }
        let bytes = self
            .read_local_extent(key, 0, size)?
            .ok_or_else(|| not_found(key))?;
        Ok((size, format!("{:x}", Sha256::digest(&bytes))))
    }

    pub(crate) async fn cached_get(&self, key: &str, _ttl: u64) -> Result<Option<Bytes>> {
        Ok(self.read_local_extent(key, 0, u64::MAX)?.map(Bytes::from))
    }

    pub(crate) async fn cached_range_read_measured_with_ttl(
        &self,
        key: &str,
        offset: u64,
        length: u64,
        _ttl: u64,
    ) -> Result<Option<CacheRangeRead>> {
        let Some(bytes) = self.read_local_extent(key, offset, length)? else {
            return Ok(None);
        };
        if bytes.len() as u64 != length {
            return Err(Error::RustError(
                "local range length differs from requested extent".into(),
            ));
        }
        Ok(Some(CacheRangeRead {
            bytes: Bytes::from(bytes),
            cache_hit: false,
        }))
    }

    pub(crate) async fn cached_bounded_prefix_read_measured(
        &self,
        key: &str,
        max_bytes: usize,
        _ttl: u64,
    ) -> Result<Option<CacheRangeRead>> {
        let sentinel_length = max_bytes
            .checked_add(1)
            .ok_or_else(|| Error::RustError("Bounded prefix length overflow".into()))?;
        let Some(bytes) = self.read_local_extent(key, 0, sentinel_length as u64)? else {
            return Ok(None);
        };
        if bytes.len() > max_bytes {
            return Err(Error::RustError(format!(
                "local object {key} exceeds bounded prefix cap"
            )));
        }
        Ok(Some(CacheRangeRead {
            bytes: Bytes::from(bytes),
            cache_hit: false,
        }))
    }

    pub(crate) async fn cached_at_most_prefix_read_measured(
        &self,
        key: &str,
        max_bytes: usize,
        _ttl: u64,
    ) -> Result<Option<CacheRangeRead>> {
        validate_at_most_prefix_length(0, max_bytes)?;
        let Some(bytes) = self.read_local_extent(key, 0, max_bytes as u64)? else {
            return Ok(None);
        };
        if bytes.is_empty() {
            return Err(Error::RustError("local prefix body is empty".into()));
        }
        validate_at_most_prefix_length(bytes.len(), max_bytes)?;
        Ok(Some(CacheRangeRead {
            bytes: Bytes::from(bytes),
            cache_hit: false,
        }))
    }

    pub(crate) async fn cached_suffix_read(
        &self,
        key: &str,
        suffix_size: u64,
    ) -> Result<Option<(u64, Bytes)>> {
        let Some((_, size)) = self.open_local(key)? else {
            return Ok(None);
        };
        let offset = size.saturating_sub(suffix_size);
        let bytes = self
            .read_local_extent(key, offset, suffix_size)?
            .ok_or_else(|| not_found(key))?;
        Ok(Some((size, Bytes::from(bytes))))
    }
}
