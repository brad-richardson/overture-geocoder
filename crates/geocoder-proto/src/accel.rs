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
    let mut records = crate::records::Scan::open(dir)?;
    let mut rows = BufWriter::new(io(File::create(dir.join("pointers.bin")), "pointers.bin")?);
    let mut index = BufWriter::new(io(File::create(dir.join("pointers.idx")), "pointers.idx")?);
    let mut count = 0u64;
    let mut next_doc = 0u32;
    while let Some((_, line)) = records.next_line()? {
        let doc = next_doc;
        next_doc += 1;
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
            io(index.write_all(&doc.to_le_bytes()), "pointers.idx")?;
        }
        let mut row = [0u8; POINTER_ROW];
        row[..4].copy_from_slice(&doc.to_le_bytes());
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

/// Write `names.bin` and `names.idx`: the exact names of countries, regions
/// and large towns, each with the record it names, so that a query that is
/// just such a name is answered from one small read. Returns the pages
/// written.
pub fn write_names(dir: &Path) -> Result<u64, String> {
    use crate::search::{NAME_MIN_PROMINENCE, NAME_PAGE};
    use crate::text::{hash64, tokenize_query};
    let meta: serde_json::Value =
        serde_json::from_slice(&io(std::fs::read(dir.join("meta.json")), "meta.json")?)
            .map_err(|error| format!("meta.json: {error}"))?;
    crate::text::set_one_form(meta["forms"].as_u64() == Some(2));
    let mut records = crate::records::Scan::open(dir)?;
    let mut entries: Vec<(u64, Vec<u8>)> = Vec::new();
    while let Some((_, line)) = records.next_line()? {
        let Ok(text) = std::str::from_utf8(line) else {
            continue;
        };
        let Some(fields) = split_row(text) else {
            continue;
        };
        if fields[FIELD_KIND] != "division" {
            continue;
        }
        let prominence: u32 = fields[7].parse().unwrap_or(0);
        let always = matches!(fields[3], "country" | "dependency" | "region");
        if !always && prominence < NAME_MIN_PROMINENCE {
            continue;
        }
        let mut alternates = fields[crate::format::FIELD_ALT_NAMES].split('|');
        let english = alternates.next().unwrap_or("");
        let mut seen: Vec<u64> = Vec::new();
        for (name, alternate) in std::iter::once((fields[1], false))
            .chain(std::iter::once((english, false)))
            .chain(alternates.map(|name| (name, true)))
        {
            let tokens = tokenize_query(name);
            if tokens.is_empty() {
                continue;
            }
            let key = hash64(&tokens.join(" "));
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            // The record with only the names this key needs: its own, the
            // English one, and the alternate that matched. No ancestors:
            // the query has no words left over to check them against.
            let mut reduced = fields;
            reduced[4] = "";
            let names = if alternate {
                format!("{english}|{name}")
            } else {
                english.to_string()
            };
            reduced[crate::format::FIELD_ALT_NAMES] = &names;
            let row = reduced.join("\t");
            if row.len() + 10 > NAME_PAGE {
                continue;
            }
            entries.push((key, row.into_bytes()));
        }
    }
    entries.sort();
    let mut rows = BufWriter::new(io(File::create(dir.join("names.bin")), "names.bin")?);
    let mut index = BufWriter::new(io(File::create(dir.join("names.idx")), "names.idx")?);
    let mut pages = 0u64;
    let mut used = NAME_PAGE;
    for (key, row) in &entries {
        let need = 10 + row.len();
        if used + need > NAME_PAGE {
            // Zeros to the end of the page: a zero length ends it.
            if pages > 0 {
                io(rows.write_all(&vec![0u8; NAME_PAGE - used]), "names.bin")?;
            }
            io(index.write_all(&key.to_le_bytes()), "names.idx")?;
            pages += 1;
            used = 0;
        }
        io(rows.write_all(&key.to_le_bytes()), "names.bin")?;
        io(
            rows.write_all(&(row.len() as u16).to_le_bytes()),
            "names.bin",
        )?;
        io(rows.write_all(row), "names.bin")?;
        used += need;
    }
    if pages > 0 {
        io(rows.write_all(&vec![0u8; NAME_PAGE - used]), "names.bin")?;
    }
    io(rows.flush(), "names.bin")?;
    io(index.flush(), "names.idx")?;
    let meta_path = dir.join("meta.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&io(std::fs::read(&meta_path), "meta.json")?)
            .map_err(|error| format!("meta.json: {error}"))?;
    meta["name_pages"] = serde_json::json!(pages);
    io(
        std::fs::write(&meta_path, serde_json::to_vec_pretty(&meta).unwrap()),
        "meta.json",
    )?;
    Ok(pages)
}

pub fn write(dir: &Path) -> Result<AccelStats, String> {
    let stats = write_lists(dir)?;
    write_pointers(dir)?;
    Ok(stats)
}

/// `write` without the pointers: what is derived from the dictionary, the
/// postings and the areas alone, so that a job needs no records for it.
pub fn write_lists(dir: &Path) -> Result<AccelStats, String> {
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
    Ok(stats)
}

/// Rewrite the cell index and the record offsets of a built index as tables
/// of steps (see `compact`), and say so in `meta.json`. Returns the bytes
/// before and after.
pub fn compact_tables(dir: &Path) -> Result<(u64, u64), String> {
    use crate::compact::{join_cells, Steps};
    let meta_path = dir.join("meta.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&io(std::fs::read(&meta_path), "meta.json")?)
            .map_err(|error| format!("meta.json: {error}"))?;
    if meta["tables"].as_str() == Some("steps") {
        return Err("the tables are steps already".to_string());
    }
    let cells = io(std::fs::read(dir.join("cells.idx")), "cells.idx")?;
    let offsets = io(std::fs::read(dir.join("records.idx")), "records.idx")?;
    let before = (cells.len() + offsets.len()) as u64;
    let word = |row: &[u8]| u64::from(u32::from_le_bytes(row.try_into().unwrap()));
    let codes = Steps::from_values(cells.chunks_exact(8).map(|row| word(&row[..4])))?;
    let docs = Steps::from_values(cells.chunks_exact(8).map(|row| word(&row[4..])))?;
    let offsets = Steps::from_values(
        offsets
            .chunks_exact(8)
            .map(|row| u64::from_le_bytes(row.try_into().unwrap())),
    )?;
    let (cells, offsets) = (join_cells(&codes, &docs), offsets.to_bytes());
    let after = (cells.len() + offsets.len()) as u64;
    // New files beside the old, then moved over them: the directory may be
    // links to another index's files, which must stay as they are.
    for (name, bytes) in [("cells.idx", cells), ("records.idx", offsets)] {
        let fresh = dir.join(format!("{name}.steps"));
        io(std::fs::write(&fresh, bytes), name)?;
        io(std::fs::rename(&fresh, dir.join(name)), name)?;
    }
    meta["tables"] = serde_json::json!("steps");
    let fresh = dir.join("meta.json.steps");
    io(
        std::fs::write(&fresh, serde_json::to_vec_pretty(&meta).unwrap()),
        "meta.json",
    )?;
    io(std::fs::rename(&fresh, &meta_path), "meta.json")?;
    Ok((before, after))
}

/// Say in `meta.json` that the index keeps one form of words written
/// several ways and house-number blocks of the newer form.
pub fn mark_v9(dir: &Path) -> Result<(), String> {
    let meta_path = dir.join("meta.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&io(std::fs::read(&meta_path), "meta.json")?)
            .map_err(|error| format!("meta.json: {error}"))?;
    meta["forms"] = serde_json::json!(2);
    meta["numbers"] = serde_json::json!(2);
    io(
        std::fs::write(&meta_path, serde_json::to_vec_pretty(&meta).unwrap()),
        "meta.json",
    )
}
