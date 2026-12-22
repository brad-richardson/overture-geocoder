//! Files derived from a built index that cut storage round trips at query
//! time. Each range read from object storage costs 50-250 ms, so a query's
//! latency follows how many reads it must make one after another; these let
//! it skip some of them.
//!
//! * `terms-inline.dict` / `terms-inline.idx`: the dictionary again, with
//!   each short posting list stored after its term, so looking a rare word
//!   up also brings its postings.
//! * `skips.bin`: every long list's skip table, small enough in total to
//!   hold in memory.
//! * `areas.bloom`: a Bloom filter of the area directory's keys, so a run of
//!   words that names no place costs no read.
//! * `common.terms`: the words common enough to have pair lists, so the pair
//!   lookups can go out with the word lookups.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use memmap2::Mmap;

use crate::format::*;

/// Lists up to this many entries are stored with their dictionary term.
pub const INLINE_DF: usize = 24;
/// Bloom filter bits per area row, and probes per key.
pub const BLOOM_BITS_PER_KEY: usize = 10;
pub const BLOOM_PROBES: u64 = 5;

/// Bit positions of a key in a Bloom filter of `bits` bits.
pub fn bloom_positions(key: u64, bits: u64) -> impl Iterator<Item = u64> {
    let step = (key.rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15) | 1;
    (0..BLOOM_PROBES).map(move |probe| key.wrapping_add(probe.wrapping_mul(step)) % bits)
}

pub struct AccelStats {
    pub terms: u64,
    pub inline_terms: u64,
    pub inline_dict_bytes: u64,
    pub skip_lists: u64,
    pub skip_bytes: u64,
    pub common_terms: u64,
    pub bloom_bytes: u64,
}

fn io<T>(result: std::io::Result<T>, what: &str) -> Result<T, String> {
    result.map_err(|error| format!("{what}: {error}"))
}

/// Writes `pointers.bin` and `pointers.idx`: for every address street, where
/// its house numbers are, keyed by record number. Returns the row count.
pub fn write_pointers(dir: &Path) -> Result<u64, String> {
    use crate::search::{POINTER_PAGE_ROWS, POINTER_ROW};
    let file = io(File::open(dir.join("records.bin")), "records.bin")?;
    // Safety: the index is not modified while this runs.
    let records = unsafe { io(Mmap::map(&file), "records.bin")? };
    let mut rows = BufWriter::new(io(File::create(dir.join("pointers.bin")), "pointers.bin")?);
    let mut index = BufWriter::new(io(File::create(dir.join("pointers.idx")), "pointers.idx")?);
    let mut count = 0u64;
    for (doc, line) in records.split(|&byte| byte == b'\n').enumerate() {
        // The id is the first field; only address streets' ids start "n:".
        if !line.starts_with(b"n:") {
            continue;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        let Some(fields) = split_row(text) else {
            continue;
        };
        if fields[FIELD_KIND] != "address" {
            continue;
        }
        let Some((offset, length)) = crate::numbers::parse_pointer(fields[0]) else {
            continue;
        };
        if count.is_multiple_of(POINTER_PAGE_ROWS as u64) {
            io(index.write_all(&(doc as u32).to_le_bytes()), "pointers.idx")?;
        }
        let mut row = [0u8; POINTER_ROW];
        row[..4].copy_from_slice(&(doc as u32).to_le_bytes());
        row[4..8].copy_from_slice(&(length as u32).to_le_bytes());
        row[8..].copy_from_slice(&offset.to_le_bytes());
        io(rows.write_all(&row), "pointers.bin")?;
        count += 1;
    }
    io(rows.flush(), "pointers.bin")?;
    io(index.flush(), "pointers.idx")?;
    let meta_path = dir.join("meta.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&io(std::fs::read(&meta_path), "meta.json")?)
            .map_err(|error| format!("meta.json: {error}"))?;
    meta["pointer_rows"] = serde_json::json!(count);
    io(
        std::fs::write(&meta_path, serde_json::to_vec_pretty(&meta).unwrap()),
        "meta.json",
    )?;
    Ok(count)
}

pub fn write(dir: &Path) -> Result<AccelStats, String> {
    let map = |name: &str| -> Result<Mmap, String> {
        let file = io(File::open(dir.join(name)), name)?;
        // Safety: the index is not modified while this runs.
        unsafe { io(Mmap::map(&file), name) }
    };
    let dict = map("terms.dict")?;
    let postings = map("postings.bin")?;
    let areas = map("areas.bin")?;

    let create = |name: &str| -> Result<BufWriter<File>, String> {
        Ok(BufWriter::with_capacity(
            1 << 20,
            io(File::create(dir.join(name)), name)?,
        ))
    };
    let mut out_dict = create("terms-inline.dict")?;
    let mut out_index = create("terms-inline.idx")?;
    let mut common = create("common.terms")?;
    // (list offset, skip values)
    let mut skips: Vec<(u64, Vec<u32>)> = Vec::new();
    let mut stats = AccelStats {
        terms: 0,
        inline_terms: 0,
        inline_dict_bytes: 0,
        skip_lists: 0,
        skip_bytes: 0,
        common_terms: 0,
        bloom_bytes: 0,
    };
    let mut at = 0usize;
    let mut written = 0u64;
    while at < dict.len() {
        let length = u16::from_le_bytes(dict[at..at + 2].try_into().unwrap()) as usize;
        let term = &dict[at + 2..at + 2 + length];
        let fixed = at + 2 + length;
        let df = u32::from_le_bytes(dict[fixed..fixed + 4].try_into().unwrap()) as usize;
        let offset = u64::from_le_bytes(dict[fixed + 4..fixed + 12].try_into().unwrap());
        let layout = TermLayout { df, offset };
        if stats.terms.is_multiple_of(DICT_BLOCK_TERMS as u64) {
            io(out_index.write_all(&written.to_le_bytes()), "index")?;
            io(out_index.write_all(&(length as u16).to_le_bytes()), "index")?;
            io(out_index.write_all(term), "index")?;
        }
        io(out_dict.write_all(&dict[at..fixed + 12]), "dictionary")?;
        written += (fixed + 12 - at) as u64;
        if df <= INLINE_DF {
            let start = layout.entries_offset() as usize;
            let list = &postings[start..start + df * ENTRY_BYTES];
            io(out_dict.write_all(list), "dictionary")?;
            written += list.len() as u64;
            stats.inline_terms += 1;
        }
        if layout.chunks() > 0 {
            let start = layout.skip_offset() as usize;
            let table = postings[start..start + layout.chunks() * 4]
                .chunks_exact(4)
                .map(|row| u32::from_le_bytes(row.try_into().unwrap()))
                .collect();
            skips.push((offset, table));
        }
        if df > PAIR_MIN_DF && crate::text::is_word_term(&String::from_utf8_lossy(term)) {
            io(common.write_all(term), "common terms")?;
            io(common.write_all(b"\n"), "common terms")?;
            stats.common_terms += 1;
        }
        stats.terms += 1;
        at = fixed + 12;
    }
    io(out_dict.flush(), "dictionary")?;
    io(out_index.flush(), "index")?;
    io(common.flush(), "common terms")?;
    stats.inline_dict_bytes = written;

    // skips.bin: count, then list offsets (ascending), then each table's
    // start in the values (count + 1 of them), then the values.
    skips.sort_by_key(|(offset, _)| *offset);
    let mut out = create("skips.bin")?;
    io(out.write_all(&(skips.len() as u32).to_le_bytes()), "skips")?;
    for (offset, _) in &skips {
        io(out.write_all(&offset.to_le_bytes()), "skips")?;
    }
    let mut start = 0u32;
    for (_, table) in &skips {
        io(out.write_all(&start.to_le_bytes()), "skips")?;
        start += table.len() as u32;
    }
    io(out.write_all(&start.to_le_bytes()), "skips")?;
    for (_, table) in &skips {
        for value in table {
            io(out.write_all(&value.to_le_bytes()), "skips")?;
        }
    }
    io(out.flush(), "skips")?;
    stats.skip_lists = skips.len() as u64;
    stats.skip_bytes = 4 + skips.len() as u64 * 12 + 4 + u64::from(start) * 4;

    let rows = areas.len() / AREA_ROW_BYTES;
    let bits = ((rows * BLOOM_BITS_PER_KEY).max(64) as u64).next_multiple_of(8);
    let mut bloom = vec![0u8; (bits / 8) as usize];
    for row in areas.chunks_exact(AREA_ROW_BYTES) {
        let key = u64::from_le_bytes(row[..8].try_into().unwrap());
        for bit in bloom_positions(key, bits) {
            bloom[(bit / 8) as usize] |= 1 << (bit % 8);
        }
    }
    io(std::fs::write(dir.join("areas.bloom"), &bloom), "bloom")?;
    stats.bloom_bytes = bloom.len() as u64;

    // Tell readers the inline dictionary is there.
    let meta_path = dir.join("meta.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&io(std::fs::read(&meta_path), "meta.json")?)
            .map_err(|error| format!("meta.json: {error}"))?;
    meta["inline_df"] = serde_json::json!(INLINE_DF);
    meta["inline_dict_bytes"] = serde_json::json!(written);
    io(
        std::fs::write(&meta_path, serde_json::to_vec_pretty(&meta).unwrap()),
        "meta.json",
    )?;
    write_pointers(dir)?;
    Ok(stats)
}
