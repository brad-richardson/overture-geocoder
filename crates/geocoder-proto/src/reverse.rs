//! Reverse: the nearest places, streets and addresses to a point.
//!
//! Records are stored in Morton order of their position, so the records near
//! a point are a few short runs of `records.bin`. Two side files say where:
//!
//! * `reverse-blocks.bin`: per record block, the Morton code of its first
//!   record and its byte offset (16 bytes), closed by a last row holding the
//!   file's length. `reverse-blocks.idx` has the code of every
//!   `BLOCK_PAGE_ROWS`th row and is held in memory.
//! * `reverse-points.bin`: every address point in Morton order as latitude,
//!   longitude (1e-7 degrees) and the record number of its street (12
//!   bytes). `reverse-points.idx` has the code of every `POINT_PAGE_ROWS`th
//!   row. A house is not a record: it lives in its street's number block,
//!   and a street's record is one point for the whole street.
//!
//! A query reads the cell the point is in and its eight neighbours, first at
//! a fine level, then coarser, and stops when what it has found is nearer
//! than the edge of the square it has read: nothing outside can be nearer.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::future::join_all;

use crate::format::{
    interleave, morton, quantize_lat, quantize_lon, split_row, COORD_BITS, FIELD_KIND,
};
use crate::numbers::{decode_block_v2, parse_pointer};
use crate::search::Storage;

pub const BLOCKS: &str = "reverse-blocks.bin";
pub const BLOCKS_INDEX: &str = "reverse-blocks.idx";
pub const POINTS: &str = "reverse-points.bin";
pub const POINTS_INDEX: &str = "reverse-points.idx";
const RECORDS: &str = "records.bin";
const NUMBERS: &str = "numbers.bin";
pub const BLOCK_ROW_BYTES: usize = 16;
pub const BLOCK_PAGE_ROWS: usize = 256;
pub const POINT_ROW_BYTES: usize = 12;
pub const POINT_PAGE_ROWS: usize = 1024;
/// Where the level-18 square holds more record blocks than this, the first
/// round is two levels finer (measured: sizing document, section 6).
const DENSE_BLOCKS: usize = 8;
/// The coarsest round (a cell of about 39 km by 20 km at the equator).
const LAST_LEVEL: u32 = 10;
/// The most a round after the first may read: record blocks (about 11 KB
/// each) and pages of address points (12 KB each).
const ROUND_BLOCKS: usize = 128;
const ROUND_PAGES: usize = 64;
/// The radius asked for when none is given, and the largest allowed.
pub const DEFAULT_RADIUS_M: f64 = 1000.0;
pub const MAX_RADIUS_M: f64 = 2000.0;

/// The sparse indexes of the two side files.
pub struct ReverseTables {
    block_pages: Vec<u64>,
    block_rows: usize,
    point_pages: Vec<u64>,
    point_rows: usize,
}

fn words(raw: &[u8]) -> Vec<u64> {
    raw.chunks_exact(8)
        .map(|row| u64::from_le_bytes(row.try_into().unwrap()))
        .collect()
}

impl ReverseTables {
    /// `None` when the index has no reverse files.
    pub async fn load<S: Storage>(storage: &S) -> Result<Option<Self>, String> {
        let Some(blocks) = storage.size(BLOCKS).await? else {
            return Ok(None);
        };
        let points = storage.size(POINTS).await?.unwrap_or(0);
        Ok(Some(Self {
            block_pages: words(&storage.read_all(BLOCKS_INDEX).await?),
            block_rows: blocks as usize / BLOCK_ROW_BYTES,
            point_pages: if points == 0 {
                Vec::new()
            } else {
                words(&storage.read_all(POINTS_INDEX).await?)
            },
            point_rows: points as usize / POINT_ROW_BYTES,
        }))
    }

    pub fn held_bytes(&self) -> usize {
        (self.block_pages.len() + self.point_pages.len()) * 8
    }
}

#[derive(Clone, Copy)]
pub struct Layers {
    pub address: bool,
    pub street: bool,
    pub poi: bool,
    pub building: bool,
}

impl Layers {
    pub const DEFAULT: Self = Self {
        address: true,
        street: true,
        poi: true,
        building: false,
    };

    /// From a comma list; `None` if a name is not a layer.
    pub fn parse(list: &str) -> Option<Self> {
        let mut layers = Self {
            address: false,
            street: false,
            poi: false,
            building: false,
        };
        for name in list
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            match name {
                "address" => layers.address = true,
                "street" => layers.street = true,
                "poi" => layers.poi = true,
                "building" => layers.building = true,
                _ => return None,
            }
        }
        Some(layers)
    }
}

pub struct ReverseQuery {
    pub lat: f64,
    pub lon: f64,
    pub limit: usize,
    pub radius_m: f64,
    pub layers: Layers,
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub category: String,
    pub brand: String,
    pub locality: String,
    pub region: String,
    pub country: String,
    pub postcode: String,
    pub housenumber: String,
    pub street: String,
    pub lat: f64,
    pub lon: f64,
    pub distance_m: f64,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct ReverseStats {
    pub reads: u64,
    pub bytes: u64,
    pub rounds: u8,
    /// Whether the whole radius asked for was searched, or enough of it to
    /// be sure of the answers given.
    pub certain: bool,
    /// How far from the point everything has been read, in metres.
    pub searched_m: f64,
}

pub fn metres(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let scale = ((lat1 + lat2) / 2.0).to_radians().cos();
    111_320.0 * (lat2 - lat1).hypot((lon2 - lon1) * scale)
}

/// The code ranges of the point's cell at `level` and its neighbours, and
/// the distance from the point to the edge of that square.
fn square(lat: f64, lon: f64, level: u32) -> (Vec<(u64, u64)>, f64) {
    let shift = COORD_BITS - level;
    let (x, y) = (
        i64::from(quantize_lon(lon) >> shift),
        i64::from(quantize_lat(lat) >> shift),
    );
    let side = 1i64 << level;
    let mut ranges = Vec::with_capacity(9);
    for dx in -1..=1 {
        for dy in -1..=1 {
            // East and west meet; north and south end.
            let (cx, cy) = ((x + dx).rem_euclid(side), y + dy);
            if (0..side).contains(&cy) {
                let prefix = interleave(cx as u32, cy as u32);
                ranges.push((prefix << (2 * shift), (prefix + 1) << (2 * shift)));
            }
        }
    }
    ranges.sort_unstable();
    ranges.dedup();
    let (width, height) = (360.0 / side as f64, 180.0 / side as f64);
    let west = -180.0 + (x - 1) as f64 * width;
    let east = -180.0 + (x + 2) as f64 * width;
    let scale = lat.to_radians().cos();
    let mut edge = ((lon - west) * scale).min((east - lon) * scale);
    // Nothing lies beyond a pole, so that side sets no bound.
    if y > 0 {
        edge = edge.min(lat - (-90.0 + (y - 1) as f64 * height));
    }
    if y + 1 < side {
        edge = edge.min(-90.0 + (y + 2) as f64 * height - lat);
    }
    let edge = 111_320.0 * edge;
    // A little under the true edge: the distance uses the mean latitude of
    // the two points, the edge the latitude of the query.
    (ranges, (edge * 0.999).max(0.0))
}

/// Pages of a sparse index that can hold rows of `[low, high)`. A page is
/// taken when its first code is below `high` and the next page's first code
/// is not below `low`: equal codes may run over a page's end.
fn pages(sparse: &[u64], low: u64, high: u64) -> std::ops::Range<usize> {
    let first = sparse.partition_point(|code| *code < low).saturating_sub(1);
    let last = sparse.partition_point(|code| *code < high);
    first..last.max(first)
}

struct Reader<'a, S: Storage> {
    storage: &'a S,
    tables: &'a ReverseTables,
    stats: ReverseStats,
    /// Pages of the block file read so far: (code, offset) rows, one more
    /// than the page holds so that every block has its end.
    block_pages: BTreeMap<usize, Vec<(u64, u64)>>,
    blocks_read: BTreeSet<usize>,
    point_pages_read: BTreeSet<usize>,
    candidates: Vec<Candidate>,
}

struct Candidate {
    distance_m: f64,
    lat: f64,
    lon: f64,
    /// A record's line, or the record number of an address point's street.
    what: Source,
}

enum Source {
    Record(String),
    Point(u32),
}

impl<S: Storage> Reader<'_, S> {
    async fn read(&mut self, file: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        self.stats.reads += 1;
        self.stats.bytes += length as u64;
        self.storage.read(file, offset, length).await
    }

    async fn read_many(
        &mut self,
        file: &str,
        wants: &[(u64, usize)],
    ) -> Result<Vec<Vec<u8>>, String> {
        self.stats.reads += wants.len() as u64;
        self.stats.bytes += wants.iter().map(|(_, length)| *length as u64).sum::<u64>();
        let storage = self.storage;
        join_all(
            wants
                .iter()
                .map(|(offset, length)| storage.read(file, *offset, *length)),
        )
        .await
        .into_iter()
        .collect()
    }

    /// Makes sure the block-file pages for these ranges are in hand.
    async fn load_block_pages(&mut self, ranges: &[(u64, u64)]) -> Result<(), String> {
        let mut missing: BTreeSet<usize> = BTreeSet::new();
        for (low, high) in ranges {
            for page in pages(&self.tables.block_pages, *low, *high) {
                if !self.block_pages.contains_key(&page) {
                    missing.insert(page);
                }
            }
        }
        let wants: Vec<(usize, u64, usize)> = missing
            .into_iter()
            .map(|page| {
                let first = page * BLOCK_PAGE_ROWS;
                let rows = (BLOCK_PAGE_ROWS + 1).min(self.tables.block_rows - first);
                (
                    page,
                    (first * BLOCK_ROW_BYTES) as u64,
                    rows * BLOCK_ROW_BYTES,
                )
            })
            .collect();
        let spans: Vec<(u64, usize)> = wants.iter().map(|(_, at, length)| (*at, *length)).collect();
        let raw = self.read_many(BLOCKS, &spans).await?;
        for ((page, _, _), bytes) in wants.iter().zip(raw) {
            let rows = bytes
                .chunks_exact(BLOCK_ROW_BYTES)
                .map(|row| {
                    (
                        u64::from_le_bytes(row[..8].try_into().unwrap()),
                        u64::from_le_bytes(row[8..].try_into().unwrap()),
                    )
                })
                .collect();
            self.block_pages.insert(*page, rows);
        }
        Ok(())
    }

    /// The record blocks that can hold records of these ranges: (block
    /// number, byte offset, byte length). Their pages must be loaded.
    fn blocks_of(&self, ranges: &[(u64, u64)]) -> BTreeMap<usize, (u64, usize)> {
        let mut blocks = BTreeMap::new();
        for (low, high) in ranges {
            for page in pages(&self.tables.block_pages, *low, *high) {
                let Some(rows) = self.block_pages.get(&page) else {
                    continue;
                };
                for (at, pair) in rows.windows(2).enumerate() {
                    let ((code, offset), (next_code, next_offset)) = (pair[0], pair[1]);
                    if code < *high && next_code >= *low {
                        blocks.insert(
                            page * BLOCK_PAGE_ROWS + at,
                            (offset, (next_offset - offset) as usize),
                        );
                    }
                }
            }
        }
        blocks
    }

    /// The reads for the blocks not read yet, touching ones as one request.
    fn plan_blocks(&mut self, blocks: &BTreeMap<usize, (u64, usize)>) -> Vec<(u64, usize)> {
        let mut runs: Vec<(u64, usize)> = Vec::new();
        let mut last: Option<usize> = None;
        for (block, (offset, length)) in blocks {
            if !self.blocks_read.insert(*block) {
                continue;
            }
            match runs.last_mut() {
                Some(run) if last == Some(block - 1) => run.1 += length,
                _ => runs.push((*offset, *length)),
            }
            last = Some(*block);
        }
        runs
    }

    /// Keeps every record of a wanted layer as a candidate.
    fn take_blocks(&mut self, read: &[Vec<u8>], query: &ReverseQuery) {
        for bytes in read {
            for line in String::from_utf8_lossy(bytes).lines() {
                let Some(fields) = split_row(line) else {
                    continue;
                };
                let wanted = match fields[FIELD_KIND] {
                    "poi" | "" => query.layers.poi,
                    "street" => query.layers.street,
                    "building" => query.layers.building,
                    _ => false,
                };
                let (Ok(lat), Ok(lon)) = (fields[8].parse::<f64>(), fields[9].parse::<f64>())
                else {
                    continue;
                };
                if wanted {
                    self.candidates.push(Candidate {
                        distance_m: metres(query.lat, query.lon, lat, lon),
                        lat,
                        lon,
                        what: Source::Record(line.to_string()),
                    });
                }
            }
        }
    }

    /// How many pages of address points for these ranges are not read yet.
    fn point_pages_of(&self, ranges: &[(u64, u64)]) -> usize {
        let mut wanted = BTreeSet::new();
        for (low, high) in ranges {
            for page in pages(&self.tables.point_pages, *low, *high) {
                if !self.point_pages_read.contains(&page) {
                    wanted.insert(page);
                }
            }
        }
        wanted.len()
    }

    /// The reads for the pages of address points of these ranges, once each.
    fn plan_points(&mut self, ranges: &[(u64, u64)]) -> Vec<(u64, usize)> {
        let mut wants: Vec<(u64, usize)> = Vec::new();
        for (low, high) in ranges {
            for page in pages(&self.tables.point_pages, *low, *high) {
                if self.point_pages_read.insert(page) {
                    let first = page * POINT_PAGE_ROWS;
                    let rows = POINT_PAGE_ROWS.min(self.tables.point_rows - first);
                    // In 64 bits: the file is past 4 GiB for the world, and the
                    // Worker's `usize` is 32 bits.
                    wants.push((
                        first as u64 * POINT_ROW_BYTES as u64,
                        rows * POINT_ROW_BYTES,
                    ));
                }
            }
        }
        wants
    }

    fn take_points(&mut self, read: &[Vec<u8>], query: &ReverseQuery) {
        for bytes in read {
            for row in bytes.chunks_exact(POINT_ROW_BYTES) {
                let lat = f64::from(i32::from_le_bytes(row[0..4].try_into().unwrap())) / 1e7;
                let lon = f64::from(i32::from_le_bytes(row[4..8].try_into().unwrap())) / 1e7;
                self.candidates.push(Candidate {
                    distance_m: metres(query.lat, query.lon, lat, lon),
                    lat,
                    lon,
                    what: Source::Point(u32::from_le_bytes(row[8..12].try_into().unwrap())),
                });
            }
        }
    }

    /// One round's records and address points, asked for together.
    async fn read_round(
        &mut self,
        blocks: &BTreeMap<usize, (u64, usize)>,
        ranges: Option<&[(u64, u64)]>,
        query: &ReverseQuery,
    ) -> Result<(), String> {
        let runs = self.plan_blocks(blocks);
        let wants = ranges
            .map(|ranges| self.plan_points(ranges))
            .unwrap_or_default();
        self.stats.reads += (runs.len() + wants.len()) as u64;
        self.stats.bytes += runs
            .iter()
            .chain(&wants)
            .map(|(_, length)| *length as u64)
            .sum::<u64>();
        let storage = self.storage;
        let (records, points) = futures_util::future::join(
            join_all(
                runs.iter()
                    .map(|(at, length)| storage.read(RECORDS, *at, *length)),
            ),
            join_all(
                wants
                    .iter()
                    .map(|(at, length)| storage.read(POINTS, *at, *length)),
            ),
        )
        .await;
        let records = records.into_iter().collect::<Result<Vec<_>, String>>()?;
        let points = points.into_iter().collect::<Result<Vec<_>, String>>()?;
        self.take_blocks(&records, query);
        self.take_points(&points, query);
        Ok(())
    }

    /// The record with this number: its block's place comes from the block
    /// file, then the block is read.
    async fn record(&mut self, doc: u32) -> Result<Option<String>, String> {
        let block = doc as usize / crate::format::RECORD_BLOCK;
        if block + 1 >= self.tables.block_rows {
            return Ok(None);
        }
        // The block's place: from a page in hand, else two rows of the file.
        let in_hand = self
            .block_pages
            .get(&(block / BLOCK_PAGE_ROWS))
            .and_then(|rows| {
                let at = block % BLOCK_PAGE_ROWS;
                Some((rows.get(at)?.1, rows.get(at + 1)?.1))
            });
        let (offset, end) = match in_hand {
            Some(place) => place,
            None => {
                let rows = self
                    .read(
                        BLOCKS,
                        (block * BLOCK_ROW_BYTES) as u64,
                        2 * BLOCK_ROW_BYTES,
                    )
                    .await?;
                if rows.len() < 2 * BLOCK_ROW_BYTES {
                    return Ok(None);
                }
                (
                    u64::from_le_bytes(rows[8..16].try_into().unwrap()),
                    u64::from_le_bytes(rows[24..32].try_into().unwrap()),
                )
            }
        };
        let bytes = self.read(RECORDS, offset, (end - offset) as usize).await?;
        Ok(String::from_utf8_lossy(&bytes)
            .lines()
            .nth(doc as usize % crate::format::RECORD_BLOCK)
            .map(str::to_string))
    }
}

fn found_from_record(line: &str, lat: f64, lon: f64, distance_m: f64) -> Option<Found> {
    let fields = split_row(line)?;
    Some(Found {
        id: fields[0].to_string(),
        name: fields[1].to_string(),
        kind: fields[FIELD_KIND].to_string(),
        category: fields[3].to_string(),
        brand: fields[2].to_string(),
        locality: fields[4].to_string(),
        region: fields[5].to_string(),
        country: fields[6].to_string(),
        lat,
        lon,
        distance_m,
        ..Found::default()
    })
}

/// A source point can have a number but no street, or a unit but no
/// number. Keep missing fields absent and never use a unit as a number.
fn fill_address(found: &mut Found, row: &crate::numbers::NumberRow) {
    found.street = std::mem::take(&mut found.name);
    let suffix = if row.number.is_empty() && row.written.is_empty() {
        found.kind = "unnumbered".into();
        &row.unit
    } else {
        found.housenumber = row.label();
        &found.housenumber
    };
    found.name = format!("{} {suffix}", found.street).trim().to_owned();
    found.postcode = row.postcode.clone();
    found.id = row.id.clone();
    found.brand.clear();
}

/// The nearest records and address points of the wanted layers within the
/// radius, nearest first.
pub async fn reverse<S: Storage>(
    storage: &S,
    tables: &ReverseTables,
    query: &ReverseQuery,
) -> Result<(Vec<Found>, ReverseStats), String> {
    let mut reader = Reader {
        storage,
        tables,
        stats: ReverseStats::default(),
        block_pages: BTreeMap::new(),
        blocks_read: BTreeSet::new(),
        point_pages_read: BTreeSet::new(),
        candidates: Vec::new(),
    };
    let records_wanted = query.layers.poi || query.layers.street || query.layers.building;
    let points_wanted = query.layers.address && tables.point_rows > 0;
    let limit = query.limit.max(1);
    let radius = query.radius_m.clamp(1.0, MAX_RADIUS_M);

    // How dense the place is decides where to begin; the block file says so
    // without a record being read.
    let (coarse, _) = square(query.lat, query.lon, 18);
    let mut first = 18u32;
    if records_wanted {
        reader.load_block_pages(&coarse).await?;
        if reader.blocks_of(&coarse).len() > DENSE_BLOCKS {
            first = 20;
        }
    }
    // Three rounds settle nearly every query where there is anything (see
    // the sizing document); the coarser ones are for empty country, a
    // large radius and high latitudes, where a cell is narrow.
    for level in (LAST_LEVEL..=first).rev().step_by(2) {
        let (ranges, edge) = square(query.lat, query.lon, level);
        let blocks = if records_wanted {
            reader.load_block_pages(&ranges).await?;
            reader.blocks_of(&ranges)
        } else {
            BTreeMap::new()
        };
        // A coarse square over a city is megabytes: such a round is not
        // read, and the answer says it is not certain.
        let new_blocks = blocks
            .keys()
            .filter(|block| !reader.blocks_read.contains(block))
            .count();
        let new_pages = if points_wanted {
            reader.point_pages_of(&ranges)
        } else {
            0
        };
        if reader.stats.rounds > 0 && (new_blocks > ROUND_BLOCKS || new_pages > ROUND_PAGES) {
            break;
        }
        reader.stats.rounds += 1;
        reader
            .read_round(&blocks, points_wanted.then_some(ranges.as_slice()), query)
            .await?;
        // Everything within `edge` of the point has been read. Enough when
        // the answers asked for are all that near, or the radius is.
        reader.stats.searched_m = edge.min(radius);
        let within = reader
            .candidates
            .iter()
            .filter(|candidate| candidate.distance_m <= edge)
            .count();
        if within >= limit || edge >= radius {
            reader.stats.certain = true;
            break;
        }
    }
    // A search that stopped short answers only from the part it has read
    // whole: what it gives is then still the nearest, never a farther one.
    let reach = if reader.stats.certain {
        radius
    } else {
        reader.stats.searched_m
    };
    reader
        .candidates
        .sort_by(|left, right| left.distance_m.total_cmp(&right.distance_m));
    let chosen: Vec<Candidate> = std::mem::take(&mut reader.candidates)
        .into_iter()
        .filter(|candidate| candidate.distance_m <= reach)
        .take(limit)
        .collect();
    let mut found = Vec::with_capacity(chosen.len());
    for candidate in chosen {
        match candidate.what {
            Source::Record(line) => found.extend(found_from_record(
                &line,
                candidate.lat,
                candidate.lon,
                candidate.distance_m,
            )),
            Source::Point(doc) => {
                // The house: its street's record, then the street's numbers.
                let Some(line) = reader.record(doc).await? else {
                    continue;
                };
                let Some(mut street) =
                    found_from_record(&line, candidate.lat, candidate.lon, candidate.distance_m)
                else {
                    continue;
                };
                let Some((offset, length)) = parse_pointer(&street.id) else {
                    continue;
                };
                let block = reader.read(NUMBERS, offset, length).await?;
                let rows = decode_block_v2(&block);
                let Some(row) = rows.iter().min_by(|left, right| {
                    metres(candidate.lat, candidate.lon, left.lat, left.lon).total_cmp(&metres(
                        candidate.lat,
                        candidate.lon,
                        right.lat,
                        right.lon,
                    ))
                }) else {
                    continue;
                };
                fill_address(&mut street, row);
                found.push(street);
            }
        }
    }
    Ok((found, reader.stats))
}

/// The record or address with this Overture id, looked for where the id
/// index says it is. Any kind of record counts, also a division.
pub async fn by_id<S: Storage>(
    storage: &S,
    tables: &ReverseTables,
    id: &str,
    lat: f64,
    lon: f64,
) -> Result<(Option<Found>, ReverseStats), String> {
    let mut reader = Reader {
        storage,
        tables,
        stats: ReverseStats::default(),
        block_pages: BTreeMap::new(),
        blocks_read: BTreeSet::new(),
        point_pages_read: BTreeSet::new(),
        candidates: Vec::new(),
    };
    let everything = ReverseQuery {
        lat,
        lon,
        limit: 1,
        radius_m: MAX_RADIUS_M,
        layers: Layers {
            address: true,
            street: false,
            poi: false,
            building: false,
        },
    };
    let based = format!("base:{id}");
    for level in [18u32, 16] {
        let (ranges, _) = square(lat, lon, level);
        reader.stats.rounds += 1;
        reader.load_block_pages(&ranges).await?;
        let blocks = reader.blocks_of(&ranges);
        let runs = reader.plan_blocks(&blocks);
        for bytes in reader.read_many(RECORDS, &runs).await? {
            for line in String::from_utf8_lossy(&bytes).lines() {
                let Some(fields) = split_row(line) else {
                    continue;
                };
                if fields[0] == id || fields[0] == based {
                    let at = (
                        fields[8].parse().unwrap_or(lat),
                        fields[9].parse().unwrap_or(lon),
                    );
                    reader.stats.certain = true;
                    return Ok((found_from_record(line, at.0, at.1, 0.0), reader.stats));
                }
            }
        }
        // An address: the points at the box's centre, each through its
        // street's number block.
        if tables.point_rows > 0 {
            let wants = reader.plan_points(&ranges);
            let read = reader.read_many(POINTS, &wants).await?;
            reader.take_points(&read, &everything);
            let mut near: Vec<(f64, f64, u32)> = Vec::new();
            for candidate in reader.candidates.drain(..) {
                if let (Source::Point(doc), true) = (&candidate.what, candidate.distance_m <= 2.0) {
                    near.push((candidate.lat, candidate.lon, *doc));
                }
            }
            near.dedup_by_key(|point| point.2);
            for (point_lat, point_lon, doc) in near.into_iter().take(8) {
                let Some(line) = reader.record(doc).await? else {
                    continue;
                };
                let Some(mut street) = found_from_record(&line, point_lat, point_lon, 0.0) else {
                    continue;
                };
                let Some((offset, length)) = parse_pointer(&street.id) else {
                    continue;
                };
                let block = reader.read(NUMBERS, offset, length).await?;
                if let Some(row) = decode_block_v2(&block).into_iter().find(|row| row.id == id) {
                    fill_address(&mut street, &row);
                    street.lat = row.lat;
                    street.lon = row.lon;
                    reader.stats.certain = true;
                    return Ok((Some(street), reader.stats));
                }
            }
        }
    }
    Ok((None, reader.stats))
}

/// The Morton code an address point is filed under.
pub fn point_code(lat_e7: i32, lon_e7: i32) -> u64 {
    morton(f64::from(lat_e7) / 1e7, f64::from(lon_e7) / 1e7)
}

/// Writes the four reverse files of a built index from its records and
/// number blocks. Address points are sorted in runs of `run_rows` and merged,
/// so memory stays small whatever the index holds.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_files(dir: &std::path::Path, run_rows: usize) -> Result<(usize, usize), String> {
    use std::collections::BinaryHeap;
    use std::fs::File;
    use std::io::{BufReader, BufWriter, Read, Write};

    fn io<T>(result: std::io::Result<T>, what: &str) -> Result<T, String> {
        result.map_err(|error| format!("{what}: {error}"))
    }
    type Point = (u64, i32, i32, u32);
    const RUN_ROW: usize = 8 + POINT_ROW_BYTES;
    fn next(run: &mut BufReader<File>) -> Result<Option<Point>, String> {
        let mut raw = [0u8; RUN_ROW];
        match run.read_exact(&mut raw) {
            Ok(()) => Ok(Some((
                u64::from_le_bytes(raw[0..8].try_into().unwrap()),
                i32::from_le_bytes(raw[8..12].try_into().unwrap()),
                i32::from_le_bytes(raw[12..16].try_into().unwrap()),
                u32::from_le_bytes(raw[16..20].try_into().unwrap()),
            ))),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
            Err(error) => Err(format!("read run: {error}")),
        }
    }

    let records = io(File::open(dir.join(RECORDS)), RECORDS)?;
    // Safety: the index is not modified while its side files are written.
    let records = unsafe { io(memmap2::Mmap::map(&records), RECORDS)? };
    let numbers = io(File::open(dir.join(NUMBERS)), NUMBERS)?;
    let numbers = unsafe { io(memmap2::Mmap::map(&numbers), NUMBERS)? };
    let mut blocks = BufWriter::new(io(File::create(dir.join(BLOCKS)), BLOCKS)?);
    let mut blocks_index = BufWriter::new(io(File::create(dir.join(BLOCKS_INDEX)), BLOCKS_INDEX)?);
    let mut buffer: Vec<Point> = Vec::new();
    let mut runs: Vec<std::path::PathBuf> = Vec::new();
    let flush = |buffer: &mut Vec<Point>, runs: &mut Vec<std::path::PathBuf>| {
        if buffer.is_empty() {
            return Ok(());
        }
        buffer.sort_unstable();
        let path = dir.join(format!("reverse-points.run-{:05}", runs.len()));
        let mut out = BufWriter::new(io(File::create(&path), "create run")?);
        for (code, lat, lon, doc) in buffer.iter() {
            io(out.write_all(&code.to_le_bytes()), "write run")?;
            io(out.write_all(&lat.to_le_bytes()), "write run")?;
            io(out.write_all(&lon.to_le_bytes()), "write run")?;
            io(out.write_all(&doc.to_le_bytes()), "write run")?;
        }
        io(out.flush(), "write run")?;
        runs.push(path);
        buffer.clear();
        Ok::<(), String>(())
    };

    let (mut start, mut doc, mut block_rows) = (0usize, 0usize, 0usize);
    while start < records.len() {
        let end = records[start..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(records.len(), |length| start + length);
        let line = std::str::from_utf8(&records[start..end]).map_err(|_| "record is not UTF-8")?;
        let fields = split_row(line).ok_or("record has lost its shape")?;
        if doc % crate::format::RECORD_BLOCK == 0 {
            let lat: f64 = fields[8].parse().map_err(|_| "record without latitude")?;
            let lon: f64 = fields[9].parse().map_err(|_| "record without longitude")?;
            let code = morton(lat, lon);
            if block_rows % BLOCK_PAGE_ROWS == 0 {
                io(blocks_index.write_all(&code.to_le_bytes()), BLOCKS_INDEX)?;
            }
            io(blocks.write_all(&code.to_le_bytes()), BLOCKS)?;
            io(blocks.write_all(&(start as u64).to_le_bytes()), BLOCKS)?;
            block_rows += 1;
        }
        if fields[FIELD_KIND] == "address" {
            if let Some((offset, length)) = parse_pointer(fields[0]) {
                let block = numbers
                    .get(offset as usize..offset as usize + length)
                    .ok_or("a street points outside numbers.bin")?;
                for row in decode_block_v2(block) {
                    let (lat, lon) = (
                        (row.lat * 1e7).round() as i32,
                        (row.lon * 1e7).round() as i32,
                    );
                    buffer.push((point_code(lat, lon), lat, lon, doc as u32));
                }
                if buffer.len() >= run_rows {
                    flush(&mut buffer, &mut runs)?;
                }
            }
        }
        doc += 1;
        start = end + 1;
    }
    // The closing row: no code is above it, and it holds the file's length.
    io(blocks.write_all(&u64::MAX.to_le_bytes()), BLOCKS)?;
    io(
        blocks.write_all(&(records.len() as u64).to_le_bytes()),
        BLOCKS,
    )?;
    io(blocks.flush(), BLOCKS)?;
    io(blocks_index.flush(), BLOCKS_INDEX)?;
    flush(&mut buffer, &mut runs)?;

    let mut points = BufWriter::new(io(File::create(dir.join(POINTS)), POINTS)?);
    let mut points_index = BufWriter::new(io(File::create(dir.join(POINTS_INDEX)), POINTS_INDEX)?);
    let mut merging = Vec::with_capacity(runs.len());
    let mut heap: BinaryHeap<std::cmp::Reverse<(Point, usize)>> = BinaryHeap::new();
    for (at, path) in runs.iter().enumerate() {
        let mut run = BufReader::with_capacity(1 << 20, io(File::open(path), "open run")?);
        if let Some(point) = next(&mut run)? {
            heap.push(std::cmp::Reverse((point, at)));
        }
        merging.push(run);
    }
    let mut point_rows = 0usize;
    while let Some(std::cmp::Reverse(((code, lat, lon, doc), at))) = heap.pop() {
        if point_rows.is_multiple_of(POINT_PAGE_ROWS) {
            io(points_index.write_all(&code.to_le_bytes()), POINTS_INDEX)?;
        }
        io(points.write_all(&lat.to_le_bytes()), POINTS)?;
        io(points.write_all(&lon.to_le_bytes()), POINTS)?;
        io(points.write_all(&doc.to_le_bytes()), POINTS)?;
        point_rows += 1;
        if let Some(point) = next(&mut merging[at])? {
            heap.push(std::cmp::Reverse((point, at)));
        }
    }
    io(points.flush(), POINTS)?;
    io(points_index.flush(), POINTS_INDEX)?;
    drop(merging);
    for path in &runs {
        io(std::fs::remove_file(path), "remove run")?;
    }
    Ok((block_rows, point_rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::FsStorage;
    use crate::numbers::BlockWriter;
    use futures_executor::block_on;

    #[test]
    fn incomplete_address_points_do_not_invent_numbers_or_streets() {
        for (street, number, unit, label, kind) in [
            ("Main", "12", "A", "Main 12 A", "house"),
            ("", "12", "", "12", "house"),
            ("Main", "", "A", "Main A", "address"),
            ("", "", "", "", "address"),
        ] {
            let mut found = Found {
                name: street.into(),
                kind: "address".into(),
                locality: "Town".into(),
                ..Found::default()
            };
            let mut block = BlockWriter::default();
            block.push(
                number,
                unit,
                "001",
                1.,
                2.,
                "11111111-1111-1111-1111-111111111111",
            );
            fill_address(&mut found, &decode_block_v2(&block.finish())[0]);
            let feature = crate::api::feature(&found, true);
            let props = &feature["properties"]["geocoding"];
            assert_eq!(props["type"], kind);
            assert_eq!(props["name"], label);
            assert!(!props["label"].as_str().unwrap().starts_with(','));
            assert_eq!(props["layer"], "address");
            assert_eq!(props.get("street").is_none(), street.is_empty());
            assert_eq!(props.get("housenumber").is_none(), number.is_empty());
            assert_eq!(props["postcode"], "001");
        }
    }

    /// A small generator, the same on every run.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A made-up town: a dense centre and a thin countryside, with places,
    /// streets and address streets with houses. Returns the index folder
    /// and every (lat, lon, layer, name) a reverse query can answer.
    fn town(name: &str) -> (std::path::PathBuf, Vec<(f64, f64, &'static str, String)>) {
        let dir = std::env::temp_dir().join(format!("proto-reverse-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut dice = Dice(7);
        let mut numbers: Vec<u8> = Vec::new();
        let mut rows: Vec<(u64, String)> = Vec::new();
        let mut truth = Vec::new();
        for at in 0..6000 {
            // Two in three in a centre of about 1 km, the rest over 30 km.
            let spread = if at % 3 == 0 { 0.3 } else { 0.01 };
            let lat = 52.0 + (dice.roll() - 0.5) * spread;
            let lon = 5.0 + (dice.roll() - 0.5) * spread * 1.6;
            let (id, kind, label) = match at % 4 {
                0 => (format!("poi-{at}"), "poi", format!("Place {at}")),
                1 => (format!("road-{at}"), "street", format!("Road {at}")),
                2 => (format!("building-{at}"), "building", format!("Hall {at}")),
                _ => {
                    let mut block = BlockWriter::default();
                    for house in 0..(1 + at % 9) {
                        let (house_lat, house_lon) = (
                            lat + (dice.roll() - 0.5) * 0.004,
                            lon + (dice.roll() - 0.5) * 0.006,
                        );
                        let number = format!("{}", house + 1);
                        block.push(
                            &number,
                            "",
                            "1234 AB",
                            house_lon,
                            house_lat,
                            &format!("{at:08x}-0000-4000-8000-{house:012x}"),
                        );
                    }
                    let bytes = block.finish();
                    // What the index holds is the block's own rounding.
                    for row in decode_block_v2(&bytes) {
                        let (lat, lon) =
                            ((row.lat * 1e7).round() / 1e7, (row.lon * 1e7).round() / 1e7);
                        truth.push((lat, lon, "address", format!("Street {at} {}", row.label())));
                    }
                    let id = format!("n:{:x}:{:x}", numbers.len(), bytes.len());
                    numbers.extend_from_slice(&bytes);
                    (id, "address", format!("Street {at}"))
                }
            };
            if kind != "address" {
                truth.push((lat, lon, kind, label.clone()));
            }
            rows.push((
                morton(lat, lon),
                format!("{id}\t{label}\t\t\tTown\tXX-YY\tXX\t0\t{lat}\t{lon}\t0\t\t{kind}\t"),
            ));
        }
        rows.sort();
        let records: String = rows.iter().map(|(_, line)| format!("{line}\n")).collect();
        std::fs::write(dir.join(RECORDS), records).unwrap();
        std::fs::write(dir.join(NUMBERS), numbers).unwrap();
        // Small runs, so the merge of several is what is tested.
        write_files(&dir, 5000).unwrap();
        (dir, truth)
    }

    fn nearest(
        truth: &[(f64, f64, &'static str, String)],
        lat: f64,
        lon: f64,
        layers: &[&str],
        limit: usize,
        radius: f64,
    ) -> Vec<f64> {
        let mut all: Vec<f64> = truth
            .iter()
            .filter(|one| layers.contains(&one.2))
            .map(|one| metres(lat, lon, one.0, one.1))
            .filter(|distance| *distance <= radius)
            .collect();
        all.sort_by(f64::total_cmp);
        all.truncate(limit);
        all
    }

    #[test]
    fn agrees_with_brute_force() {
        let (dir, truth) = town("brute");
        let storage = FsStorage::new(&dir);
        let tables = block_on(ReverseTables::load(&storage)).unwrap().unwrap();
        let mut dice = Dice(99);
        let cases: [(&[&str], Layers); 5] = [
            (&["address", "street", "poi"], Layers::DEFAULT),
            (&["address"], Layers::parse("address").unwrap()),
            (&["poi"], Layers::parse("poi").unwrap()),
            (&["street"], Layers::parse("street").unwrap()),
            (&["building", "poi"], Layers::parse("building,poi").unwrap()),
        ];
        for at in 0..400 {
            let spread = if at % 2 == 0 { 0.34 } else { 0.012 };
            let lat = 52.0 + (dice.roll() - 0.5) * spread;
            let lon = 5.0 + (dice.roll() - 0.5) * spread * 1.6;
            for (names, layers) in &cases {
                for (limit, radius_m) in [(1, 1000.0), (5, 1000.0), (3, 150.0), (10, 2000.0)] {
                    let query = ReverseQuery {
                        lat,
                        lon,
                        limit,
                        radius_m,
                        layers: *layers,
                    };
                    let (found, stats) = block_on(reverse(&storage, &tables, &query)).unwrap();
                    let want = nearest(&truth, lat, lon, names, limit, radius_m);
                    let got: Vec<f64> = found.iter().map(|one| one.distance_m).collect();
                    // Uncertain only where fewer than asked for are within
                    // the square read; what is given is still the nearest.
                    assert!(stats.certain, "uncertain at {lat},{lon}");
                    assert_eq!(
                        got.len(),
                        want.len(),
                        "{lat},{lon} {names:?} {limit} {radius_m}"
                    );
                    for (got, want) in got.iter().zip(&want) {
                        assert!(
                            (got - want).abs() < 0.02,
                            "{lat},{lon} {names:?}: {got} for {want}"
                        );
                    }
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_address_answer_is_the_house() {
        let (dir, truth) = town("house");
        let storage = FsStorage::new(&dir);
        let tables = block_on(ReverseTables::load(&storage)).unwrap().unwrap();
        for one in truth.iter().filter(|one| one.2 == "address").step_by(37) {
            let query = ReverseQuery {
                lat: one.0,
                lon: one.1,
                limit: 1,
                radius_m: 50.0,
                layers: Layers::parse("address").unwrap(),
            };
            let (found, _) = block_on(reverse(&storage, &tables, &query)).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].name, one.3);
            assert_eq!(found[0].kind, "address");
            assert_eq!(found[0].postcode, "1234 AB");
            assert!(found[0].id.ends_with(&format!(
                "{:012x}",
                found[0].housenumber.parse::<u32>().unwrap() - 1
            )));
            assert!(found[0].distance_m < 0.02);
            // The same house again by its id, at its position.
            let (by, _) = block_on(by_id(&storage, &tables, &found[0].id, one.0, one.1)).unwrap();
            assert_eq!(by.unwrap().name, one.3);
        }
        // A record by its id, and an id nobody has.
        let place = truth.iter().find(|one| one.2 == "poi").unwrap();
        let id = place.3.replace("Place ", "poi-");
        let (by, _) = block_on(by_id(&storage, &tables, &id, place.0, place.1)).unwrap();
        assert_eq!(by.unwrap().name, place.3);
        let (none, _) = block_on(by_id(&storage, &tables, "poi-none", place.0, place.1)).unwrap();
        assert!(none.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn nothing_near_is_empty_not_an_error() {
        let (dir, _) = town("empty");
        let storage = FsStorage::new(&dir);
        let tables = block_on(ReverseTables::load(&storage)).unwrap().unwrap();
        for (lat, lon) in [
            (10.0, 100.0),
            (-85.0, 179.9999),
            (85.0, -180.0),
            (0.0, 0.0),
            (70.0, 5.0),
        ] {
            let query = ReverseQuery {
                lat,
                lon,
                limit: 1,
                radius_m: DEFAULT_RADIUS_M,
                layers: Layers::DEFAULT,
            };
            let (found, stats) = block_on(reverse(&storage, &tables, &query)).unwrap();
            assert!(found.is_empty());
            assert!(stats.certain);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn layers_are_a_closed_list() {
        assert!(Layers::parse("address,poi").is_some());
        assert!(Layers::parse("division").is_none());
        assert!(Layers::parse("address,nonsense").is_none());
    }
}
