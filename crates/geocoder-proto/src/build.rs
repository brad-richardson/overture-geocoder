//! Build the prototype index from the projected Places TSV.
//!
//! Everything is held in memory: this is a workstation prototype. Peak use at
//! planet scale (about 99 million places) is roughly 17 GB.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use memmap2::{Mmap, MmapMut};

use crate::format::*;
use crate::text::{
    char_prefix, continuation_bits, country_code_hash, deletion_keys, hash64, is_gram,
    is_word_term, locality_hash, locality_key, pair_term, postcode_term, prefix2_bit, prefix3_bit,
    prefix3_term, region_code_hash, signature_bits, tokenize, tokenize_query,
};

#[derive(Clone, Copy, Default)]
struct DocMeta {
    name_sig: u64,
    prefix_sig: u32,
    locality: u16,
    lat_q: u32,
    lon_q: u32,
    prominence: u8,
    signals: u8,
    /// Name token count, plus the division flag.
    name_tokens: u8,
    country: u8,
}

pub struct BuildStats {
    pub records: usize,
    pub terms: usize,
    pub postings: usize,
    pub cells: usize,
    pub postings_bytes: u64,
    pub records_bytes: u64,
    pub dict_bytes: u64,
    pub fuzzy_rows: usize,
    pub locality_rows: usize,
    pub area_rows: usize,
}

fn io<T>(result: std::io::Result<T>, what: &str) -> Result<T, String> {
    result.map_err(|error| format!("{what}: {error}"))
}

pub fn build(tsv: &Path, out: &Path, log: &mut dyn FnMut(&str)) -> Result<BuildStats, String> {
    io(std::fs::create_dir_all(out), "create output directory")?;
    let file = io(File::open(tsv), "open input")?;
    // Safety: the input is not modified while the build runs.
    let data = unsafe { io(Mmap::map(&file), "map input")? };
    if data.len() > u64::MAX as usize {
        return Err("input too large".into());
    }

    // Pass 1: locate every row and order rows along the Z-curve.
    let mut order: Vec<(u64, u64)> = Vec::new();
    let mut start = 0usize;
    let mut skipped = 0usize;
    while start < data.len() {
        let end = data[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(data.len(), |offset| start + offset);
        let row = std::str::from_utf8(&data[start..end])
            .ok()
            .and_then(split_row);
        match row.and_then(|fields| {
            Some((
                fields[8].parse::<f64>().ok()?,
                fields[9].parse::<f64>().ok()?,
            ))
        }) {
            Some((lat, lon)) if lat.is_finite() && lon.is_finite() => {
                order.push((morton(lat, lon), start as u64));
            }
            _ => skipped += 1,
        }
        start = end + 1;
    }
    order.sort_unstable();
    if order.len() > u32::MAX as usize {
        return Err("more records than a 32-bit record number can address".into());
    }
    log(&format!(
        "{} rows located and ordered ({} skipped)",
        order.len(),
        skipped
    ));

    // Pass 2: number records in Z-order; write record blocks; collect each
    // record's terms and the per-record fields every posting entry repeats.
    let mut term_ids: HashMap<u64, u32> = HashMap::new();
    let mut terms: Vec<Box<str>> = Vec::new();
    let mut df: Vec<u32> = Vec::new();
    let mut metas: Vec<DocMeta> = Vec::with_capacity(order.len());
    let mut doc_terms: Vec<u32> = Vec::new();
    let mut pair_candidates: Vec<(u32, u32, u32)> = Vec::new();
    // For records with alternate names: per term, the signatures of only the
    // names that contain it, in the record's term order. A city named in 80
    // languages would otherwise carry a signature that matches any query.
    let mut overrides: Vec<(u64, u32, u8)> = Vec::new();
    // For a record that is not a division but has other names: per term,
    // the word count of the shortest name that holds it, so that "Tokyo
    // Tower" counts as the whole of a name of 東京タワー. One bit per record
    // says whether it has such entries.
    let mut alternate_lengths: Vec<u8> = Vec::new();
    let mut has_alternates: Vec<u8> = Vec::new();
    let mut doc_term_end: Vec<u64> = Vec::with_capacity(order.len());
    let mut cells: Vec<(u32, u32)> = Vec::new();
    // locality key -> coarse cell -> (records, sum of lat, sum of lon)
    let mut localities: HashMap<u64, HashMap<u32, (u32, f64, f64)>> = HashMap::new();
    // One row per distinct name of every division, AREA_ROW_BYTES each.
    let mut area_rows: Vec<[u8; AREA_ROW_BYTES]> = Vec::new();
    let mut records = BufWriter::new(io(File::create(out.join("records.bin")), "create records")?);
    let mut record_offsets: Vec<u64> = Vec::with_capacity(order.len() / RECORD_BLOCK + 2);
    let mut records_bytes = 0u64;

    for (doc, (code, offset)) in order.iter().enumerate() {
        let begin = *offset as usize;
        let end = data[begin..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(data.len(), |length| begin + length);
        let line = std::str::from_utf8(&data[begin..end]).map_err(|_| "row is not UTF-8")?;
        let fields = split_row(line).ok_or("row lost its shape between passes")?;

        if doc % RECORD_BLOCK == 0 {
            record_offsets.push(records_bytes);
        }
        io(records.write_all(line.as_bytes()), "write record")?;
        io(records.write_all(b"\n"), "write record")?;
        records_bytes += line.len() as u64 + 1;

        let cell = cell_of_morton(*code);
        if cells.last().map(|(last, _)| *last) != Some(cell) {
            cells.push((cell, doc as u32));
        }

        let division = is_division(&fields);
        // Index v9: a postcode's place row is found by its postcode term
        // alone, and an address street has its postcodes (as such terms)
        // where a place has its brand.
        let postcode_row = fields[FIELD_KIND] == "postcode";
        let name_tokens: Vec<String> = if postcode_row {
            vec![postcode_term(&tokenize(fields[1]).concat())]
        } else {
            names_of(&fields).flat_map(tokenize).collect()
        };
        let brand_tokens: Vec<String> = if fields[FIELD_KIND] == "address" {
            tokenize(fields[2])
                .iter()
                .map(|code| postcode_term(code))
                .collect()
        } else {
            tokenize(fields[2])
        };
        let mut name_sig = 0u64;
        let mut prefix_sig = 0u32;
        // (term, brand-only) pairs, unique per record. Name words also file
        // the record under their 3-character prefix, which is what
        // typeahead drives from.
        let mut record_terms: Vec<(String, bool)> = Vec::with_capacity(name_tokens.len() * 3);
        for (tokens, from_brand) in [(&name_tokens, false), (&brand_tokens, true)] {
            for token in tokens {
                name_sig |= signature_bits(token);
                record_terms.push((token.clone(), from_brand));
                if !from_brand && !is_gram(token) && !postcode_row {
                    prefix_sig |= prefix2_bit(token) | prefix3_bit(token);
                    record_terms.extend(prefix3_term(token).map(|term| (term, false)));
                }
            }
        }
        let name_sequence = tokenize_query(fields[1]);
        let mut seen: Vec<(u32, bool)> = Vec::with_capacity(record_terms.len());
        for (token, from_brand) in &record_terms {
            let key = hash64(token);
            let id = match term_ids.get(&key) {
                Some(id) => {
                    if &*terms[*id as usize] != token.as_str() {
                        return Err(format!("term hash collision: {token}"));
                    }
                    *id
                }
                None => {
                    let id = terms.len() as u32;
                    terms.push(token.as_str().into());
                    df.push(0);
                    term_ids.insert(key, id);
                    id
                }
            };
            if !seen.iter().any(|(existing, _)| *existing == id) {
                seen.push((id, *from_brand));
                df[id as usize] += 1;
            }
        }
        for (id, from_brand) in &seen {
            // The brand-only bit rides in the top bit of the stored term id.
            doc_terms.push(id | if *from_brand { 1 << 31 } else { 0 });
        }
        doc_term_end.push(doc_terms.len() as u64);
        if division {
            let names: Vec<(Vec<String>, u64, u32, u8)> = names_of(&fields)
                .map(|name| {
                    let tokens = tokenize(name);
                    let mut sig = 0u64;
                    let mut prefixes = 0u32;
                    for token in &tokens {
                        sig |= signature_bits(token);
                        if !is_gram(token) {
                            prefixes |= prefix2_bit(token) | prefix3_bit(token);
                        }
                    }
                    let length = tokenize_query(name)
                        .len()
                        .min(FLAG_NAME_TOKENS_MASK as usize);
                    (tokens, sig, prefixes, length as u8)
                })
                .collect();
            for (id, _) in &seen {
                let term = &*terms[*id as usize];
                let mut entry = (0u64, 0u32, FLAG_NAME_TOKENS_MASK);
                for (tokens, sig, prefixes, length) in &names {
                    let holds = tokens.iter().any(|token| {
                        token == term
                            || (!is_gram(token) && prefix3_term(token).as_deref() == Some(term))
                    });
                    if holds {
                        entry = (entry.0 | sig, entry.1 | prefixes, entry.2.min(*length));
                    }
                }
                overrides.push(entry);
            }
        }
        if doc / 8 >= has_alternates.len() {
            has_alternates.push(0);
        }
        if !division && !fields[FIELD_ALT_NAMES].is_empty() {
            has_alternates[doc / 8] |= 1 << (doc % 8);
            let names: Vec<(Vec<String>, u8)> = names_of(&fields)
                .map(|name| {
                    let length = tokenize_query(name)
                        .len()
                        .min(FLAG_NAME_TOKENS_MASK as usize);
                    (tokenize(name), length as u8)
                })
                .collect();
            let primary = names[0].1;
            for (id, _) in &seen {
                let term = &*terms[*id as usize];
                let shortest = names
                    .iter()
                    .filter(|(tokens, _)| {
                        tokens.iter().any(|token| {
                            token == term
                                || (!is_gram(token) && prefix3_term(token).as_deref() == Some(term))
                        })
                    })
                    .map(|(_, length)| *length)
                    .min();
                alternate_lengths.push(shortest.unwrap_or(primary));
            }
        }
        // Adjacent word pairs, kept as term ids until the word counts are
        // final and it is known which pairs deserve a list.
        for sequence in names_of(&fields).map(tokenize_query) {
            for pair in sequence.windows(2) {
                if is_gram(&pair[0]) || is_gram(&pair[1]) {
                    continue;
                }
                if let (Some(left), Some(right)) = (
                    term_ids.get(&hash64(&pair[0])),
                    term_ids.get(&hash64(&pair[1])),
                ) {
                    pair_candidates.push((doc as u32, *left, *right));
                }
            }
        }
        let lat: f64 = fields[8].parse().unwrap_or(0.0);
        let lon: f64 = fields[9].parse().unwrap_or(0.0);
        let (lat_q, lon_q) = (quantize_lat(lat), quantize_lon(lon));
        // A division's context (its ancestors) is matched on the record at
        // query time, so it has no locality hash and is not a locality
        // cluster itself.
        let locality_tokens = if division {
            Vec::new()
        } else {
            tokenize_query(fields[4])
        };
        if !locality_tokens.is_empty() {
            let shift = COORD_BITS - LOCALITY_CLUSTER_BITS;
            let coarse = (lon_q >> shift) << LOCALITY_CLUSTER_BITS | (lat_q >> shift);
            let cluster = localities
                .entry(locality_key(&locality_tokens))
                .or_default()
                .entry(coarse)
                .or_insert((0, 0.0, 0.0));
            cluster.0 += 1;
            cluster.1 += lat;
            cluster.2 += lon;
        }
        if division {
            area_rows_of(&fields, doc as u32, lat, lon, &mut area_rows);
        }
        let kind_flag = match fields[FIELD_KIND] {
            "division" => FLAG_DIVISION,
            "address" => FLAG_ADDRESS,
            "street" => FLAG_STREET,
            _ => 0,
        };
        metas.push(DocMeta {
            name_sig,
            prefix_sig,
            // A division's entry carries its region code where a place's
            // carries its city text: "vista ca" is then filtered to the
            // Vistas of regions coded CA without reading a record.
            locality: if division {
                fields[5]
                    .split_once('-')
                    .map_or(0, |(_, suffix)| region_code_hash(suffix))
            } else {
                locality_hash(&locality_tokens)
            },
            country: if fields[6].is_empty() {
                0
            } else {
                country_code_hash(fields[6])
            },
            lat_q,
            lon_q,
            prominence: fields[7].parse().unwrap_or(0),
            signals: fields[10].parse().unwrap_or(0),
            // Counted the way a query for the full name would be tokenized,
            // so "same number of tokens" means "the query is the whole name".
            name_tokens: name_sequence.len().min(FLAG_NAME_TOKENS_MASK as usize) as u8 | kind_flag,
        });
        if (doc + 1) % 10_000_000 == 0 {
            log(&format!(
                "{} records tokenized, {} terms",
                doc + 1,
                terms.len()
            ));
        }
    }
    record_offsets.push(records_bytes);
    io(records.flush(), "flush records")?;
    drop(records);
    // Pair lists, only where both words are common. In record order.
    let mut pair_postings: Vec<(u32, u32)> = Vec::new();
    for (doc, left, right) in pair_candidates.drain(..) {
        if (df[left as usize] as usize) <= PAIR_MIN_DF
            || (df[right as usize] as usize) <= PAIR_MIN_DF
        {
            continue;
        }
        let term = pair_term(&terms[left as usize], &terms[right as usize]);
        let key = hash64(&term);
        let id = match term_ids.get(&key) {
            Some(id) => *id,
            None => {
                let id = terms.len() as u32;
                terms.push(term.as_str().into());
                df.push(0);
                term_ids.insert(key, id);
                id
            }
        };
        // The same pair twice in one name is one posting.
        let repeated = pair_postings
            .iter()
            .rev()
            .take_while(|(other, _)| *other == doc)
            .any(|(_, other)| *other == id);
        if !repeated {
            pair_postings.push((doc, id));
            df[id as usize] += 1;
        }
    }
    drop(pair_candidates);
    drop(term_ids);
    if terms.len() >= (1 << 31) {
        return Err("too many terms for the prototype's 31-bit term ids".into());
    }
    log(&format!(
        "{} records, {} terms, {} postings ({} in word-pair lists)",
        metas.len(),
        terms.len(),
        doc_terms.len() + pair_postings.len(),
        pair_postings.len()
    ));

    // Sorted term order decides where each list lives in postings.bin.
    let mut sorted: Vec<u32> = (0..terms.len() as u32).collect();
    sorted.sort_unstable_by(|left, right| terms[*left as usize].cmp(&terms[*right as usize]));
    let mut cursor: Vec<u64> = vec![0; terms.len()];
    let mut running = 0u64;
    for id in &sorted {
        cursor[*id as usize] = running;
        running += u64::from(df[*id as usize]);
    }
    let list_start = cursor.clone();

    // Pass 3: scatter entries into term-sorted, record-ordered lists.
    let total = doc_terms.len() + pair_postings.len();
    // The scatter target is the build's largest buffer (28 bytes x a billion
    // postings), so it is a file-backed mapping: the kernel can write it out
    // under pressure instead of the build being killed for memory.
    let scratch_path = out.join("entries.scratch");
    let scratch = io(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&scratch_path),
        "create scratch",
    )?;
    io(
        scratch.set_len((total * ENTRY_BYTES) as u64),
        "size scratch",
    )?;
    // Safety: the scratch file is private to this build.
    let mut entries = unsafe { io(MmapMut::map_mut(&scratch), "map scratch")? };
    let mut term_start = 0u64;
    let mut pair_cursor = 0usize;
    let mut override_cursor = 0usize;
    let mut alternate_cursor = 0usize;
    for (doc, meta) in metas.iter().enumerate() {
        let term_end = doc_term_end[doc];
        let pair_start = pair_cursor;
        while pair_cursor < pair_postings.len() && pair_postings[pair_cursor].0 == doc as u32 {
            pair_cursor += 1;
        }
        let own = doc_terms[term_start as usize..term_end as usize]
            .iter()
            .copied();
        let pairs = pair_postings[pair_start..pair_cursor]
            .iter()
            .map(|(_, id)| *id);
        let own_count = (term_end - term_start) as usize;
        // How each of the record's name words goes on after its third
        // letter, by three-letter prefix: what its prefix-list entries carry.
        let mut continuations: Vec<(&str, u32)> = Vec::new();
        for stored in &doc_terms[term_start as usize..term_end as usize] {
            let word = &*terms[(stored & 0x7fff_ffff) as usize];
            if stored >> 31 == 1 || !is_word_term(word) {
                continue;
            }
            let Some(prefix) = char_prefix(word, 3) else {
                continue;
            };
            let bits = continuation_bits(word);
            match continuations.iter_mut().find(|(known, _)| *known == prefix) {
                Some((_, all)) => *all |= bits,
                None => continuations.push((prefix, bits)),
            }
        }
        // This record's per-term name lengths, if it has other names.
        let lengths: &[u8] = if has_alternates[doc / 8] >> (doc % 8) & 1 == 1 {
            alternate_cursor += own_count;
            &alternate_lengths[alternate_cursor - own_count..alternate_cursor]
        } else {
            &[]
        };
        let own_ids = &doc_terms[term_start as usize..term_end as usize];
        for (position, stored) in own.chain(pairs).enumerate() {
            let id = (stored & 0x7fff_ffff) as usize;
            let brand_only = stored >> 31 == 1;
            let mut meta = *meta;
            if meta.name_tokens & FLAG_DIVISION != 0 && position < own_count {
                let (sig, prefixes, length) = overrides[override_cursor];
                override_cursor += 1;
                meta.name_sig = sig;
                meta.prefix_sig = prefixes;
                meta.name_tokens = length | FLAG_DIVISION;
            } else if !lengths.is_empty() {
                let length = if position < own_count {
                    Some(lengths[position])
                } else {
                    // A word pair: a name that holds both words is at least
                    // as long as the shortest name holding either.
                    terms[id]
                        .strip_prefix('\u{3}')
                        .and_then(|pair| pair.split_once(' '))
                        .and_then(|(left, right)| {
                            let of = |word: &str| {
                                own_ids
                                    .iter()
                                    .position(|own| &*terms[(own & 0x7fff_ffff) as usize] == word)
                                    .map(|at| lengths[at])
                            };
                            Some(of(left)?.max(of(right)?))
                        })
                };
                if let Some(length) = length {
                    meta.name_tokens = (meta.name_tokens & !FLAG_NAME_TOKENS_MASK) | length;
                }
            }
            if let Some(prefix) = terms[id].strip_prefix('\u{1}') {
                meta.prefix_sig = continuations
                    .iter()
                    .find(|(known, _)| *known == prefix)
                    .map_or(0, |(_, bits)| *bits);
            }
            let slot = cursor[id] as usize * ENTRY_BYTES;
            cursor[id] += 1;
            Entry {
                doc: doc as u32,
                name_sig: meta.name_sig,
                prefix_sig: meta.prefix_sig,
                locality: meta.locality,
                lat_q: meta.lat_q,
                lon_q: meta.lon_q,
                prominence: meta.prominence,
                signals: meta.signals,
                flags: meta.name_tokens | if brand_only { FLAG_BRAND_ONLY } else { 0 },
                country: meta.country,
            }
            .encode(&mut entries[slot..slot + ENTRY_BYTES]);
        }
        term_start = term_end;
    }
    drop(doc_terms);
    drop(doc_term_end);
    drop(metas);
    log("posting lists assembled");

    // Write postings (top list, skip table, entries) and the dictionary.
    let mut postings = BufWriter::new(io(
        File::create(out.join("postings.bin")),
        "create postings",
    )?);
    let mut dict = BufWriter::new(io(
        File::create(out.join("terms.dict")),
        "create dictionary",
    )?);
    let mut dict_index = BufWriter::new(io(File::create(out.join("terms.idx")), "create index")?);
    let mut postings_bytes = 0u64;
    let mut dict_bytes = 0u64;
    // (deletion key, list length, list offset) for every real word term.
    // Then the term's dictionary block and its name signature.
    let mut fuzzy: Vec<(u64, u32, u64, u32, u64)> = Vec::new();
    for (ordinal, id) in sorted.iter().enumerate() {
        let term = &terms[*id as usize];
        let count = df[*id as usize] as usize;
        let first = list_start[*id as usize] as usize * ENTRY_BYTES;
        let list = &entries[first..first + count * ENTRY_BYTES];
        let layout = TermLayout {
            df: count,
            offset: postings_bytes,
        };

        if layout.top_entries() > 0 {
            let mut ranked: Vec<Entry> =
                list.chunks_exact(ENTRY_BYTES).map(Entry::decode).collect();
            let rank = |entry: &Entry| {
                (
                    entry.flags & FLAG_DIVISION != 0 && entry.prominence >= DIVISION_TOP_PROMINENCE,
                    entry.prominence,
                    entry.signals.count_ones(),
                    u32::MAX - entry.doc,
                )
            };
            ranked.select_nth_unstable_by(TOP_ENTRIES - 1, |left, right| {
                rank(right).cmp(&rank(left))
            });
            ranked.truncate(TOP_ENTRIES);
            ranked.sort_unstable_by_key(|left| std::cmp::Reverse(rank(left)));
            let mut buffer = [0u8; ENTRY_BYTES];
            for entry in &ranked {
                entry.encode(&mut buffer);
                io(postings.write_all(&buffer), "write top list")?;
            }
        }
        for chunk in 0..layout.chunks() {
            let at = chunk * CHUNK_ENTRIES * ENTRY_BYTES;
            io(postings.write_all(&list[at..at + 4]), "write skip table")?;
        }
        io(postings.write_all(list), "write entries")?;
        postings_bytes += layout.total_bytes();
        if is_word_term(term) && (4..=24).contains(&term.chars().count()) {
            for key in deletion_keys(term) {
                fuzzy.push((
                    key,
                    count as u32,
                    layout.offset,
                    (ordinal / DICT_BLOCK_TERMS) as u32,
                    signature_bits(term),
                ));
            }
        }

        if ordinal % DICT_BLOCK_TERMS == 0 {
            // Index row: block offset, then the block's first term.
            io(
                dict_index.write_all(&dict_bytes.to_le_bytes()),
                "write index",
            )?;
            io(
                dict_index.write_all(&(term.len() as u16).to_le_bytes()),
                "write index",
            )?;
            io(dict_index.write_all(term.as_bytes()), "write index")?;
        }
        if term.len() > u16::MAX as usize {
            return Err("term too long".into());
        }
        io(
            dict.write_all(&(term.len() as u16).to_le_bytes()),
            "write dictionary",
        )?;
        io(dict.write_all(term.as_bytes()), "write dictionary")?;
        io(
            dict.write_all(&(count as u32).to_le_bytes()),
            "write dictionary",
        )?;
        io(
            dict.write_all(&layout.offset.to_le_bytes()),
            "write dictionary",
        )?;
        dict_bytes += 2 + term.len() as u64 + 4 + 8;
    }
    io(postings.flush(), "flush postings")?;
    io(dict.flush(), "flush dictionary")?;
    io(dict_index.flush(), "flush index")?;

    let mut cell_file = BufWriter::new(io(File::create(out.join("cells.idx")), "create cells")?);
    for (cell, first_doc) in &cells {
        io(cell_file.write_all(&cell.to_le_bytes()), "write cells")?;
        io(cell_file.write_all(&first_doc.to_le_bytes()), "write cells")?;
    }
    io(cell_file.flush(), "flush cells")?;
    let mut offsets_file = BufWriter::new(io(
        File::create(out.join("records.idx")),
        "create record index",
    )?);
    for offset in &record_offsets {
        io(
            offsets_file.write_all(&offset.to_le_bytes()),
            "write record index",
        )?;
    }
    io(offsets_file.flush(), "flush record index")?;

    drop(entries);
    drop(scratch);
    io(std::fs::remove_file(&scratch_path), "remove scratch")?;
    log(&format!(
        "postings and dictionary written; {} fuzzy rows to sort",
        fuzzy.len()
    ));

    // Directories: sorted fixed-width rows plus a sparse index of each page's
    // first key, so a lookup is one page read.
    fuzzy.sort_unstable();
    let mut rows = Vec::with_capacity(fuzzy.len() * FUZZY_WIDE_ROW_BYTES);
    for (key, count, offset, block, signature) in &fuzzy {
        rows.extend_from_slice(&key.to_le_bytes());
        rows.extend_from_slice(&count.to_le_bytes());
        rows.extend_from_slice(&offset.to_le_bytes());
        rows.extend_from_slice(&block.to_le_bytes());
        rows.extend_from_slice(&signature.to_le_bytes());
    }
    write_directory(out, "fuzzy", &rows, FUZZY_WIDE_ROW_BYTES)?;
    let fuzzy_rows = fuzzy.len();
    drop(fuzzy);
    drop(rows);

    let mut locality_rows: Vec<(u64, u32, u32, u32)> = Vec::new();
    for (key, clusters) in &localities {
        let mut ranked: Vec<&(u32, f64, f64)> = clusters.values().collect();
        ranked.sort_unstable_by_key(|left| std::cmp::Reverse(left.0));
        for (count, lat_sum, lon_sum) in ranked.into_iter().take(LOCALITY_CLUSTERS) {
            let (lat, lon) = (lat_sum / f64::from(*count), lon_sum / f64::from(*count));
            locality_rows.push((*key, u32::MAX - count, quantize_lat(lat), quantize_lon(lon)));
        }
    }
    // Sorted by key, then largest cluster first (the count is stored inverted
    // for the sort and restored on write).
    locality_rows.sort_unstable();
    let mut rows = Vec::with_capacity(locality_rows.len() * LOCALITY_ROW_BYTES);
    for (key, inverted, lat_q, lon_q) in &locality_rows {
        rows.extend_from_slice(&key.to_le_bytes());
        rows.extend_from_slice(&lat_q.to_le_bytes());
        rows.extend_from_slice(&lon_q.to_le_bytes());
        rows.extend_from_slice(&(u32::MAX - inverted).to_le_bytes());
    }
    write_directory(out, "locality", &rows, LOCALITY_ROW_BYTES)?;

    // By name hash, then best-known first.
    area_rows.sort_unstable_by_key(|row| {
        (
            u64::from_le_bytes(row[..8].try_into().unwrap()),
            row[8],
            u32::from_le_bytes(row[44..48].try_into().unwrap()),
        )
    });
    write_directory(out, "areas", area_rows.as_flattened(), AREA_ROW_BYTES)?;

    let stats = BuildStats {
        records: order.len(),
        terms: terms.len(),
        postings: total,
        cells: cells.len(),
        postings_bytes,
        records_bytes,
        dict_bytes,
        fuzzy_rows,
        locality_rows: locality_rows.len(),
        area_rows: area_rows.len(),
    };
    let meta = serde_json::json!({
        "schema": "geocoder-proto-index-v1",
        "fuzzy_rows": stats.fuzzy_rows,
        "fuzzy_row_bytes": FUZZY_WIDE_ROW_BYTES,
        "prefix_continuations": true,
        "locality_rows": stats.locality_rows,
        "area_rows": stats.area_rows,
        "records": stats.records,
        "terms": stats.terms,
        "postings": stats.postings,
        "cells": stats.cells,
        "postings_bytes": stats.postings_bytes,
        "records_bytes": stats.records_bytes,
        "dict_bytes": stats.dict_bytes,
        "dict_total_bytes": dict_bytes,
        "entry_bytes": ENTRY_BYTES,
        "chunk_entries": CHUNK_ENTRIES,
    });
    io(
        std::fs::write(out.join("meta.json"), format!("{meta:#}\n")),
        "write meta",
    )?;
    Ok(stats)
}

const AREA_NAME_SUFFIXES: [&[&str]; 5] = [
    &["charter", "township"],
    &["township"],
    &["town"],
    &["village"],
    &["borough"],
];

/// Area rows for one division: a row per distinct name, and per name with a
/// generic word removed.
fn area_rows_of(
    fields: &[&str; ROW_FIELDS],
    doc: u32,
    lat: f64,
    lon: f64,
    rows: &mut Vec<[u8; AREA_ROW_BYTES]>,
) {
    let prominence: u8 = fields[7].parse().unwrap_or(0);
    let mut kind = match fields[3] {
        "region" => AREA_REGION,
        "country" | "dependency" => AREA_COUNTRY,
        _ => 0,
    };
    let corners: Vec<f32> = fields[FIELD_EXTRA]
        .split(',')
        .filter_map(|value| value.parse().ok())
        .collect();
    let extent = <[f32; 4]>::try_from(corners).ok();
    if extent.is_some() {
        kind |= AREA_HAS_EXTENT;
    }
    let mut base = [0u8; AREA_ROW_BYTES];
    base[10..12].copy_from_slice(
        &fields[5]
            .split_once('-')
            .map_or(0, |(_, suffix)| region_code_hash(suffix))
            .to_le_bytes(),
    );
    base[12] = if fields[6].is_empty() {
        0
    } else {
        country_code_hash(fields[6])
    };
    base[13] = prominence;
    let short = u32::from_str_radix(fields[0].get(..SHORT_ID_CHARS).unwrap_or(""), 16).unwrap_or(0);
    base[16..20].copy_from_slice(&short.to_le_bytes());
    base[20..24].copy_from_slice(&(lat as f32).to_le_bytes());
    base[24..28].copy_from_slice(&(lon as f32).to_le_bytes());
    for (slot, corner) in extent.unwrap_or_default().iter().enumerate() {
        base[28 + slot * 4..32 + slot * 4].copy_from_slice(&corner.to_le_bytes());
    }
    base[44..48].copy_from_slice(&doc.to_le_bytes());
    let mut seen: Vec<u64> = Vec::new();
    let mut push = |tokens: &[String], loose: bool, rows: &mut Vec<[u8; AREA_ROW_BYTES]>| {
        if tokens.is_empty() {
            return;
        }
        let key = locality_key(tokens);
        if seen.contains(&key) {
            return;
        }
        seen.push(key);
        let mut row = base;
        row[..8].copy_from_slice(&key.to_le_bytes());
        // A loose name ranks below every division really called that.
        row[8] = if loose {
            255 - prominence / 2
        } else {
            255 - prominence
        };
        row[9] = kind | if loose { AREA_LOOSE_NAME } else { 0 };
        rows.push(row);
    };
    let names: Vec<Vec<String>> = names_of(fields).map(tokenize_query).collect();
    for tokens in &names {
        push(tokens, false, rows);
    }
    for tokens in &names {
        let words: Vec<&str> = tokens.iter().map(String::as_str).collect();
        for prefix in AREA_NAME_PREFIXES {
            if words.len() > prefix.len() && words.starts_with(prefix) {
                push(&tokens[prefix.len()..], true, rows);
            }
        }
        for suffix in AREA_NAME_SUFFIXES {
            if words.len() > suffix.len() && words.ends_with(suffix) {
                push(&tokens[..tokens.len() - suffix.len()], true, rows);
                break;
            }
        }
    }
}

/// Write `<name>.bin` (the rows) and `<name>.idx` (the first 8-byte key of
/// every page of `DIRECTORY_PAGE_ROWS` rows).
fn write_directory(out: &Path, name: &str, rows: &[u8], row_bytes: usize) -> Result<(), String> {
    io(
        std::fs::write(out.join(format!("{name}.bin")), rows),
        "write directory",
    )?;
    let mut index = Vec::new();
    for page in rows.chunks(DIRECTORY_PAGE_ROWS * row_bytes) {
        index.extend_from_slice(&page[..8]);
    }
    io(
        std::fs::write(out.join(format!("{name}.idx")), index),
        "write directory index",
    )
}
