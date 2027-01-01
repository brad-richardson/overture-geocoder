// Prototype: entry and row widths are named constants read through
// `chunks_exact`, which reads better here than `as_chunks`.
#![allow(
    clippy::chunks_exact_to_as_chunks,
    clippy::type_complexity,
    clippy::too_many_lines
)]
//! PROTOTYPE search index: complete posting lists in range-readable files.
//!
//! The production Places index keeps a precomputed top few records per token
//! (10 globally, 256 per geographic cell) and discards the rest at build time,
//! so a record that loses that cut can never be retrieved, whatever the query
//! says. This crate tests the opposite trade: keep every posting, and make the
//! lists cheap to read selectively.
//!
//! Layout, all immutable files meant to be read by byte range:
//!
//! * Records are numbered in Morton (Z-curve) order of their location, so a
//!   record number is also a rough position on the map and any posting list,
//!   sorted by record number, is spatially sorted for free.
//! * `postings.bin` holds, per term, fixed-width entries carrying enough to
//!   filter and pre-rank without touching the record: a Bloom signature of the
//!   record's other name tokens, a hash of its locality, quantized coordinates
//!   and a prominence byte. Long lists get a skip table (so a geographic
//!   window is a few chunk reads) and a short "top by prominence" list (for
//!   queries with no location).
//! * `terms.dict` is the sorted term dictionary in fixed-count blocks; a
//!   sorted layout makes prefix expansion a contiguous scan.
//! * `records.bin` stores the records in blocks, fetched only for finalists.
//!
//! Nothing here is wired to production or to the construction-v1 contracts.

#[cfg(not(target_arch = "wasm32"))]
pub mod accel;
pub mod api;
#[cfg(not(target_arch = "wasm32"))]
pub mod build;
pub mod compact;
pub mod filters;
pub mod format;
#[cfg(not(target_arch = "wasm32"))]
pub mod fs;
pub mod numbers;
pub mod patience;
pub mod records;
pub mod reverse;
pub mod search;
pub mod suggest;
pub mod text;
pub mod viewbox;
pub mod written;
