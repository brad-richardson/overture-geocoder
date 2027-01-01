//! Build the prototype index from the projected rows.
//!
//! The build works from disk so that the world fits a small machine: what
//! is known per record goes to work files in record order as it is found,
//! the posting entries are written as sorted runs and merged, and every
//! finished output goes straight to the staging place and is not read
//! again. In memory stay the dictionary, the area rows and one run.

use std::collections::{BinaryHeap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use memmap2::Mmap;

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

const META_BYTES: usize = 26;

impl DocMeta {
    fn encode(&self) -> [u8; META_BYTES] {
        let mut out = [0u8; META_BYTES];
        out[0..8].copy_from_slice(&self.name_sig.to_le_bytes());
        out[8..12].copy_from_slice(&self.prefix_sig.to_le_bytes());
        out[12..14].copy_from_slice(&self.locality.to_le_bytes());
        out[14..18].copy_from_slice(&self.lat_q.to_le_bytes());
        out[18..22].copy_from_slice(&self.lon_q.to_le_bytes());
        out[22] = self.prominence;
        out[23] = self.signals;
        out[24] = self.name_tokens;
        out[25] = self.country;
        out
    }

    fn decode(raw: &[u8; META_BYTES]) -> Self {
        Self {
            name_sig: u64::from_le_bytes(raw[0..8].try_into().unwrap()),
            prefix_sig: u32::from_le_bytes(raw[8..12].try_into().unwrap()),
            locality: u16::from_le_bytes(raw[12..14].try_into().unwrap()),
            lat_q: u32::from_le_bytes(raw[14..18].try_into().unwrap()),
            lon_q: u32::from_le_bytes(raw[18..22].try_into().unwrap()),
            prominence: raw[22],
            signals: raw[23],
            name_tokens: raw[24],
            country: raw[25],
        }
    }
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
    /// The most bytes the work files held at one time.
    pub work_peak_bytes: u64,
}

fn io<T>(result: std::io::Result<T>, what: &str) -> Result<T, String> {
    result.map_err(|error| format!("{what}: {error}"))
}

/// Where finished index files go. Each is written once, front to back, and
/// never read again by the build, so a place that only takes a stream (an
/// object store's multipart upload) can stand behind this.
pub trait Staging {
    fn create(&self, name: &str) -> Result<Box<dyn Write>, String>;
}

/// Staging in a local folder: the index directory itself.
pub struct LocalFolder(pub PathBuf);

impl Staging for LocalFolder {
    fn create(&self, name: &str) -> Result<Box<dyn Write>, String> {
        let file = io(File::create(self.0.join(name)), "create output")?;
        Ok(Box::new(BufWriter::with_capacity(1 << 20, file)))
    }
}

/// Staging in an object store. Not written: the build has no storage keys
/// and uploads nothing. It is here to show where that would go.
pub struct ObjectStore;

impl Staging for ObjectStore {
    fn create(&self, _name: &str) -> Result<Box<dyn Write>, String> {
        Err("staging to an object store is not implemented".into())
    }
}

pub struct BuildOptions {
    /// Folder for the build's work files; removed when the build ends.
    pub work: PathBuf,
    /// Posting entries per sorted run (32 bytes each in memory).
    pub run_entries: usize,
    /// Delete the input rows once the records are written. They are not
    /// read after that, and they are the largest file on the disk.
    pub drop_input: bool,
    /// Trial codec. Keep raw TSV output by default.
    pub snappy_records: bool,
    /// Submit-only postings with a separately built prefix directory.
    pub split_search: bool,
}

impl BuildOptions {
    pub fn for_output(out: &Path) -> Self {
        Self {
            work: out.join("build-work"),
            run_entries: 32 << 20,
            drop_input: false,
            snappy_records: false,
            split_search: false,
        }
    }
}

/// The work files of one build, and the most they held at once.
struct Work {
    dir: PathBuf,
    peak: u64,
}

impl Work {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn write(&self, name: &str) -> Result<BufWriter<File>, String> {
        let file = io(File::create(self.path(name)), "create work file")?;
        Ok(BufWriter::with_capacity(1 << 20, file))
    }

    fn read(&self, name: &str) -> Result<BufReader<File>, String> {
        let file = io(File::open(self.path(name)), "open work file")?;
        Ok(BufReader::with_capacity(1 << 20, file))
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.measure();
        io(std::fs::remove_file(self.path(name)), "remove work file")
    }

    /// Bytes in the work folder now; remembers the most seen.
    fn measure(&mut self) -> u64 {
        let now: u64 = std::fs::read_dir(&self.dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok()?.metadata().ok())
                    .map(|meta| meta.len())
                    .sum()
            })
            .unwrap_or(0);
        self.peak = self.peak.max(now);
        now
    }
}

fn put(out: &mut impl Write, bytes: &[u8]) -> Result<(), String> {
    io(out.write_all(bytes), "write")
}

/// Reads exactly `N` bytes; `None` at a clean end of the file.
fn take<const N: usize>(from: &mut impl Read) -> Result<Option<[u8; N]>, String> {
    let mut raw = [0u8; N];
    match from.read_exact(&mut raw) {
        Ok(()) => Ok(Some(raw)),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(error) => Err(format!("read work file: {error}")),
    }
}

fn need<const N: usize>(from: &mut impl Read, what: &str) -> Result<[u8; N], String> {
    take(from)?.ok_or_else(|| format!("work file ended early: {what}"))
}

fn take_u32(from: &mut impl Read, what: &str) -> Result<u32, String> {
    Ok(u32::from_le_bytes(need::<4>(from, what)?))
}

const RUN_ROW_BYTES: usize = 4 + ENTRY_BYTES;

// A sorted run can be a GiB. Release its disk space as postings are
// written, without changing the ordering or needing a sparse filesystem.
// Only the next piece of each run is open during the merge.
const PIECE_ROWS: usize = (32 << 20) / RUN_ROW_BYTES;

struct Run {
    pieces: std::vec::IntoIter<(PathBuf, usize)>,
    current: Option<(PathBuf, BufReader<File>, usize)>,
    next: Option<(u32, [u8; ENTRY_BYTES])>,
}

impl Run {
    fn advance(&mut self) -> Result<(), String> {
        if matches!(self.current, Some((_, _, 0))) {
            let (path, file, _) = self.current.take().unwrap();
            drop(file);
            io(
                std::fs::remove_file(path),
                "remove consumed posting run piece",
            )?;
        }
        if self.current.is_none() {
            let Some((path, count)) = self.pieces.next() else {
                self.next = None;
                return Ok(());
            };
            let file = io(File::open(&path), "open posting run piece")?;
            self.current = Some((path, BufReader::with_capacity(1 << 20, file), count));
        }
        let (_, file, remaining) = self.current.as_mut().unwrap();
        let raw = need::<RUN_ROW_BYTES>(file, "posting run piece")?;
        *remaining -= 1;
        self.next = Some((
            u32::from_le_bytes(raw[..4].try_into().unwrap()),
            raw[4..].try_into().unwrap(),
        ));
        Ok(())
    }
}

/// (deletion key, list length, list offset, dictionary block, signature).
type FuzzyRow = (u64, u32, u64, u32, u64);

fn fuzzy_bytes(row: &FuzzyRow) -> [u8; FUZZY_WIDE_ROW_BYTES] {
    let mut out = [0u8; FUZZY_WIDE_ROW_BYTES];
    out[0..8].copy_from_slice(&row.0.to_le_bytes());
    out[8..12].copy_from_slice(&row.1.to_le_bytes());
    out[12..20].copy_from_slice(&row.2.to_le_bytes());
    out[20..24].copy_from_slice(&row.3.to_le_bytes());
    out[24..32].copy_from_slice(&row.4.to_le_bytes());
    out
}

fn fuzzy_row(raw: &[u8; FUZZY_WIDE_ROW_BYTES]) -> FuzzyRow {
    (
        u64::from_le_bytes(raw[0..8].try_into().unwrap()),
        u32::from_le_bytes(raw[8..12].try_into().unwrap()),
        u64::from_le_bytes(raw[12..20].try_into().unwrap()),
        u32::from_le_bytes(raw[20..24].try_into().unwrap()),
        u64::from_le_bytes(raw[24..32].try_into().unwrap()),
    )
}

/// Sorts the typo rows gathered so far and writes them as one run.
fn write_fuzzy_run(
    work: &mut Work,
    runs: &mut Vec<String>,
    buffer: &mut Vec<FuzzyRow>,
) -> Result<(), String> {
    if buffer.is_empty() {
        return Ok(());
    }
    buffer.sort_unstable();
    let name = format!("fuzzy-run-{:05}", runs.len());
    let mut out = work.write(&name)?;
    for row in buffer.iter() {
        put(&mut out, &fuzzy_bytes(row))?;
    }
    io(out.flush(), "flush fuzzy run")?;
    runs.push(name);
    buffer.clear();
    work.measure();
    Ok(())
}

/// Sorts one run by term (records stay in order within a term) and writes it.
fn write_run(
    work: &mut Work,
    runs: &mut Vec<Run>,
    buffer: &mut Vec<(u32, [u8; ENTRY_BYTES])>,
    piece_rows: usize,
) -> Result<(), String> {
    if buffer.is_empty() {
        return Ok(());
    }
    buffer.sort_by_key(|(rank, _)| *rank);
    let mut pieces = Vec::new();
    for (piece, rows) in buffer.chunks(piece_rows).enumerate() {
        let name = format!("run-{:05}-{piece:05}", runs.len());
        let mut out = work.write(&name)?;
        for (rank, entry) in rows {
            put(&mut out, &rank.to_le_bytes())?;
            put(&mut out, entry)?;
        }
        io(out.flush(), "flush posting run piece")?;
        pieces.push((work.path(&name), rows.len()));
    }
    runs.push(Run {
        pieces: pieces.into_iter(),
        current: None,
        next: None,
    });
    buffer.clear();
    work.measure();
    Ok(())
}

pub fn build(tsv: &Path, out: &Path, log: &mut dyn FnMut(&str)) -> Result<BuildStats, String> {
    io(std::fs::create_dir_all(out), "create output directory")?;
    build_with(
        tsv,
        &LocalFolder(out.to_path_buf()),
        &BuildOptions::for_output(out),
        log,
    )
}

pub fn build_with(
    tsv: &Path,
    staging: &dyn Staging,
    options: &BuildOptions,
    log: &mut dyn FnMut(&str),
) -> Result<BuildStats, String> {
    io(std::fs::create_dir_all(&options.work), "create work folder")?;
    let mut work = Work {
        dir: options.work.clone(),
        peak: 0,
    };
    let file = io(File::open(tsv), "open input")?;
    // Safety: the input is not modified while the build runs.
    let data = unsafe { io(Mmap::map(&file), "map input")? };

    // Pass 1: locate every row and order rows along the Z-curve. The order
    // then goes to a work file: pass 2 only walks it.
    let records_total = {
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
        // Rows at one point of the curve stand in the order of their own
        // bytes (the id comes first), not in the order the input happens to
        // have them: the stages before this one write their rows in no
        // fixed order (docs/plans/2026-12-24-v2-tie-rules.md).
        let line = |offset: u64| {
            let begin = offset as usize;
            let end = data[begin..]
                .iter()
                .position(|byte| *byte == b'\n')
                .map_or(data.len(), |length| begin + length);
            &data[begin..end]
        };
        let mut at = 0usize;
        while at < order.len() {
            let mut end = at + 1;
            while end < order.len() && order[end].0 == order[at].0 {
                end += 1;
            }
            if end - at > 1 {
                order[at..end].sort_unstable_by(|left, right| line(left.1).cmp(line(right.1)));
            }
            at = end;
        }
        if order.len() > u32::MAX as usize {
            return Err("more records than a 32-bit record number can address".into());
        }
        let mut spill = work.write("order")?;
        for (code, offset) in &order {
            put(&mut spill, &code.to_le_bytes())?;
            put(&mut spill, &offset.to_le_bytes())?;
        }
        io(spill.flush(), "flush order")?;
        log(&format!(
            "{} rows located and ordered ({} skipped)",
            order.len(),
            skipped
        ));
        order.len()
    };

    // Pass 2: number records in Z-order; write record blocks; collect each
    // record's terms and the per-record fields every posting entry repeats.
    // What pass 3 walks in record order goes to work files.
    let mut term_ids: HashMap<u64, u32> = HashMap::new();
    let mut terms: Vec<Box<str>> = Vec::new();
    let mut df: Vec<u32> = Vec::new();
    let mut order = work.read("order")?;
    let mut metas = work.write("metas")?;
    // Per record: how many terms, then the term ids.
    let mut doc_counts = work.write("doc-counts")?;
    let mut doc_terms = work.write("doc-terms")?;
    let mut own_total = 0usize;
    let mut pair_candidates = work.write("pair-candidates")?;
    // For records with alternate names: per term, the signatures of only the
    // names that contain it, in the record's term order. A city named in 80
    // languages would otherwise carry a signature that matches any query.
    let mut overrides = work.write("overrides")?;
    // For a record that is not a division but has other names: per term,
    // the word count of the shortest name that holds it, so that "Tokyo
    // Tower" counts as the whole of a name of 東京タワー. One bit per record
    // says whether it has such entries.
    let mut alternate_lengths = work.write("alternate-lengths")?;
    let mut has_alternates: Vec<u8> = Vec::new();
    let mut cells: Vec<(u32, u32)> = Vec::new();
    // locality key -> coarse cell -> (records, sum of lat, sum of lon)
    let mut localities: HashMap<u64, HashMap<u32, (u32, f64, f64)>> = HashMap::new();
    // One row per distinct name of every division, AREA_ROW_BYTES each.
    let mut area_rows: Vec<[u8; AREA_ROW_BYTES]> = Vec::new();
    let mut records = staging.create("records.bin")?;
    let mut record_offsets: Vec<u64> = Vec::with_capacity(records_total / RECORD_BLOCK + 2);
    let mut records_bytes = 0u64;
    let mut block = Vec::new();

    for doc in 0..records_total {
        let raw = need::<16>(&mut order, "order")?;
        let code = u64::from_le_bytes(raw[..8].try_into().unwrap());
        let begin = u64::from_le_bytes(raw[8..].try_into().unwrap()) as usize;
        let end = data[begin..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(data.len(), |length| begin + length);
        let line = std::str::from_utf8(&data[begin..end]).map_err(|_| "row is not UTF-8")?;
        let mut fields = split_row(line).ok_or("row lost its shape between passes")?;
        // proto-numbers can carry a block extent through stamping and joining
        // in the otherwise unused address signal column. Strip it from results.
        let mut extent = u32::MAX;
        let clean;
        let line = if fields[FIELD_KIND] == "address" && fields[10].starts_with("b:") {
            let (bounds, alias) = fields[10][2..]
                .split_once(':')
                .unwrap_or((&fields[10][2..], "0"));
            extent = u32::from_str_radix(bounds, 16).map_err(|_| "invalid address extent")?;
            fields[10] = alias;
            clean = fields.join("\t");
            &clean
        } else {
            line
        };

        if doc % RECORD_BLOCK == 0 {
            record_offsets.push(records_bytes);
        }
        block.extend_from_slice(line.as_bytes());
        block.push(b'\n');
        if (doc + 1).is_multiple_of(RECORD_BLOCK) || doc + 1 == records_total {
            records_bytes +=
                crate::records::write_block(&mut records, &block, options.snappy_records)?;
            block.clear();
        }

        let cell = cell_of_morton(code);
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
                if !options.split_search && !from_brand && !is_gram(token) && !postcode_row {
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
        put(&mut doc_counts, &(seen.len() as u32).to_le_bytes())?;
        for (id, from_brand) in &seen {
            // The brand-only bit rides in the top bit of the stored term id.
            let stored = id | if *from_brand { 1 << 31 } else { 0 };
            put(&mut doc_terms, &stored.to_le_bytes())?;
        }
        own_total += seen.len();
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
                put(&mut overrides, &entry.0.to_le_bytes())?;
                put(&mut overrides, &entry.1.to_le_bytes())?;
                put(&mut overrides, &[entry.2])?;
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
                put(&mut alternate_lengths, &[shortest.unwrap_or(primary)])?;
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
                    put(&mut pair_candidates, &(doc as u32).to_le_bytes())?;
                    put(&mut pair_candidates, &left.to_le_bytes())?;
                    put(&mut pair_candidates, &right.to_le_bytes())?;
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
        let postal_tokens = postal_city(&fields)
            .map(tokenize_query)
            .filter(|tokens| !tokens.is_empty() && *tokens != locality_tokens);
        for tokens in std::iter::once(&locality_tokens)
            .chain(postal_tokens.iter())
            .filter(|t| !t.is_empty())
        {
            let shift = COORD_BITS - LOCALITY_CLUSTER_BITS;
            let coarse = (lon_q >> shift) << LOCALITY_CLUSTER_BITS | (lat_q >> shift);
            let cluster = localities
                .entry(locality_key(tokens))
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
        if options.split_search && kind_flag == FLAG_ADDRESS {
            prefix_sig = extent;
        }
        let meta = DocMeta {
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
            country: if options.split_search && kind_flag == FLAG_ADDRESS {
                postal_tokens
                    .as_ref()
                    .map_or(0, |tokens| postal_tag(locality_hash(tokens)))
            } else if fields[6].is_empty() {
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
        };
        put(&mut metas, &meta.encode())?;
        if (doc + 1) % 10_000_000 == 0 {
            work.measure();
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
    for spill in [
        &mut metas,
        &mut doc_counts,
        &mut doc_terms,
        &mut pair_candidates,
        &mut overrides,
        &mut alternate_lengths,
    ] {
        io(spill.flush(), "flush work file")?;
    }
    drop((
        metas,
        doc_counts,
        doc_terms,
        pair_candidates,
        overrides,
        alternate_lengths,
    ));
    drop(order);
    work.remove("order")?;
    // The rows are not read again.
    drop(data);
    drop(file);
    if options.drop_input {
        io(std::fs::remove_file(tsv), "remove input")?;
        log("input rows removed");
    }

    // Pair lists, only where both words are common. In record order.
    let mut pair_total = 0usize;
    {
        let mut candidates = work.read("pair-candidates")?;
        let mut pair_postings = work.write("pair-postings")?;
        // The pair ids already written for the record being read.
        let mut current: (u32, Vec<u32>) = (u32::MAX, Vec::new());
        while let Some(raw) = take::<12>(&mut candidates)? {
            let doc = u32::from_le_bytes(raw[0..4].try_into().unwrap());
            let left = u32::from_le_bytes(raw[4..8].try_into().unwrap());
            let right = u32::from_le_bytes(raw[8..12].try_into().unwrap());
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
            if current.0 != doc {
                current = (doc, Vec::new());
            }
            // The same pair twice in one name is one posting.
            if !current.1.contains(&id) {
                current.1.push(id);
                put(&mut pair_postings, &doc.to_le_bytes())?;
                put(&mut pair_postings, &id.to_le_bytes())?;
                df[id as usize] += 1;
                pair_total += 1;
            }
        }
        io(pair_postings.flush(), "flush pair postings")?;
    }
    work.remove("pair-candidates")?;
    drop(term_ids);
    if terms.len() >= (1 << 31) {
        return Err("too many terms for the prototype's 31-bit term ids".into());
    }
    let total = own_total + pair_total;
    log(&format!(
        "{} records, {} terms, {} postings ({} in word-pair lists)",
        records_total,
        terms.len(),
        total,
        pair_total
    ));

    // Sorted term order decides where each list lives in postings.bin.
    let mut sorted: Vec<u32> = (0..terms.len() as u32).collect();
    sorted.sort_unstable_by(|left, right| terms[*left as usize].cmp(&terms[*right as usize]));
    let mut rank: Vec<u32> = vec![0; terms.len()];
    for (ordinal, id) in sorted.iter().enumerate() {
        rank[*id as usize] = ordinal as u32;
    }

    // Pass 3: every record's entries, in runs sorted by term. Within a term
    // a run keeps record order, and a later run holds later records.
    let mut runs = Vec::new();
    {
        let mut metas = work.read("metas")?;
        let mut doc_counts = work.read("doc-counts")?;
        let mut doc_terms = work.read("doc-terms")?;
        let mut pair_postings = work.read("pair-postings")?;
        let mut overrides = work.read("overrides")?;
        let mut alternate_lengths = work.read("alternate-lengths")?;
        let mut next_pair = take::<8>(&mut pair_postings)?;
        let mut buffer: Vec<(u32, [u8; ENTRY_BYTES])> =
            Vec::with_capacity(options.run_entries.min(total) + 64);
        let mut own_ids: Vec<u32> = Vec::new();
        let mut pair_ids: Vec<u32> = Vec::new();
        let mut lengths: Vec<u8> = Vec::new();
        for doc in 0..records_total {
            let meta = DocMeta::decode(&need::<META_BYTES>(&mut metas, "metas")?);
            let own_count = take_u32(&mut doc_counts, "doc counts")? as usize;
            own_ids.clear();
            for _ in 0..own_count {
                own_ids.push(take_u32(&mut doc_terms, "doc terms")?);
            }
            pair_ids.clear();
            while let Some(raw) = next_pair {
                if u32::from_le_bytes(raw[..4].try_into().unwrap()) != doc as u32 {
                    break;
                }
                pair_ids.push(u32::from_le_bytes(raw[4..].try_into().unwrap()));
                next_pair = take::<8>(&mut pair_postings)?;
            }
            // How each of the record's name words goes on after its third
            // letter, by three-letter prefix: what its prefix-list entries carry.
            let mut continuations: Vec<(&str, u32)> = Vec::new();
            for stored in own_ids.iter().filter(|_| !options.split_search) {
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
            lengths.clear();
            if has_alternates[doc / 8] >> (doc % 8) & 1 == 1 {
                lengths.resize(own_count, 0);
                io(
                    alternate_lengths.read_exact(&mut lengths),
                    "read alternate lengths",
                )?;
            }
            for (position, stored) in own_ids.iter().chain(pair_ids.iter()).copied().enumerate() {
                let id = (stored & 0x7fff_ffff) as usize;
                let brand_only = stored >> 31 == 1;
                let mut meta = meta;
                if meta.name_tokens & FLAG_DIVISION != 0 && position < own_count {
                    let raw = need::<13>(&mut overrides, "overrides")?;
                    meta.name_sig = u64::from_le_bytes(raw[0..8].try_into().unwrap());
                    meta.prefix_sig = u32::from_le_bytes(raw[8..12].try_into().unwrap());
                    meta.name_tokens = raw[12] | FLAG_DIVISION;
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
                                        .position(|own| {
                                            &*terms[(own & 0x7fff_ffff) as usize] == word
                                        })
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
                let mut encoded = [0u8; ENTRY_BYTES];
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
                .encode(&mut encoded);
                buffer.push((rank[id], encoded));
            }
            if buffer.len() >= options.run_entries {
                write_run(&mut work, &mut runs, &mut buffer, PIECE_ROWS)?;
            }
        }
        write_run(&mut work, &mut runs, &mut buffer, PIECE_ROWS)?;
    }
    drop(rank);
    drop(has_alternates);
    for name in [
        "metas",
        "doc-counts",
        "doc-terms",
        "pair-postings",
        "overrides",
        "alternate-lengths",
    ] {
        work.remove(name)?;
    }
    log(&format!("posting lists in {} sorted runs", runs.len()));

    // Merge the runs: write postings (top list, skip table, entries) and the
    // dictionary, term by term.
    let mut postings = staging.create("postings.bin")?;
    let mut dict = staging.create("terms.dict")?;
    let mut dict_index = staging.create("terms.idx")?;
    let mut postings_bytes = 0u64;
    let mut dict_bytes = 0u64;
    // (deletion key, list length, list offset) for every real word term.
    // Then the term's dictionary block and its name signature. They are
    // wanted in key order, so they too go to sorted runs.
    let mut fuzzy_buffer: Vec<FuzzyRow> = Vec::new();
    let mut fuzzy_runs: Vec<String> = Vec::new();
    let mut fuzzy_rows = 0usize;
    let mut merging = runs;
    // The smallest (term, run) first: a later run holds later records.
    let mut heap: BinaryHeap<std::cmp::Reverse<(u32, usize)>> = BinaryHeap::new();
    for (at, run) in merging.iter_mut().enumerate() {
        run.advance()?;
        if let Some((first, _)) = run.next {
            heap.push(std::cmp::Reverse((first, at)));
        }
    }
    let mut list: Vec<u8> = Vec::new();
    for (ordinal, id) in sorted.iter().enumerate() {
        let term = &terms[*id as usize];
        let count = df[*id as usize] as usize;
        list.clear();
        while let Some(std::cmp::Reverse((next, at))) = heap.peek().copied() {
            if next as usize != ordinal {
                break;
            }
            heap.pop();
            let run = &mut merging[at];
            while let Some((this, entry)) = run.next {
                if this as usize != ordinal {
                    break;
                }
                list.extend_from_slice(&entry);
                run.advance()?;
            }
            if let Some((following, _)) = run.next {
                heap.push(std::cmp::Reverse((following, at)));
            }
        }
        if list.len() != count * ENTRY_BYTES {
            return Err(format!(
                "term {ordinal} has {} entries in the runs, {count} counted",
                list.len() / ENTRY_BYTES
            ));
        }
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
        io(postings.write_all(&list), "write entries")?;
        postings_bytes += layout.total_bytes();
        if is_word_term(term) && (4..=24).contains(&term.chars().count()) {
            let mut block = (ordinal / DICT_BLOCK_TERMS) as u32;
            if options.split_search {
                if block > FUZZY_BLOCK_MASK {
                    return Err("too many dictionary blocks for split search".into());
                }
                let layers = list.chunks_exact(ENTRY_BYTES).fold(0u8, |mask, row| {
                    mask | crate::filters::posting_layers(Entry::decode(row).flags)
                });
                block |= u32::from(layers) << 24;
            }
            for key in deletion_keys(term) {
                fuzzy_buffer.push((
                    key,
                    count as u32,
                    layout.offset,
                    block,
                    signature_bits(term),
                ));
                fuzzy_rows += 1;
            }
            if fuzzy_buffer.len() >= options.run_entries {
                write_fuzzy_run(&mut work, &mut fuzzy_runs, &mut fuzzy_buffer)?;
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
    if !heap.is_empty() {
        return Err("the runs hold entries for terms the dictionary does not have".into());
    }
    io(postings.flush(), "flush postings")?;
    io(dict.flush(), "flush dictionary")?;
    io(dict_index.flush(), "flush index")?;
    write_fuzzy_run(&mut work, &mut fuzzy_runs, &mut fuzzy_buffer)?;
    drop((postings, dict, dict_index, fuzzy_buffer, merging, list));
    work.measure();
    let terms_total = terms.len();
    drop((terms, sorted, df));

    let mut cell_file = staging.create("cells.idx")?;
    for (cell, first_doc) in &cells {
        io(cell_file.write_all(&cell.to_le_bytes()), "write cells")?;
        io(cell_file.write_all(&first_doc.to_le_bytes()), "write cells")?;
    }
    io(cell_file.flush(), "flush cells")?;
    let mut offsets_file = staging.create("records.idx")?;
    for offset in &record_offsets {
        io(
            offsets_file.write_all(&offset.to_le_bytes()),
            "write record index",
        )?;
    }
    io(offsets_file.flush(), "flush record index")?;
    drop((cell_file, offsets_file));
    log(&format!(
        "postings and dictionary written; {fuzzy_rows} fuzzy rows to sort"
    ));

    // Directories: sorted fixed-width rows plus a sparse index of each page's
    // first key, so a lookup is one page read.
    {
        let mut merging: Vec<BufReader<File>> = Vec::with_capacity(fuzzy_runs.len());
        let mut heap: BinaryHeap<std::cmp::Reverse<(FuzzyRow, usize)>> = BinaryHeap::new();
        for (at, name) in fuzzy_runs.iter().enumerate() {
            let mut run = work.read(name)?;
            if let Some(raw) = take::<FUZZY_WIDE_ROW_BYTES>(&mut run)? {
                heap.push(std::cmp::Reverse((fuzzy_row(&raw), at)));
            }
            merging.push(run);
        }
        let mut directory = Directory::create(staging, "fuzzy", FUZZY_WIDE_ROW_BYTES)?;
        while let Some(std::cmp::Reverse((row, at))) = heap.pop() {
            directory.row(&fuzzy_bytes(&row))?;
            if let Some(raw) = take::<FUZZY_WIDE_ROW_BYTES>(&mut merging[at])? {
                heap.push(std::cmp::Reverse((fuzzy_row(&raw), at)));
            }
        }
        directory.finish()?;
        drop(merging);
        work.measure();
        for name in &fuzzy_runs {
            io(std::fs::remove_file(work.path(name)), "remove fuzzy run")?;
        }
    }

    let mut locality_rows: Vec<(u64, u32, u32, u32)> = Vec::new();
    for (key, clusters) in &localities {
        // Largest first; of two clusters of one size the one with the
        // smaller cell, so that two builds of the same rows agree.
        let mut ranked: Vec<(&u32, &(u32, f64, f64))> = clusters.iter().collect();
        ranked.sort_unstable_by_key(|(cell, cluster)| (std::cmp::Reverse(cluster.0), **cell));
        for (_, (count, lat_sum, lon_sum)) in ranked.into_iter().take(LOCALITY_CLUSTERS) {
            let (lat, lon) = (lat_sum / f64::from(*count), lon_sum / f64::from(*count));
            locality_rows.push((*key, u32::MAX - count, quantize_lat(lat), quantize_lon(lon)));
        }
    }
    // Sorted by key, then largest cluster first (the count is stored inverted
    // for the sort and restored on write).
    locality_rows.sort_unstable();
    let mut directory = Directory::create(staging, "locality", LOCALITY_ROW_BYTES)?;
    for (key, inverted, lat_q, lon_q) in &locality_rows {
        let mut row = [0u8; LOCALITY_ROW_BYTES];
        row[0..8].copy_from_slice(&key.to_le_bytes());
        row[8..12].copy_from_slice(&lat_q.to_le_bytes());
        row[12..16].copy_from_slice(&lon_q.to_le_bytes());
        row[16..20].copy_from_slice(&(u32::MAX - inverted).to_le_bytes());
        directory.row(&row)?;
    }
    directory.finish()?;

    // By name hash, then best-known first.
    area_rows.sort_unstable_by_key(|row| {
        (
            u64::from_le_bytes(row[..8].try_into().unwrap()),
            row[8],
            u32::from_le_bytes(row[44..48].try_into().unwrap()),
        )
    });
    let mut directory = Directory::create(staging, "areas", AREA_ROW_BYTES)?;
    for row in &area_rows {
        directory.row(row)?;
    }
    directory.finish()?;

    work.measure();
    // Only an empty work folder is removed; anything left is a fault to see.
    let _ = std::fs::remove_dir(&work.dir);
    let stats = BuildStats {
        records: records_total,
        terms: terms_total,
        postings: total,
        cells: cells.len(),
        postings_bytes,
        records_bytes,
        dict_bytes,
        fuzzy_rows,
        locality_rows: locality_rows.len(),
        area_rows: area_rows.len(),
        work_peak_bytes: work.peak,
    };
    let mut meta = serde_json::json!({
        "schema": if options.split_search { SPLIT_SCHEMA } else { "geocoder-proto-index-v1" },
        "fuzzy_rows": stats.fuzzy_rows,
        "fuzzy_row_bytes": FUZZY_WIDE_ROW_BYTES,
        "prefix_continuations": !options.split_search,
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
    // Separate processes derive names and tables before final compaction.
    if options.split_search {
        meta["postal_aliases"] = serde_json::json!(POSTAL_ALIASES);
    }
    if crate::text::one_form() {
        meta["forms"] = serde_json::json!(2);
        meta["numbers"] = serde_json::json!(2);
    }
    if options.snappy_records {
        meta["records_codec"] = serde_json::json!(crate::records::CODEC);
    }
    let mut meta_file = staging.create("meta.json")?;
    put(&mut meta_file, format!("{meta:#}\n").as_bytes())?;
    io(meta_file.flush(), "write meta")?;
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

/// Writes `<name>.bin` (the rows) and `<name>.idx` (the first 8-byte key of
/// every page of `DIRECTORY_PAGE_ROWS` rows), a row at a time.
struct Directory {
    rows: Box<dyn Write>,
    index: Box<dyn Write>,
    written: usize,
}

impl Directory {
    fn create(staging: &dyn Staging, name: &str, row_bytes: usize) -> Result<Self, String> {
        debug_assert!(row_bytes >= 8);
        Ok(Self {
            rows: staging.create(&format!("{name}.bin"))?,
            index: staging.create(&format!("{name}.idx"))?,
            written: 0,
        })
    }

    fn row(&mut self, row: &[u8]) -> Result<(), String> {
        if self.written.is_multiple_of(DIRECTORY_PAGE_ROWS) {
            put(&mut self.index, &row[..8])?;
        }
        self.written += 1;
        put(&mut self.rows, row)
    }

    fn finish(mut self) -> Result<(), String> {
        io(self.rows.flush(), "write directory")?;
        io(self.index.flush(), "write directory index")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same rows in another order give the same index, byte for byte:
    /// the stages before the build write their rows in no fixed order.
    #[test]
    fn posting_pieces_are_consumed_in_stable_order_and_freed() {
        let dir = std::env::temp_dir().join(format!("proto-run-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let mut work = Work {
            dir: dir.clone(),
            peak: 0,
        };
        let mut rows = vec![
            (3, [1; ENTRY_BYTES]),
            (1, [2; ENTRY_BYTES]),
            (3, [3; ENTRY_BYTES]),
            (3, [4; ENTRY_BYTES]),
            (2, [5; ENTRY_BYTES]),
        ];
        let mut runs = Vec::new();
        write_run(&mut work, &mut runs, &mut rows, 2).unwrap();
        let mut run = runs.pop().unwrap();
        for (i, expected) in [(1, 2), (2, 5), (3, 1), (3, 3), (3, 4)]
            .into_iter()
            .enumerate()
        {
            run.advance().unwrap();
            assert_eq!(
                run.next.map(|(term, bytes)| (term, bytes[0])),
                Some(expected)
            );
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3 - i / 2);
        }
        run.advance().unwrap();
        assert!(run.next.is_none());
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn the_order_of_the_input_rows_does_not_matter() {
        let mut rows: Vec<String> = Vec::new();
        for at in 0..400 {
            // Five rows at each point, so that most rows tie on the curve.
            let (lat, lon) = (
                52.0 + (at / 5) as f64 * 0.001,
                5.0 + (at / 5) as f64 * 0.0007,
            );
            let kind = ["poi", "street", "building"][at % 3];
            rows.push(format!(
                "{at:08x}-0000-4000-8000-000000000000\tName {}\t\tcafe\tTown\tNL-UT\tNL\t{}\t{lat:.7}\t{lon:.7}\t0\t\t{kind}",
                at % 7,
                100 + at % 50
            ));
        }
        let folder = std::env::temp_dir().join(format!("proto-build-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mut built = Vec::new();
        for (label, step) in [("a", 1usize), ("b", 173)] {
            // 173 has no factor in common with 400: a full reordering.
            let dir = folder.join(label);
            std::fs::create_dir_all(&dir).unwrap();
            let text: String = (0..rows.len())
                .map(|at| format!("{}\n", rows[(at * step) % rows.len()]))
                .collect();
            let tsv = folder.join(format!("{label}.tsv"));
            std::fs::write(&tsv, text).unwrap();
            build(&tsv, &dir, &mut |_| {}).unwrap();
            let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap())
                .filter(|entry| entry.path().is_file())
                .map(|entry| {
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        std::fs::read(entry.path()).unwrap(),
                    )
                })
                .collect();
            files.sort();
            built.push(files);
        }
        assert!(built[0].len() > 5);
        for (left, right) in built[0].iter().zip(&built[1]) {
            assert_eq!(left.0, right.0);
            assert!(left.1 == right.1, "{} differs", left.0);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
