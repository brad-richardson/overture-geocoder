//! Query the prototype index.
//!
//! Plan, per query:
//!
//! 1. Split on whitespace and consider the last 0-5 words as a locality
//!    ("Zedon Nutrition Mumbai" is tried as name only, name + "mumbai", ...).
//! 2. Drive from one posting list: the rarest name token, or for typeahead the
//!    list of records with a name word starting with the typed prefix. Short
//!    lists are read whole. Long ones are read as a geographic window around
//!    the stated point or around the locality's known clusters, or as their
//!    top-by-prominence list when the query gives no place at all.
//! 3. Filter on the entry alone: its Bloom signature must contain every other
//!    name token, its prefix signature the typed prefix, and its locality hash
//!    must match. No other list is read.
//! 4. Pre-rank on the entry (distance, prominence, name length), fetch record
//!    blocks for the best few in batches, verify exactly, and score.
//! 5. If nothing verifies, allow one misspelled word: drop one token from the
//!    filter, and look the suspect words up in the deletion-key directory to
//!    find the lists of terms one edit away.
//!
//! Every storage access is counted, because reads and bytes per query are what
//! a Worker would pay for.

mod landmark;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

pub use futures_util::future::join_all;
use futures_util::lock::Mutex;

/// A value read at most once per query however many readers ask at the same
/// time: the first reader holds the lock while it reads, the rest wait on it
/// and find the value.
type Once<T> = Rc<Mutex<Option<T>>>;

use crate::compact::{DictIndex, Steps};
use crate::format::*;
use crate::numbers::{
    checked_decode_block_v2, decode_block, normalize_number, parse_pointer, pointer_road, NumberRow,
};
use crate::text::{
    country_code_hash, deletion_keys, edit_distance_within, ends_mid_word, is_gram, is_word_term,
    locality_hash, locality_key, pair_term, prefix2_bit, prefix3_bit, prefix3_term,
    region_code_hash, signature_bits, tokenize, tokenize_query, typed_continuation_bits,
};

/// Lists up to this many entries are read whole whatever the query.
const SMALL_LIST: usize = PAIR_MIN_DF;
/// With no location, lists up to this size are still read whole.
const FULL_READ_MAX: usize = 32_768;
/// Stop widening a geographic window once this many entries pass the filter.
const WINDOW_WANT: usize = 24;
/// Never read more than this many chunks of one list for one query.
const WINDOW_MAX_CHUNKS: usize = 48;
const WINDOW_RADII: [i64; 8] = [0, 1, 2, 4, 8, 16, 32, 64];
/// Typeahead is local: a prefix list is never read further out than this many
/// cells (about 80 km).
const PREFIX_WINDOW_RADIUS: i64 = 8;
/// Records fetched and verified per query.
const FINALISTS: usize = 40;
/// Divisions verified per query, on top of `FINALISTS` places, so that
/// neither kind can crowd the other out before verification.
const DIVISION_FINALISTS: usize = 12;
/// Divisions verified before anything else.
const DIVISION_HEAD: usize = 2;
/// Divisions kept when resolving a place named in a query ("Springfield"
/// alone is several).
const RESOLVED_AREAS: usize = 6;
/// Pages of the area directory read for one name: the best-known 1,024
/// divisions called that.
const AREA_PAGES: usize = 4;
/// Words of one qualifier after a place name ("new york" in "brooklyn new
/// york").
const QUALIFIER_WORDS: usize = 3;
/// A named area wider than this many cells a side is read as a window
/// around its centre instead of cell by cell.
const BOX_MAX_CELLS: i64 = 24;
/// Record blocks read per query, across all its modes, and by any one mode.
const RECORD_BUDGET: usize = 80;
const MODE_RECORD_BUDGET: usize = 40;
/// Record blocks kept for the last pass (the place left out), whatever the
/// passes before it have read.
const LAST_PASS_RECORD_BUDGET: usize = 8;
/// Record blocks the retry of a typed word may read (see `empty_retry_on`).
const RETRY_RECORD_BUDGET: usize = 16;
/// How many of a pass's finalists have their record blocks read in its
/// first round, in the passes that follow a strict pass that found nothing.
/// Verification still goes batch by batch and stops as before, so the answer
/// is the same; later batches find their blocks already read instead of
/// costing a round each. Measured 2026-12-22: typo-style queries 18% faster
/// on average with no more bytes read; in the strict pass it cost more than
/// it saved, so it is off there (`ahead_strict=1` turns it on).
pub const RECORD_AHEAD: usize = 40;
/// Longest run of trailing words that may be dropped as an unmatched place.
const IGNORABLE_LOCALITY_WORDS: usize = 3;
/// Taken from a street found under another spelling of its number than the
/// one typed. More than prominence gives two streets of one town (0.034 in
/// "27th Side Rd Halton Hills").
const RESPELLED_PENALTY: f64 = 0.05;
/// House-number blocks read per query.
const NUMBER_BLOCKS: usize = 8;
/// A weighty natural feature matched in full by one of its other names
/// counts as if by its own. From this prominence up. On since index v10;
/// PROTO_OTHER_NAME=0 switches it off for a comparison.
const OTHER_NAME_WEIGHT: u8 = 150;
fn switch_on(name: &str) -> bool {
    std::env::var_os(name).is_none_or(|value| value != "0")
}
fn other_name_trial() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| switch_on("PROTO_OTHER_NAME"))
}
/// Rare typo neighbours commoner first when they fill more dictionary
/// blocks than are read. On since index v10; PROTO_TYPO_COMMON_FIRST=0
/// switches it off for a comparison.
fn typo_common_first_trial() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| switch_on("PROTO_TYPO_COMMON_FIRST"))
}
/// Smallest first verification batch, and smallest later one.
const VERIFY_BATCH_MIN: usize = 5;
const VERIFY_BATCH_SPARE: usize = 3;
const MAX_LOCALITY_WORDS: usize = 5;
/// Trailing words whose possible place names are looked up ahead of need.
const PREFETCH_TAIL_TOKENS: usize = 4;
/// Locality clusters (namesake towns) tried when a long list has to be read
/// around a named place.
const LOCALITY_WINDOWS: usize = 4;
/// Suspect words looked up in the deletion-key directory per query.
const FUZZY_TOKENS: usize = 1;
/// Candidate term lists tried per suspect word, shortest first.
const FUZZY_LISTS: usize = 8;
/// And as many of the most common of them.
const FUZZY_COMMON_LISTS: usize = 8;
/// A word being typed is checked against the words that begin with it when
/// it has at least this many letters (three is what the prefix list itself
/// stands for)...
const COMPLETION_MIN_LETTERS: usize = 4;
/// ...and those words fill at most this many dictionary blocks, and number
/// at most this many: past that their signatures together let nearly every
/// record through.
const COMPLETION_BLOCKS: usize = 16;
const COMPLETION_TERMS: usize = 64;
/// The lists of the words that begin with what is typed are read in place
/// of the three-letter list when those words fill at most this many
/// dictionary blocks: every short list (it comes with its word), and this
/// many of the long ones, commonest first.
const COMPLETION_RANGE_BLOCKS: usize = 16;
const COMPLETION_LISTS: usize = 8;
/// Dictionary blocks read at once for the rare terms one edit away.
const FUZZY_BLOCKS: usize = 96;
/// A misspelled word of this many letters or more may be two edits away, so
/// it is not checked against the one-edit signatures.
const TWO_EDIT_LENGTH: usize = 9;
const EARTH_RADIUS_KM: f64 = 6371.0088;
/// Tie-break for a name written exactly as typed, accents and punctuation
/// included. Small: it only orders names that are otherwise the same.
/// Taken from a name that matches a typed word only in its one stored form
/// (index v9), not as it is written. The same as `RESPELLED_PENALTY`.
const OTHER_FORM_PENALTY: f64 = 0.05;
const EXACT_FORM_BONUS: f64 = 0.03;
/// Typeahead: a division's importance bonus is multiplied by (the share of
/// the word typed so far) to this power. It was 2: "paki" put Pakil, a town
/// with its whole name nearly typed, before Pakistan. At 0.5 importance
/// counts for more than nearness of spelling; at 0 the sets lose cases.
const TYPING_POWER: f64 = 0.5;
/// For a prominent city, over a region or county of the same name.
const CITY_OVER_REGION_BONUS: f64 = 0.04;
/// For a prominent division whose name is the whole query, two words or more.
const WHOLE_DIVISION_BONUS: f64 = 0.15;

pub struct Query<'a> {
    pub text: &'a str,
    /// (longitude, latitude)
    pub proximity: Option<(f64, f64)>,
    /// When set, proximity is the center used for retrieval and distances.
    pub viewbox: Option<crate::viewbox::Viewbox>,
    pub filters: crate::filters::Filters,
    pub autocomplete: bool,
    pub limit: usize,
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub category: String,
    pub locality: String,
    pub region: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
    pub score: f64,
    pub distance_km: Option<f64>,
    pub match_kind: &'static str,
    /// "poi", "division", "street", "building" or "address".
    pub kind: String,
    pub prominence: f64,
    /// The query's trailing words were matched as this record's place.
    pub locality_matched: bool,
    /// The interpretation that matched a full multiword name or alias.
    pub(crate) exact_reading: Option<usize>,
    /// The record's last field: a division's extent, or the short ids of
    /// the divisions containing anything else.
    pub extra: String,
    /// Of an address: its postcode, where the source gives one (index v9).
    pub postcode: String,
    /// In a reading with a house number: an address that has the number in
    /// the place asked for, or a street standing in for one.
    pub numbered: Numbered,
    /// Of an address answer: the original number, unit and street as separate fields.
    pub housenumber: String,
    pub unit: String,
    pub street: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Numbered {
    #[default]
    No,
    Address,
    StandIn,
}

/// A division the query named, as somewhere to look.
#[derive(Clone)]
struct Area {
    short_id: String,
    lat: f64,
    lon: f64,
    /// xmin, ymin, xmax, ymax of its land area, if it has one.
    extent: Option<[f64; 4]>,
    /// For a division that is only a point: how far from it still counts.
    radius_km: f64,
    /// Number of words in the name before its qualifier, if one was given.
    qualified_name_words: Option<usize>,
    /// For a region: the hash of its code's suffix, as division entries
    /// carry it. For a country: the hash of its code.
    region_code: Option<u16>,
    country_code: Option<u8>,
}

impl Area {
    fn covers(&self, lat: f64, lon: f64) -> bool {
        match self.extent {
            Some([xmin, ymin, xmax, ymax]) => {
                lon >= xmin && lon <= xmax && lat >= ymin && lat <= ymax
            }
            None => haversine_km(self.lat, self.lon, lat, lon) <= self.radius_km,
        }
    }
}

/// One name of one division, as the area directory holds it.
#[derive(Clone, Copy)]
struct AreaRow {
    kind: u8,
    region_code: u16,
    country_code: u8,
    prominence: u8,
    short_id: u32,
    lat: f64,
    lon: f64,
    extent: [f64; 4],
    doc: u32,
}

impl AreaRow {
    fn decode(row: &[u8]) -> Self {
        let float = |at: usize| f64::from(f32::from_le_bytes(row[at..at + 4].try_into().unwrap()));
        Self {
            kind: row[9],
            region_code: u16::from_le_bytes(row[10..12].try_into().unwrap()),
            country_code: row[12],
            prominence: row[13],
            short_id: u32::from_le_bytes(row[16..20].try_into().unwrap()),
            lat: float(20),
            lon: float(24),
            extent: [float(28), float(32), float(36), float(40)],
            doc: u32::from_le_bytes(row[44..48].try_into().unwrap()),
        }
    }

    fn covers(&self, lat: f64, lon: f64) -> bool {
        self.kind & AREA_HAS_EXTENT != 0
            && lon >= self.extent[0]
            && lon <= self.extent[2]
            && lat >= self.extent[1]
            && lat <= self.extent[3]
    }
}

/// Where to read a long posting list.
#[derive(Clone, Copy)]
enum Spot {
    /// Outwards from a point (longitude, latitude) until enough is found.
    Near(f64, f64),
    /// Everything inside a box: xmin, ymin, xmax, ymax.
    Within([f64; 4]),
}

/// What one search pass is allowed to do.
struct Scope<'a> {
    /// Per interpretation, the divisions its locality words resolved to.
    areas: &'a [Vec<Area>],
    // Explicit state code as typed, before street abbreviations are folded.
    us_state: Option<&'a str>,
    // A postcode written before the town, removed from the locality words.
    removed_postcode: Option<&'a str>,
    /// Exact house components and associated reading, so a wider pass
    /// can't turn 1/234 into a match to an unrelated 12/34.
    local: Option<&'a crate::written::LocalAddress<'a>>,
    multipart: Option<usize>,
    /// A second strict pass may only return the exact house, never a stand-in.
    recovered: bool,
}

impl Scope<'_> {
    /// An explicit wrong state can prevent a town from resolving at all.
    /// Also check shorter readings. Moving "Street" from the name into
    /// "Street Selma" must not let a house outside Selma pass the filter.
    /// An isolated two-letter token is ambiguous unless it is a state code.
    fn contradicts(&self, readings: &[Interpretation], locality: &[String], region: &str) -> bool {
        if let (Some(code), Some(state)) = (self.us_state, region.strip_prefix("US-")) {
            if !code.eq_ignore_ascii_case(state) {
                return true;
            }
        }
        readings.iter().zip(self.areas).any(|(reading, areas)| {
            let suffix = &reading.locality;
            !areas.is_empty()
                && (suffix.len() > 1 || suffix.first().is_some_and(|word| word.len() > 2))
                && locality.ends_with(suffix)
        })
    }
}

fn us_state_code(word: &str) -> Option<&str> {
    const CODES: &str = "AL AK AZ AR CA CO CT DE FL GA HI ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT \
                         NE NV NH NJ NM NY NC ND OH OK OR PA RI SC SD TN TX UT VT VA WA WV WI WY DC AS GU MP PR VI";
    (word.len() == 2
        && CODES
            .split_whitespace()
            .any(|code| code.eq_ignore_ascii_case(word)))
    .then_some(word)
}

/// Where the index files are read from: local files, or an object store
/// read by byte range. Reads are asynchronous because a Worker's are.
/// What `search` answers when the query was stopped (see `set_stop`).
pub const STOPPED: &str = "stopped: nobody waits for this answer";

pub trait Storage {
    /// `length` bytes of `file` from `offset`.
    fn read(
        &self,
        file: &str,
        offset: u64,
        length: usize,
    ) -> impl Future<Output = Result<Vec<u8>, String>>;
    /// The whole of a (small) file.
    fn read_all(&self, file: &str) -> impl Future<Output = Result<Vec<u8>, String>>;
    /// A file's size, or `None` if it does not exist.
    fn size(&self, file: &str) -> impl Future<Output = Result<Option<u64>, String>>;
}

/// The cell index and the record offsets of an older index, in the compact
/// form, beside the plain files.
pub const CELLS_STEPS: &str = "cells.steps";
pub const RECORDS_STEPS: &str = "records.steps";
const POSTINGS: &str = "postings.bin";
const DICT: &str = "terms.dict";
const RECORDS: &str = "records.bin";
const AREAS: &str = "areas.bin";
const FUZZY: &str = "fuzzy.bin";
const LOCALITY: &str = "locality.bin";
const NUMBERS: &str = "numbers.bin";
/// Where each address street's house numbers are in `numbers.bin`, by record
/// number, so they can be read alongside the street's record instead of
/// after it. Rows of `POINTER_ROW` bytes (record u32, length u32, offset
/// u64), sorted; `pointers.idx` holds the first record of each page.
const POINTERS: &str = "pointers.bin";
/// Exact names of countries, regions and large towns with the record each
/// names, sorted by the hash of the name's tokens, in pages; `names.idx`
/// holds the first key of each page.
const NAMES: &str = "names.bin";
pub const NAME_PAGE: usize = 4096;
/// Towns and counties are in the name table from this prominence up;
/// countries, dependencies and regions always.
pub const NAME_MIN_PROMINENCE: u32 = 220;
/// A name-table answer is used only if its best score is at least this:
/// below it a street or a business of the same name might have won.
const NAME_ANSWER_MIN_SCORE: f64 = 1.05;
pub const POINTER_ROW: usize = 16;
pub const POINTER_PAGE_ROWS: usize = 768;

/// The parts of the index held in memory: sparse indexes into the range-read
/// files. Loaded once and shared by every query.
pub struct Tables {
    packed_records: bool,
    dict_index: DictIndex,
    dict_len: u64,
    /// The cells that hold records (ascending), and the first record of
    /// each.
    cell_codes: Steps,
    cell_docs: Steps,
    record_offsets: Steps,
    record_count: u32,
    areas_index: Vec<u64>,
    areas_len: u64,
    fuzzy_index: Vec<u64>,
    fuzzy_len: u64,
    /// 20, or 32 when each row also names the term's dictionary block and
    /// signature.
    fuzzy_row_bytes: usize,
    split_search: bool,
    postal_aliases: bool,
    address_grid: Vec<u8>,
    /// Whether a prefix list's entries say how their word goes on
    /// (`continuation_bits`) where other entries have their prefix bits.
    prefix_continuations: bool,
    locality_index: Vec<u64>,
    locality_len: u64,
    /// Whether the index has house-number blocks.
    has_numbers: bool,
    /// House-number blocks of the newer form (index v9): with postcodes
    /// and numbers as written.
    numbers_newer: bool,
    /// Lists up to this long are stored with their term in the inline
    /// dictionary; zero when the index has only the plain one.
    inline_df: usize,
    /// Every long list's skip table: list offsets (ascending), where each
    /// table starts in `skip_values`, and the values. Empty when absent.
    skip_offsets: Vec<u64>,
    skip_starts: Vec<u32>,
    skip_values: Vec<u32>,
    /// Bloom filter of the area directory's keys. Empty when absent.
    area_bloom: Vec<u8>,
    /// Words common enough to have pair lists. Empty when absent.
    common: HashSet<String>,
    /// First record of each page of `pointers.bin`, and its row count. Empty
    /// and 0 for an index without the file.
    pointer_index: Vec<u32>,
    pointer_rows: u64,
    /// First key of each page of `names.bin`. Empty when the index has none.
    name_index: Vec<u64>,
    // Used only by the diagnostic prefix route. Public autocomplete can
    // run without opening these tables at all.
    suggestions: Option<crate::suggest::Cache>,
}

const BLOOM_PROBES: u64 = 5;

impl Tables {
    /// Bytes the tables hold in memory, by part.
    pub fn held(&self) -> Vec<(&'static str, usize)> {
        vec![
            ("dictionary index", self.dict_index.bytes()),
            ("cells", self.cell_codes.bytes() + self.cell_docs.bytes()),
            ("record offsets", self.record_offsets.bytes()),
            ("areas index", self.areas_index.len() * 8),
            ("area filter", self.area_bloom.len()),
            ("typo index", self.fuzzy_index.len() * 8),
            ("locality index", self.locality_index.len() * 8),
            (
                "skip tables",
                self.skip_offsets.len() * 8 + (self.skip_starts.len() + self.skip_values.len()) * 4,
            ),
            (
                "common words",
                self.common.iter().map(|word| word.len() + 40).sum(),
            ),
            ("pointer index", self.pointer_index.len() * 4),
            ("name index", self.name_index.len() * 8),
            ("address grid", self.address_grid.len()),
        ]
    }

    fn dict_file(&self) -> &'static str {
        if self.inline_df > 0 {
            "terms-inline.dict"
        } else {
            DICT
        }
    }

    /// A long list's skip table, if the tables hold it.
    fn skip_table(&self, layout: &TermLayout) -> Option<&[u32]> {
        let at = self.skip_offsets.binary_search(&layout.offset).ok()?;
        Some(&self.skip_values[self.skip_starts[at] as usize..self.skip_starts[at + 1] as usize])
    }

    /// False only when no area has this key.
    fn may_have_area(&self, key: u64) -> bool {
        if self.area_bloom.is_empty() {
            return true;
        }
        let bits = self.area_bloom.len() as u64 * 8;
        let step = (key.rotate_left(32) ^ 0x9E37_79B9_7F4A_7C15) | 1;
        (0..BLOOM_PROBES).all(|probe| {
            let bit = key.wrapping_add(probe.wrapping_mul(step)) % bits;
            self.area_bloom[(bit / 8) as usize] & (1 << (bit % 8)) != 0
        })
    }
}

/// One query's view of the index: the shared tables, the storage, and the
/// reads and caches of the query in progress. Make one per query.
pub struct Index<S> {
    storage: S,
    tables: Rc<Tables>,
    /// The first storage failure of the current query.
    failure: RefCell<Option<String>>,
    /// Reads in flight, and how many times a read started with none in
    /// flight: the query's depth in storage round trips, which is what its
    /// latency follows when each read costs tens of milliseconds.
    in_flight: Cell<u32>,
    rounds: Cell<u64>,
    /// With `read_trace` on: every read as (round, what, offset, length).
    read_trace: RefCell<Option<Vec<(u64, String, u64, usize)>>>,
    reads: Cell<u64>,
    bytes: Cell<u64>,
    /// Reads and bytes by what was read, for finding where a query's cost
    /// goes.
    breakdown: RefCell<BTreeMap<String, (u64, u64)>>,
    /// Posting entries already read for the current query, by list offset.
    /// Interpretations of one query usually share a driver list.
    list_cache: RefCell<HashMap<(u64, u64), Once<Rc<Vec<Entry>>>>>,
    /// Dictionary blocks read for the current query.
    dict_cache:
        RefCell<HashMap<usize, Once<Rc<Vec<(String, TermLayout, Option<Rc<Vec<Entry>>>)>>>>>,
    // The same token can occur in several readings and both typo passes.
    // Share in-flight reads as well as finished results, including misses.
    neighbours: RefCell<HashMap<String, Once<Rc<Vec<Neighbour>>>>>,
    area_cache: RefCell<HashMap<String, Vec<Area>>>,
    area_rows: RefCell<HashMap<u64, Once<Rc<Vec<AreaRow>>>>>,
    /// House-number blocks read for the current query, by offset, and the
    /// ones a result has been looked for in (at most `NUMBER_BLOCKS`).
    number_cache: RefCell<HashMap<u64, Once<Rc<Vec<NumberRow>>>>>,
    numbers_used: RefCell<HashSet<u64>>,
    /// The words of the query that may be a postcode, as postcodes are
    /// compared: of two rows with one number, the one under a postcode that
    /// was typed is meant.
    typed_codes: RefCell<Vec<String>>,
    /// Record blocks read for the current query.
    record_reads: Cell<usize>,
    mode_record_reads: Cell<usize>,
    /// Record blocks held for the current query, by block number.
    record_blocks: RefCell<HashMap<u32, Rc<Vec<u8>>>>,
    /// See `RECORD_AHEAD`, and whether it applies to the strict pass too or
    /// only to the wider passes that follow when strict finds nothing.
    record_ahead: Cell<usize>,
    record_ahead_strict: Cell<bool>,
    /// Whether to read house numbers alongside records when the index has
    /// `pointers.bin`.
    numbers_ahead: Cell<bool>,
    /// House numbers in two steps: this many address streets first, the
    /// rest only if the number is on none of them (0: all at once).
    numbers_first: Cell<usize>,
    /// Reads that do not depend on each other go out together (off: one
    /// after the other, as before; the answers and the reads are the same).
    together: Cell<bool>,
    /// Whether to answer from the name table when the query is such a name.
    names_on: Cell<bool>,
    /// Whether a word being typed is checked against the dictionary's words
    /// that begin with it.
    /// 0: off. 1: the same candidates as without, but those known not to
    /// match are not read. 2: the lists of those words are themselves where
    /// candidates come from (finds more, so the order of answers changes).
    completions: Cell<u8>,
    /// Whether street readings are also tried with their numbered word in
    /// its other forms (`ordinals=0` turns it off).
    ordinals_on: Cell<bool>,
    /// An address street stands in for a house number it does not have.
    stand_in_on: Cell<bool>,
    /// Queries are also read the ways people write addresses (`written`).
    written_on: Cell<bool>,
    /// A word being typed that finds nothing is tried the wider way.
    empty_retry_on: Cell<bool>,
    /// Two neighbouring words of the name are also read as one ("frank
    /// huis" for "Frankhuis"). A trial: off unless asked for.
    joined_on: Cell<bool>,
    /// Which readings a pass gathers: the joined ones, or all the others.
    joined_pass: Cell<bool>,
    /// A window of a list is kept for the query under where it was read
    /// around, but what it holds also depends on the filter it was read
    /// with. The retry of a typed word reads with its own filter, so it
    /// keeps its windows apart (a high bit of the key) from the passes'.
    window_space: Cell<u64>,
    /// Typeahead order: the power of "how much of the word is typed" that a
    /// division's importance is multiplied by, and how much of a name that
    /// begins with what was typed counts as covered (0: by its words).
    typing_power: Cell<f64>,
    typing_cover: Cell<f64>,
    /// Reads after which no further pass is started (`give_up=`; 0: never).
    give_up: Cell<u64>,
    /// Asked before every storage read, pass and batch of scoring: true once
    /// nobody waits for the answer any more (the client went away).
    stop: RefCell<Option<Box<dyn Fn() -> bool>>>,
    stopped: Cell<bool>,
    /// Reads made when each pass began, and when the last one ended.
    pass_reads: RefCell<Vec<u64>>,
    /// Whether the last query was answered from the name table.
    name_answer: Cell<bool>,
    /// Record lines handed to `fetch_records` for made-up record numbers:
    /// the name table's rows, so they are scored exactly like any record.
    given_lines: RefCell<HashMap<u32, String>>,
}

/// For complete, unqualified names, nearby features of different kinds sharing a
/// name provide a small tie-break. Limit the effect of duplicate listings.
/// Only use already verified candidates, so this adds no storage reads.
fn corroborate(hits: &mut [Hit], text: &str) {
    let words = crate::text::tokens_as_written(text);
    if words.is_empty() {
        return;
    }
    // A venue may also name its entrance, visitor center or a tour.
    // Require the complete phrase and independent categories so copies
    // of one listing cannot vote for each other.
    let mut related = Vec::new();
    let mut exact = Vec::new();
    for (i, hit) in hits.iter().enumerate() {
        if !matches!(hit.kind.as_str(), "poi" | "building") {
            continue;
        }
        let name = crate::text::tokens_as_written(&hit.name);
        if name == words {
            exact.push(i);
        }
        if name.windows(words.len()).any(|w| w == words) {
            related.push(i);
        }
    }
    if exact.is_empty() {
        return;
    }
    for i in exact {
        let h = &hits[i];
        let mut kinds = HashSet::new();
        for &j in &related {
            let other = &hits[j];
            if other.category != h.category
                && haversine_km(h.lat, h.lon, other.lat, other.lon) <= 1.0
            {
                kinds.insert(&other.category);
                if kinds.len() == 2 {
                    break;
                }
            }
        }
        hits[i].score += 0.05 * kinds.len() as f64;
    }
    // Minor streets named after a landmark often outscore the feature by
    // just a few hundredths. Require a competing whole-name match.
    for h in hits {
        if h.kind == "street"
            && matches!(
                h.category.as_str(),
                "residential" | "unclassified" | "track" | "path" | "service"
            )
            && crate::text::tokens_as_written(&h.name) == words
        {
            h.score -= 0.04;
        }
    }
}

pub(crate) fn haversine_km(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let a = ((p2 - p1) / 2.0).sin().powi(2)
        + p1.cos() * p2.cos() * ((lon2 - lon1).to_radians() / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_KM * a.sqrt().asin()
}

#[derive(Clone)]
struct Interpretation {
    /// A street name with its numbered word written another way than typed
    /// ("27 Side Road" for "27th Side Rd"): of two streets in one town, the
    /// one written as typed comes first.
    respelled: bool,
    /// Two words of the name read as one (see `joined_on`): tried only
    /// when the readings as written find nothing.
    joined: bool,
    /// Distinct name tokens, in order.
    name: Vec<String>,
    /// Name tokens as typed, duplicates kept, for whole-name equality.
    sequence: Vec<String>,
    locality: Vec<String>,
    /// The last name token may be an unfinished word.
    prefix_last: bool,
    /// A house number typed before or after the name ("12 main st"): this
    /// reading is of a street address, and `name` is the street alone.
    number: Option<String>,
    /// The number came after the street ("hauptstrasse 12").
    number_last: bool,
    /// The name words exactly as typed, lower-cased; empty for a numbered
    /// reading.
    typed: String,
    /// The words after the name read as a postcode (index v9): the street
    /// must have it among its postcodes, and no place is asked for.
    postcode: Option<String>,
}

impl Interpretation {
    /// Add at most one strict reading after all spelling variants. Keep the
    /// existing order of locality lookups and the usual bound on town length.
    fn add_multipart(
        readings: &mut Vec<Self>,
        local: &crate::written::LocalAddress<'_>,
    ) -> Option<usize> {
        let parts = local.parts.as_ref()?;
        let locality = tokenize_query(local.text.split_once(',')?.1);
        let at = readings.iter().position(|r| r.locality == locality)?;
        let sequence = tokenize_query(parts.street);
        if sequence.is_empty() {
            return None;
        }
        let mut name = Vec::new();
        for token in &sequence {
            if !name.contains(token) {
                name.push(token.clone());
            }
        }
        readings.insert(
            at,
            Self {
                name,
                sequence,
                locality,
                prefix_last: false,
                number: Some(normalize_number(&parts.number)),
                number_last: true,
                respelled: false,
                joined: false,
                typed: String::new(),
                postcode: None,
            },
        );
        Some(at)
    }

    /// Try an alternate interpretation only after all normal strict readings
    /// fail. Never send these through a typo or ignored-locality pass.
    fn recover_house(&self, text: &str) -> Option<Self> {
        if self.joined || self.respelled || self.name.len() < 2 {
            return None;
        }
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        if let Some(code) = &self.postcode {
            // Some Brazilian sources dropped the initial zero of the CEP.
            // Verification requires BR and the padded code on the house.
            let mut words = text.split_whitespace().rev();
            let number = self.number.as_deref()?;
            return (self.number_last
                && digits(number)
                && self.locality.is_empty()
                && code.len() == 7
                && digits(code)
                && words.next()? == code
                && words.next()?.trim_end_matches(',') == number)
                .then(|| Self {
                    postcode: Some(format!("0{code}")),
                    ..self.clone()
                });
        }
        // "7. JULA 47" normally reads as #7 on Jula 47. Keep the initial
        // number in the street if the trailing number is the house instead.
        let (number, street) = self.sequence.split_last()?;
        if self.number.is_some()
            || street.len() < 2
            || !digits(&street[0])
            || !digits(number)
            // Tokenization can turn "47th" into "47".
            || self.typed.split_whitespace().next_back()?.trim_end_matches(',') != number
            || self.locality.is_empty()
            || self
                .locality
                .iter()
                .any(|word| word.bytes().any(|b| b.is_ascii_digit()))
        {
            return None;
        }
        let mut reading = self.clone();
        reading.number = reading.sequence.pop();
        reading.number_last = true;
        reading.typed.clear();
        if !street.contains(number) {
            reading.name.pop();
        }
        Some(reading)
    }

    /// A trailing numeric postcode may be part of a locality
    /// ("Testville MA 01234"). Keep it even on the wider passes.
    fn context_postcode(&self) -> Option<&str> {
        self.locality
            .last()
            .filter(|word| {
                (4..=6).contains(&word.len()) && word.bytes().all(|c| c.is_ascii_digit())
            })
            .map(String::as_str)
    }
}

/// Two terms sharing a deletion key can be two edits apart. Look for a
/// possible one-edit spelling in the sorted block [low, high) before I/O.
/// A signature collision only costs a read. The dictionary still decides.
fn may_have_neighbour(token: &str, low: &str, high: &str, signatures: &[u64]) -> bool {
    let len = token.chars().count();
    // Outside 4..=24 the builder writes no deletion keys. A short or
    // long word can still be discovered beside another term in the block.
    if signatures.is_empty() && (5..=23).contains(&len) {
        return false;
    }
    let check = |word: &str, size: usize| {
        low <= word
            && word < high
            && word != token
            && (!(4..=24).contains(&size) || signatures.contains(&signature_bits(word)))
    };
    let mut word = String::with_capacity(token.len() + 4);
    for at in token.char_indices().map(|(i, _)| i).chain([token.len()]) {
        let (prefix, rest) = token.split_at(at);
        if prefix >= high || (prefix < low && !low.starts_with(prefix)) {
            break;
        }
        // Keep the unchanged prefix in the buffer between edits.
        let mut chars = rest.chars();
        let first = chars.next();
        let tail = chars.as_str();
        if let Some(c) = first {
            word.push_str(tail);
            if check(&word, len - 1) {
                return true;
            }
            word.truncate(at);
            if let Some(next) = chars.next() {
                word.push(next);
                word.push(c);
                word.push_str(chars.as_str());
                if check(&word, len) {
                    return true;
                }
                word.truncate(at);
            }
        }
        // For insertion and substitution, the next character lies between
        // the bounds' next characters where they share this prefix. Give up
        // conservatively on a broad alphabet rather than walk all Unicode.
        let next = |bound: &str| bound.strip_prefix(prefix)?.chars().next();
        let start = next(low).unwrap_or(char::MIN);
        let end = next(high).unwrap_or(char::MAX);
        if (end as u32).saturating_sub(start as u32) > 64 {
            return true;
        }
        for c in start..=end {
            word.push(c);
            word.push_str(rest);
            if check(&word, len + 1) {
                return true;
            }
            word.truncate(at + c.len_utf8());
            if first.is_some() {
                word.push_str(tail);
                if check(&word, len) {
                    return true;
                }
            }
            word.truncate(at);
        }
        if let Some(c) = first {
            word.push(c);
        }
    }
    false
}

/// A term one edit away from a query word, as the typo file lists it.
struct Neighbour {
    df: usize,
    offset: u64,
    /// Its dictionary block and name signature, in indexes that store them.
    block: Option<usize>,
    layers: u8,
    signature: Option<u64>,
}

#[derive(Clone)]
struct Candidate {
    entry: Entry,
    interpretation: usize,
    pre: f64,
    /// Known not to have a word that begins with the word being typed: its
    /// record would be read only to be turned down.
    doomed: bool,
}

impl Tables {
    /// Load the in-memory tables: about 40 MB of sparse indexes at planet
    /// scale, read in parallel.
    pub async fn load<S: Storage>(storage: &S) -> Result<Self, String> {
        // meta.json first: it says which dictionary to load.
        let meta: serde_json::Value = serde_json::from_slice(&storage.read_all("meta.json").await?)
            .map_err(|error| format!("meta.json: {error}"))?;
        let packed_records = crate::records::compressed(&meta)?;
        let split_search = meta["schema"] == SPLIT_SCHEMA;
        let postal_aliases = match meta.get("postal_aliases") {
            None => false,
            Some(v) if split_search && v == POSTAL_ALIASES => true,
            Some(_) => return Err("unsupported postal alias encoding".into()),
        };
        if split_search
            && (meta["suggestions"] != crate::suggest::VERSION
                || meta["fuzzy_row_bytes"] != FUZZY_WIDE_ROW_BYTES
                || meta["entry_bytes"] != ENTRY_BYTES)
        {
            return Err("incomplete or unsupported split index".into());
        }
        let inline_df = meta["inline_df"].as_u64().unwrap_or(0) as usize;
        // Index v9 keeps one form of words written several ways; the
        // tokenizer must read queries the same way.
        crate::text::set_one_form(meta["forms"].as_u64() == Some(2));
        let (dict_name, dict_index_name) = if inline_df > 0 {
            ("terms-inline.dict", "terms-inline.idx")
        } else {
            (DICT, "terms.idx")
        };
        // An older index may have its two large tables beside it in the
        // compact form, under other names (what `proto-tables` writes): then
        // those are read and nothing is converted.
        let beside = meta["tables"].as_str() != Some("steps")
            && matches!(
                futures_util::future::join(storage.size(CELLS_STEPS), storage.size(RECORDS_STEPS))
                    .await,
                (Ok(Some(_)), Ok(Some(_)))
            );
        let names = [
            dict_index_name,
            if beside { CELLS_STEPS } else { "cells.idx" },
            if beside { RECORDS_STEPS } else { "records.idx" },
            "areas.idx",
            "fuzzy.idx",
            "locality.idx",
        ];
        // All the filenames are known once meta.json has arrived. In particular,
        // neither the size checks nor the derived indexes need to wait for
        // the previous group to be decoded.
        let size_names = [dict_name, AREAS, FUZZY, LOCALITY, NUMBERS];
        let mut extras = Vec::new();
        if inline_df > 0 {
            extras.extend(["skips.bin", "areas.bloom", "common.terms"]);
        }
        let pointer_rows = meta["pointer_rows"].as_u64().unwrap_or(0);
        if pointer_rows > 0 {
            extras.push("pointers.idx");
        }
        let has_names = meta["name_pages"].as_u64().unwrap_or(0) > 0;
        if has_names {
            extras.push("names.idx");
        }
        let has_grid = split_search && meta["address_grid"] == crate::viewbox::GRID;
        if has_grid {
            extras.push(crate::viewbox::GRID);
        }
        let (files, sizes, extra) = futures_util::future::join3(
            join_all(names.iter().map(|name| storage.read_all(name))),
            join_all(size_names.iter().map(|name| storage.size(name))),
            join_all(extras.iter().map(|name| storage.read_all(name))),
        )
        .await;
        let mut extra = extra.into_iter();
        let mut files = files.into_iter();
        let mut next = || files.next().expect("one result per name");
        let keys = |raw: Vec<u8>| -> Vec<u64> {
            raw.chunks_exact(8)
                .map(|row| u64::from_le_bytes(row.try_into().unwrap()))
                .collect()
        };
        let dict_index = DictIndex::from_bytes(next()?)?;
        // The cell index and the record offsets: as steps (index v9 on), or
        // as the plain rows of the older indexes, turned into steps here.
        let raw_cells = next()?;
        let as_steps = beside || meta["tables"].as_str() == Some("steps");
        let (cell_codes, cell_docs) = match as_steps {
            true => {
                let (codes, docs) = crate::compact::split_cells(&raw_cells)
                    .ok_or("cells.idx is not a table of steps")?;
                (Steps::from_bytes(codes)?, Steps::from_bytes(docs)?)
            }
            false => {
                let word = |row: &[u8]| u64::from(u32::from_le_bytes(row.try_into().unwrap()));
                (
                    Steps::from_values(raw_cells.chunks_exact(8).map(|row| word(&row[..4])))?,
                    Steps::from_values(raw_cells.chunks_exact(8).map(|row| word(&row[4..])))?,
                )
            }
        };
        drop(raw_cells);
        let raw_offsets = next()?;
        let record_offsets = if as_steps {
            Steps::from_bytes(&raw_offsets)?
        } else {
            Steps::from_values(
                raw_offsets
                    .chunks_exact(8)
                    .map(|row| u64::from_le_bytes(row.try_into().unwrap())),
            )?
        };
        drop(raw_offsets);
        let areas_index = keys(next()?);
        let fuzzy_index = keys(next()?);
        let locality_index = keys(next()?);
        // The derived files, present when the inline dictionary is.
        let (mut skip_offsets, mut skip_starts, mut skip_values) =
            (Vec::new(), Vec::new(), Vec::new());
        let mut area_bloom = Vec::new();
        let mut common = HashSet::new();
        if inline_df > 0 {
            let raw = extra.next().expect("three results")?;
            let count = u32::from_le_bytes(raw[..4].try_into().unwrap()) as usize;
            let (offsets, rest) = raw[4..].split_at(count * 8);
            let (starts, values) = rest.split_at((count + 1) * 4);
            let words = |raw: &[u8]| -> Vec<u32> {
                raw.chunks_exact(4)
                    .map(|row| u32::from_le_bytes(row.try_into().unwrap()))
                    .collect()
            };
            skip_offsets = keys(offsets.to_vec());
            skip_starts = words(starts);
            skip_values = words(values);
            area_bloom = extra.next().expect("three results")?;
            common = String::from_utf8_lossy(&extra.next().expect("three results")?)
                .lines()
                .map(str::to_string)
                .collect();
        }
        let pointer_index: Vec<u32> = if pointer_rows > 0 {
            extra
                .next()
                .expect("pointer index")?
                .chunks_exact(4)
                .map(|row| u32::from_le_bytes(row.try_into().unwrap()))
                .collect()
        } else {
            Vec::new()
        };
        let name_index: Vec<u64> = if has_names {
            extra
                .next()
                .expect("name index")?
                .chunks_exact(8)
                .map(|row| u64::from_le_bytes(row.try_into().unwrap()))
                .collect()
        } else {
            Vec::new()
        };
        let address_grid = if has_grid {
            let grid = extra.next().expect("address grid")?;
            if grid.len() != crate::viewbox::GRID_BYTES {
                return Err("invalid address grid".into());
            }
            grid
        } else {
            Vec::new()
        };
        let size = |at: usize| -> Result<u64, String> {
            sizes[at]
                .clone()?
                .ok_or_else(|| "an index file is missing".to_string())
        };
        Ok(Self {
            dict_index,
            packed_records,
            split_search,
            postal_aliases,
            address_grid,
            dict_len: size(0)?,
            cell_codes,
            cell_docs,
            record_offsets,
            record_count: meta["records"].as_u64().unwrap_or(0) as u32,
            areas_index,
            areas_len: size(1)?,
            fuzzy_index,
            fuzzy_len: size(2)?,
            prefix_continuations: meta["prefix_continuations"].as_bool().unwrap_or(false),
            fuzzy_row_bytes: meta["fuzzy_row_bytes"]
                .as_u64()
                .map_or(FUZZY_ROW_BYTES, |bytes| bytes as usize),
            locality_index,
            locality_len: size(3)?,
            has_numbers: sizes[4].clone()?.is_some(),
            numbers_newer: meta["numbers"].as_u64() == Some(2),
            inline_df,
            skip_offsets,
            skip_starts,
            skip_values,
            area_bloom,
            common,
            pointer_index,
            pointer_rows,
            name_index,
            suggestions: meta
                .get("suggestions")
                .map(|_| crate::suggest::Cache::default()),
        })
    }
}

impl<S: Storage> Index<S> {
    pub fn new(storage: S, tables: Rc<Tables>) -> Self {
        Self {
            storage,
            tables,
            failure: RefCell::new(None),
            in_flight: Cell::new(0),
            rounds: Cell::new(0),
            read_trace: RefCell::new(None),
            reads: Cell::new(0),
            bytes: Cell::new(0),
            breakdown: RefCell::new(BTreeMap::new()),
            list_cache: RefCell::new(HashMap::new()),
            dict_cache: RefCell::new(HashMap::new()),
            neighbours: RefCell::new(HashMap::new()),
            area_cache: RefCell::new(HashMap::new()),
            area_rows: RefCell::new(HashMap::new()),
            number_cache: RefCell::new(HashMap::new()),
            numbers_used: RefCell::new(HashSet::new()),
            typed_codes: RefCell::new(Vec::new()),
            record_reads: Cell::new(0),
            mode_record_reads: Cell::new(0),
            record_blocks: RefCell::new(HashMap::new()),
            record_ahead: Cell::new(RECORD_AHEAD),
            record_ahead_strict: Cell::new(false),
            numbers_ahead: Cell::new(true),
            numbers_first: Cell::new(0),
            together: Cell::new(true),
            names_on: Cell::new(true),
            completions: Cell::new(1),
            ordinals_on: Cell::new(true),
            stand_in_on: Cell::new(true),
            written_on: Cell::new(true),
            empty_retry_on: Cell::new(true),
            joined_on: Cell::new(false),
            joined_pass: Cell::new(false),
            window_space: Cell::new(0),
            typing_power: Cell::new(TYPING_POWER),
            typing_cover: Cell::new(0.0),
            give_up: Cell::new(0),
            stop: RefCell::new(None),
            stopped: Cell::new(false),
            pass_reads: RefCell::new(Vec::new()),
            name_answer: Cell::new(false),
            given_lines: RefCell::new(HashMap::new()),
        }
    }

    pub async fn open(storage: S) -> Result<Self, String> {
        let tables = Rc::new(Tables::load(&storage).await?);
        Ok(Self::new(storage, tables))
    }

    /// Overrides `RECORD_AHEAD` for this index's queries.
    pub fn set_record_ahead(&self, finalists: usize, strict_too: bool) {
        self.record_ahead.set(finalists);
        self.record_ahead_strict.set(strict_too);
    }

    /// Turns reading house numbers alongside records off or on.
    pub fn set_numbers_ahead(&self, on: bool) {
        self.numbers_ahead.set(on);
    }

    /// Whether the query just run was answered from the name table.
    pub fn name_answer(&self) -> bool {
        self.name_answer.get()
    }

    /// `gone` is asked before every storage read, pass and batch of
    /// scoring. Once it says true the query starts nothing more: reads
    /// already under way finish (another request may be waiting for the
    /// same one), new ones come back empty, and `search` says `STOPPED`.
    pub fn set_stop(&self, gone: impl Fn() -> bool + 'static) {
        *self.stop.borrow_mut() = Some(Box::new(gone));
    }

    /// Whether the query was stopped because nobody waited for it.
    pub fn was_stopped(&self) -> bool {
        self.stopped.get()
    }

    fn stopping(&self) -> bool {
        if !self.stopped.get() && self.stop.borrow().as_ref().is_some_and(|gone| gone()) {
            self.stopped.set(true);
        }
        self.stopped.get()
    }

    pub fn set_give_up(&self, reads: u64) {
        self.give_up.set(reads);
    }

    /// Reads made when each pass of the last query began, then its total.
    pub fn pass_reads(&self) -> Vec<u64> {
        self.pass_reads.borrow().clone()
    }

    pub fn set_ordinals(&self, on: bool) {
        self.ordinals_on.set(on);
    }

    pub fn set_typing_order(&self, power: f64, cover: f64) {
        self.typing_power.set(power);
        self.typing_cover.set(cover);
    }

    pub fn set_empty_retry(&self, on: bool) {
        self.empty_retry_on.set(on);
    }

    pub fn set_joined(&self, on: bool) {
        self.joined_on.set(on);
    }

    pub fn set_written(&self, on: bool) {
        self.written_on.set(on);
    }

    pub fn set_together(&self, on: bool) {
        self.together.set(on);
    }

    pub fn set_numbers_first(&self, streets: usize) {
        self.numbers_first.set(streets);
    }

    pub fn set_stand_in(&self, on: bool) {
        self.stand_in_on.set(on);
    }

    pub fn set_completions(&self, level: u8) {
        self.completions.set(level);
    }

    /// Only releases with the optional suggestion side table opt in.
    pub fn tiered(&self, autocomplete: bool) -> bool {
        autocomplete && self.tables.suggestions.is_some()
    }

    pub fn set_names(&self, on: bool) {
        self.names_on.set(on);
    }

    /// The name table's records for a query that is exactly these tokens.
    async fn named(&self, tokens: &[String]) -> Vec<String> {
        let index = &self.tables.name_index;
        if index.is_empty() || tokens.is_empty() {
            return Vec::new();
        }
        let key = crate::text::hash64(&tokens.join(" "));
        let first = index
            .partition_point(|start| *start < key)
            .saturating_sub(1);
        let mut last = first;
        while last + 1 < index.len() && index[last + 1] <= key {
            last += 1;
        }
        let raw = self
            .read_at(
                "names",
                NAMES,
                first as u64 * NAME_PAGE as u64,
                (last - first + 1) * NAME_PAGE,
            )
            .await;
        let mut lines = Vec::new();
        for page in raw.chunks(NAME_PAGE) {
            let mut at = 0;
            while at + 10 <= page.len() {
                let length = usize::from(u16::from_le_bytes([page[at + 8], page[at + 9]]));
                if length == 0 || at + 10 + length > page.len() {
                    break;
                }
                if u64::from_le_bytes(page[at..at + 8].try_into().unwrap()) == key {
                    lines.push(
                        String::from_utf8_lossy(&page[at + 10..at + 10 + length]).into_owned(),
                    );
                }
                at += 10 + length;
            }
        }
        lines
    }

    pub fn storage(&self) -> &S {
        &self.storage
    }

    pub fn tables(&self) -> Rc<Tables> {
        Rc::clone(&self.tables)
    }

    /// Storage reads and bytes since the last call.
    pub fn take_stats(&self) -> (u64, u64) {
        (self.reads.replace(0), self.bytes.replace(0))
    }

    /// Storage round trips since the last call: reads that started while
    /// no other was in flight.
    /// Keep a list of every read from now on (a measurement, not for
    /// serving).
    pub fn trace_reads(&self) {
        *self.read_trace.borrow_mut() = Some(Vec::new());
    }

    pub fn take_read_trace(&self) -> Vec<(u64, String, u64, usize)> {
        self.read_trace.borrow_mut().take().unwrap_or_default()
    }

    pub fn take_rounds(&self) -> u64 {
        self.rounds.replace(0)
    }

    /// Reads and bytes by kind since the last call.
    pub fn take_breakdown(&self) -> BTreeMap<String, (u64, u64)> {
        std::mem::take(&mut *self.breakdown.borrow_mut())
    }

    fn charge(&self, what: &str, bytes: usize) {
        self.reads.set(self.reads.get() + 1);
        self.bytes.set(self.bytes.get() + bytes as u64);
        let mut breakdown = self.breakdown.borrow_mut();
        let slot = breakdown.entry(what.to_string()).or_default();
        slot.0 += 1;
        slot.1 += bytes as u64;
    }

    /// A range of a file. A failed read is remembered and comes back empty,
    /// which every parser here reads as "nothing there"; `search` then
    /// reports the failure instead of the results.
    async fn read_at(&self, what: &str, file: &str, offset: u64, length: usize) -> Vec<u8> {
        if self.stopping() {
            return Vec::new();
        }
        self.charge(what, length);
        if self.in_flight.get() == 0 {
            self.rounds.set(self.rounds.get() + 1);
        }
        if let Some(trace) = self.read_trace.borrow_mut().as_mut() {
            trace.push((self.rounds.get(), what.to_string(), offset, length));
        }
        self.in_flight.set(self.in_flight.get() + 1);
        let result = crate::records::read(
            &self.storage,
            file,
            offset,
            length,
            self.tables.packed_records,
        )
        .await;
        self.in_flight.set(self.in_flight.get() - 1);
        match result {
            // Record reads validate the physical length before decoding.
            Ok(bytes) if file == RECORDS || bytes.len() == length => bytes,
            Ok(bytes) => {
                self.fail(format!("{file}: short read ({} of {length})", bytes.len()));
                Vec::new()
            }
            Err(error) => {
                self.fail(format!("{file}: {error}"));
                Vec::new()
            }
        }
    }

    fn fail(&self, message: String) {
        self.failure.borrow_mut().get_or_insert(message);
    }

    // ---- dictionary -----------------------------------------------------

    async fn dict_block(&self, block: usize) -> Vec<(String, TermLayout, Option<Rc<Vec<Entry>>>)> {
        let index = &self.tables.dict_index;
        let start = index.offset(block);
        let end = if block + 1 < index.len() {
            index.offset(block + 1)
        } else {
            self.tables.dict_len
        };
        let raw = self
            .read_at(
                "dict",
                self.tables.dict_file(),
                start,
                (end - start) as usize,
            )
            .await;
        let mut terms = Vec::with_capacity(DICT_BLOCK_TERMS);
        let mut at = 0;
        while at < raw.len() {
            let length = u16::from_le_bytes(raw[at..at + 2].try_into().unwrap()) as usize;
            let term = String::from_utf8_lossy(&raw[at + 2..at + 2 + length]).into_owned();
            at += 2 + length;
            let df = u32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as usize;
            let offset = u64::from_le_bytes(raw[at + 4..at + 12].try_into().unwrap());
            at += 12;
            // A short list follows its term in the inline dictionary.
            let inline = (df <= self.tables.inline_df).then(|| {
                let list = &raw[at..at + df * ENTRY_BYTES];
                at += list.len();
                Rc::new(list.chunks_exact(ENTRY_BYTES).map(Entry::decode).collect())
            });
            terms.push((term, TermLayout { df, offset }, inline));
        }
        terms
    }

    fn block_of(&self, term: &str) -> Option<usize> {
        // The sparse block index (about 2 MB at planet scale) is small enough
        // for a Worker to hold in memory after first use, as it does the
        // router today, so only the block read itself is charged.
        self.tables.dict_index.block_of(term)
    }

    /// Name signatures of the words that begin with `prefix`, from the
    /// sorted dictionary; `None` when they are too many to tell records
    /// apart by, or the prefix is too short.
    async fn completions(&self, prefix: &str) -> Option<Vec<u64>> {
        if self.completions.get() == 0 || prefix.chars().count() < COMPLETION_MIN_LETTERS {
            return None;
        }
        let index = &self.tables.dict_index;
        let first = self.block_of(prefix).unwrap_or(0);
        // Blocks after the first hold such words only if they start with one.
        let more = (first + 1..index.len())
            .take(COMPLETION_BLOCKS)
            .take_while(|block| index.term(*block).starts_with(prefix))
            .count();
        if more >= COMPLETION_BLOCKS {
            return None;
        }
        let blocks = join_all((first..=first + more).map(|block| self.block_terms(block))).await;
        let mut signatures: Vec<u64> = Vec::new();
        for (term, _, _) in blocks.iter().flat_map(|terms| terms.iter()) {
            if term.starts_with(prefix) {
                let bits = signature_bits(term);
                if !signatures.contains(&bits) {
                    signatures.push(bits);
                }
            }
        }
        (signatures.len() <= COMPLETION_TERMS).then_some(signatures)
    }

    /// The lists of the words that begin with `prefix`: every record in them
    /// has such a word, where the three-letter list only says "moz". `None`
    /// when the prefix is too short or begins too many words.
    async fn completion_lists(&self, prefix: &str) -> Option<(Vec<TermLayout>, Vec<u64>)> {
        if self.completions.get() == 0 || prefix.chars().count() < COMPLETION_MIN_LETTERS {
            return None;
        }
        let index = &self.tables.dict_index;
        let first = self.block_of(prefix).unwrap_or(0);
        let more = (first + 1..index.len())
            .take(COMPLETION_RANGE_BLOCKS)
            .take_while(|block| index.term(*block).starts_with(prefix))
            .count();
        if more >= COMPLETION_RANGE_BLOCKS {
            return None;
        }
        let blocks = join_all((first..=first + more).map(|block| self.block_terms(block))).await;
        let mut lists: Vec<TermLayout> = Vec::new();
        let mut long: Vec<(TermLayout, u64)> = Vec::new();
        for (term, layout, inline) in blocks.iter().flat_map(|terms| terms.iter()) {
            if !term.starts_with(prefix) || !is_word_term(term) {
                continue;
            }
            match inline {
                Some(entries) => {
                    self.list_cache
                        .borrow_mut()
                        .entry((layout.offset, 0))
                        .or_insert_with(|| Rc::new(Mutex::new(Some(Rc::clone(entries)))));
                    lists.push(*layout);
                }
                None => long.push((*layout, signature_bits(term))),
            }
        }
        long.sort_by_key(|(list, _)| std::cmp::Reverse(list.df));
        // The signatures of the long lists left unread: a record with one
        // of those may still have such a word.
        let unread = long
            .iter()
            .skip(COMPLETION_LISTS)
            .map(|(_, bits)| *bits)
            .collect();
        lists.extend(
            long.into_iter()
                .take(COMPLETION_LISTS)
                .map(|(list, _)| list),
        );
        Some((lists, unread))
    }

    /// A dictionary block's terms, read once per query.
    async fn block_terms(
        &self,
        block: usize,
    ) -> Rc<Vec<(String, TermLayout, Option<Rc<Vec<Entry>>>)>> {
        let slot = Rc::clone(self.dict_cache.borrow_mut().entry(block).or_default());
        let mut held = slot.lock().await;
        if held.is_none() {
            *held = Some(Rc::new(self.dict_block(block).await));
        }
        Rc::clone(held.as_ref().expect("just filled"))
    }

    async fn lookup(&self, term: &str) -> Option<TermLayout> {
        let block = self.block_of(term)?;
        let terms = self.block_terms(block).await;
        let (_, layout, inline) = terms.iter().find(|(candidate, _, _)| candidate == term)?;
        if let Some(entries) = inline {
            // The list came with the term: it never needs its own read.
            self.list_cache
                .borrow_mut()
                .entry((layout.offset, 0))
                .or_insert_with(|| Rc::new(Mutex::new(Some(Rc::clone(entries)))));
        }
        Some(*layout)
    }

    /// Rows of a sorted fixed-width directory whose 8-byte key equals `key`.
    /// One page read, two when the key's rows straddle a page boundary.
    #[allow(clippy::too_many_arguments)]
    async fn directory_rows(
        &self,
        what: &str,
        file: &str,
        file_len: u64,
        index: &[u64],
        row_bytes: usize,
        key: u64,
        max_pages: usize,
    ) -> Vec<Vec<u8>> {
        let mut rows = Vec::new();
        let mut page = index
            .partition_point(|first| *first < key)
            .saturating_sub(1);
        let last = page.saturating_add(max_pages);
        while page < index.len() && page < last && index[page] <= key {
            // In 64 bits: a Worker's usize is 32, and the typo file of a
            // planet index is past 4 GiB.
            let page_bytes = (DIRECTORY_PAGE_ROWS * row_bytes) as u64;
            let offset = page as u64 * page_bytes;
            let length = file_len.saturating_sub(offset).min(page_bytes) as usize;
            let raw = self.read_at(what, file, offset, length).await;
            rows.extend(
                raw.chunks_exact(row_bytes)
                    .filter(|row| u64::from_le_bytes(row[..8].try_into().unwrap()) == key)
                    .map(<[u8]>::to_vec),
            );
            page += 1;
        }
        rows
    }

    /// The terms within one edit of `token`, from the typo file.
    async fn neighbours(&self, token: &str) -> Rc<Vec<Neighbour>> {
        let slot = Rc::clone(
            self.neighbours
                .borrow_mut()
                .entry(token.to_owned())
                .or_default(),
        );
        let mut held = slot.lock().await;
        if held.is_none() {
            *held = Some(Rc::new(self.read_neighbours(token).await));
        }
        Rc::clone(held.as_ref().expect("just filled"))
    }

    async fn read_neighbours(&self, token: &str) -> Vec<Neighbour> {
        let width = self.tables.fuzzy_row_bytes;
        // One page per deletion key, all at once.
        let pages = join_all(deletion_keys(token).into_iter().map(|key| {
            self.directory_rows(
                "fuzzy",
                FUZZY,
                self.tables.fuzzy_len,
                &self.tables.fuzzy_index,
                width,
                key,
                usize::MAX,
            )
        }))
        .await;
        let mut found: Vec<Neighbour> = Vec::new();
        for row in pages.into_iter().flatten() {
            let offset = u64::from_le_bytes(row[12..20].try_into().unwrap());
            if found.iter().any(|other| other.offset == offset) {
                continue;
            }
            let block = (width >= FUZZY_WIDE_ROW_BYTES)
                .then(|| u32::from_le_bytes(row[20..24].try_into().unwrap()));
            let (block, layers) = match block {
                Some(packed) if self.tables.split_search => (
                    Some((packed & FUZZY_BLOCK_MASK) as usize),
                    (packed >> 24) as u8,
                ),
                _ => (block.map(|n| n as usize), u8::MAX),
            };
            found.push(Neighbour {
                df: u32::from_le_bytes(row[8..12].try_into().unwrap()) as usize,
                offset,
                block,
                layers,
                signature: (width >= FUZZY_WIDE_ROW_BYTES)
                    .then(|| u64::from_le_bytes(row[24..32].try_into().unwrap())),
            });
        }
        found
    }

    /// Name signatures of the terms within one edit of `token`, or `None`
    /// if this index's typo file does not hold them.
    async fn neighbour_signatures(&self, token: &str) -> Option<Vec<u64>> {
        self.neighbours(token)
            .await
            .iter()
            .map(|neighbour| neighbour.signature)
            .collect()
    }

    /// Posting lists of terms within one edit of `token`, shortest first.
    async fn fuzzy_lists(
        &self,
        token: &str,
        own: Option<TermLayout>,
        layers: u8,
    ) -> Vec<TermLayout> {
        let neighbours = self.neighbours(token).await;
        let mut near: Vec<_> = neighbours
            .iter()
            .filter(|neighbour| own.is_none_or(|layout| layout.offset != neighbour.offset))
            .collect();
        near.sort_by_key(|neighbour| neighbour.df);
        let mut lists: Vec<TermLayout> = Vec::new();
        // The rare ones, when the typo file says where each is in the
        // dictionary: their short lists sit beside them there, so dozens
        // cost one call to the lookup object rather than a read each.
        let inline_df = self.tables.inline_df;
        let mut blocks: Vec<usize> = Vec::new();
        // When the rare words one edit
        // away fill more dictionary blocks than are read, the commoner of
        // them first: a word in eighteen names is likelier meant than one
        // in a single name.
        if typo_common_first_trial() {
            for neighbour in near.iter().rev() {
                if let Some(block) = neighbour.block {
                    if neighbour.df <= inline_df
                        && !blocks.contains(&block)
                        && blocks.len() < FUZZY_BLOCKS
                    {
                        blocks.push(block);
                    }
                }
            }
        }
        near.retain(|neighbour| match neighbour.block {
            Some(block) if neighbour.df <= inline_df => {
                if !typo_common_first_trial()
                    && !blocks.contains(&block)
                    && blocks.len() < FUZZY_BLOCKS
                {
                    blocks.push(block);
                }
                false
            }
            _ => true,
        });
        // Prune only after the block budget has been applied so the same
        // set of terms can contribute to scoring.
        // Every word of 4..=24 characters one edit away shares a deletion
        // key. Other lengths have no row and must be considered separately.
        let mut signatures: HashMap<usize, Vec<u64>> = HashMap::new();
        for n in neighbours
            .iter()
            .filter(|n| n.df <= inline_df && n.layers & layers != 0)
        {
            if let (Some(block), Some(bits)) = (n.block, n.signature) {
                signatures.entry(block).or_default().push(bits);
            }
        }
        let dict = &self.tables.dict_index;
        blocks.retain(|&block| {
            block + 1 >= dict.len()
                || may_have_neighbour(
                    token,
                    dict.term(block),
                    dict.term(block + 1),
                    signatures.get(&block).map_or(&[], Vec::as_slice),
                )
        });
        for terms in join_all(blocks.into_iter().map(|block| self.block_terms(block))).await {
            for (term, layout, inline) in terms.iter() {
                let Some(entries) = inline else {
                    continue;
                };
                if term != token
                    && is_word_term(term)
                    && edit_distance_within(token, term, 1).is_some()
                    && !lists.iter().any(|list| list.offset == layout.offset)
                {
                    self.list_cache
                        .borrow_mut()
                        .entry((layout.offset, 0))
                        .or_insert_with(|| Rc::new(Mutex::new(Some(Rc::clone(entries)))));
                    lists.push(*layout);
                }
            }
        }
        // Of the rest, the rarest are cheap to read, but the word that was
        // meant is more often a common one ("bircks" for "bricks") with
        // dozens of rarer spellings in front of it: take from both ends.
        // A long list is read only near the place the query names, or its
        // most prominent entries, like any other long list.
        let mut rest: Vec<TermLayout> = near
            .iter()
            .map(|neighbour| TermLayout {
                df: neighbour.df,
                offset: neighbour.offset,
            })
            .collect();
        let common = rest.split_off(rest.len().saturating_sub(FUZZY_COMMON_LISTS));
        rest.retain(|list| list.df <= SMALL_LIST);
        rest.truncate(FUZZY_LISTS);
        lists.extend(rest);
        lists.extend(common);
        lists
    }

    /// Centres (longitude, latitude) of the largest clusters of records whose
    /// locality is exactly these tokens.
    async fn locality_points(&self, tokens: &[String]) -> Vec<(f64, f64)> {
        let key = locality_key(tokens);
        self.directory_rows(
            "locality",
            LOCALITY,
            self.tables.locality_len,
            &self.tables.locality_index,
            LOCALITY_ROW_BYTES,
            key,
            usize::MAX,
        )
        .await
        .iter()
        .take(LOCALITY_WINDOWS)
        .map(|row| {
            let entry = Entry {
                lat_q: u32::from_le_bytes(row[8..12].try_into().unwrap()),
                lon_q: u32::from_le_bytes(row[12..16].try_into().unwrap()),
                ..Entry::default()
            };
            (entry.lon(), entry.lat())
        })
        .collect()
    }

    // ---- postings -------------------------------------------------------

    async fn read_entries(&self, what: &str, offset: u64, count: usize) -> Vec<Entry> {
        if count == 0 {
            return Vec::new();
        }
        self.read_at(what, POSTINGS, offset, count * ENTRY_BYTES)
            .await
            .chunks_exact(ENTRY_BYTES)
            .map(Entry::decode)
            .collect()
    }

    fn cell_range(&self, code: u32) -> Option<(u32, u32)> {
        let tables = &self.tables;
        let at = tables.cell_codes.find(u64::from(code)).ok()?;
        let first = tables.cell_docs.get(at) as u32;
        let end = if at + 1 < tables.cell_docs.len() {
            tables.cell_docs.get(at + 1) as u32
        } else {
            tables.record_count
        };
        Some((first, end))
    }

    /// Entries of a long list at a spot, reading only the chunks its cells
    /// touch. Near a point: widen a square of cells until enough entries pass
    /// `accept`. Within a box: the box's cells, once.
    async fn window(
        &self,
        layout: &TermLayout,
        spot: Spot,
        accept: &dyn Fn(&Entry) -> bool,
        max_radius: i64,
    ) -> Vec<Entry> {
        let read: Vec<u32>;
        let skip: &[u32] = match self.tables.skip_table(layout) {
            Some(table) => table,
            None => {
                read = self
                    .read_at("skip", POSTINGS, layout.skip_offset(), layout.chunks() * 4)
                    .await
                    .chunks_exact(4)
                    .map(|row| u32::from_le_bytes(row.try_into().unwrap()))
                    .collect();
                &read
            }
        };
        let side = 1i64 << CELL_BITS;
        // Describe each ring by its bounds. Materializing all 16,641
        // cells per window across concurrent typo candidates kept large
        // buffers alive even when the first ring was enough.
        let mut bounds = Vec::new();
        let spot = match spot {
            Spot::Within([xmin, ymin, xmax, ymax]) => {
                let (x0, y0) = cell_xy(ymin, xmin);
                let (x1, y1) = cell_xy(ymax, xmax);
                let (x0, y0, x1, y1) = (i64::from(x0), i64::from(y0), i64::from(x1), i64::from(y1));
                let x1 = if xmin > xmax { x1 + side } else { x1 };
                if x1 - x0 < BOX_MAX_CELLS && y1 - y0 < BOX_MAX_CELLS && x1 >= x0 {
                    bounds.push((x0, x1, y0, y1, None));
                    spot
                } else {
                    Spot::Near((xmin + xmax) / 2.0, (ymin + ymax) / 2.0)
                }
            }
            near @ Spot::Near(..) => near,
        };
        if let Spot::Near(lon, lat) = spot {
            let (cx, cy) = cell_xy(lat, lon);
            let (cx, cy) = (i64::from(cx), i64::from(cy));
            let mut previous = None;
            for radius in WINDOW_RADII.into_iter().filter(|r| *r <= max_radius) {
                bounds.push((cx - radius, cx + radius, cy - radius, cy + radius, previous));
                previous = Some((cx, cy, radius));
            }
        }
        let mut loaded = HashSet::new();
        let mut entries = Vec::new();
        let mut passing = 0;
        for (x0, x1, y0, y1, inner) in bounds {
            let mut wanted: Vec<usize> = Vec::new();
            for y in y0.max(0)..=y1.min(side - 1) {
                for x in x0..=x1 {
                    if inner.is_some_and(|(cx, cy, r)| (x - cx).abs() <= r && (y - cy).abs() <= r) {
                        continue;
                    }
                    let code = cell_code(x.rem_euclid(side) as u32, y as u32);
                    let Some((first, end)) = self.cell_range(code) else {
                        continue;
                    };
                    let low = skip.partition_point(|doc| *doc <= first).saturating_sub(1);
                    let high = skip.partition_point(|doc| *doc < end).saturating_sub(1);
                    wanted.extend((low..=high).filter(|chunk| !loaded.contains(chunk)));
                }
            }
            wanted.sort_unstable();
            wanted.dedup();
            // Runs of adjacent chunks, each one read; the runs of a ring are
            // read together.
            let mut runs: Vec<(usize, usize)> = Vec::new();
            let mut planned = loaded.len();
            let mut at = 0;
            while at < wanted.len() && planned < WINDOW_MAX_CHUNKS {
                let mut end = at + 1;
                while end < wanted.len()
                    && wanted[end] == wanted[end - 1] + 1
                    && planned + (end - at) < WINDOW_MAX_CHUNKS
                {
                    end += 1;
                }
                planned += end - at;
                runs.push((at, end));
                at = end;
            }
            let reads = join_all(runs.iter().map(|&(at, end)| {
                let first_entry = wanted[at] * CHUNK_ENTRIES;
                let count = ((wanted[end - 1] + 1) * CHUNK_ENTRIES).min(layout.df) - first_entry;
                self.read_entries(
                    "chunk",
                    layout.entries_offset() + first_entry as u64 * ENTRY_BYTES as u64,
                    count,
                )
            }))
            .await;
            // Keep a single copy of each run. The caller caches the
            // complete window for readings that have a different filter.
            let old_len = entries.len();
            let additional = reads.iter().map(Vec::len).sum();
            entries.reserve_exact(additional);
            for (&(at, end), run) in runs.iter().zip(reads) {
                loaded.extend(wanted[at..end].iter().copied());
                entries.extend(run);
            }
            if !matches!(spot, Spot::Near(..)) || loaded.len() >= WINDOW_MAX_CHUNKS {
                break;
            }
            passing += entries[old_len..]
                .iter()
                .filter(|entry| accept(entry))
                .count();
            if passing >= WINDOW_WANT {
                break;
            }
        }
        entries
    }

    /// The driver list's entries for this query: whole for short lists; for
    /// long ones a geographic window around each given point, or the
    /// top-by-prominence list when there is no point. Read once per query and
    /// reused across interpretations.
    async fn gather(
        &self,
        layout: &TermLayout,
        points: &[Spot],
        accept: &dyn Fn(&Entry) -> bool,
        max_radius: i64,
        top_only: bool,
    ) -> Vec<Entry> {
        let whole = layout.df <= SMALL_LIST
            || (points.is_empty() && !top_only && layout.df <= FULL_READ_MAX);
        // (cache key, where to read)
        let mut parts: Vec<(u64, Option<Spot>)> = Vec::new();
        if whole {
            parts.push((0, None));
        } else if points.is_empty() {
            parts.push((1, None));
        } else {
            for spot in points {
                let key = match *spot {
                    Spot::Near(lon, lat) => 2 + morton(lat, lon),
                    Spot::Within([xmin, ymin, xmax, ymax]) => {
                        let lon = if xmin > xmax {
                            (xmin + xmax) / 2.0 + 180.0
                        } else {
                            (xmin + xmax) / 2.0
                        };
                        (1 << 60)
                            + morton(
                                (ymin + ymax) / 2.0,
                                if lon > 180.0 { lon - 360.0 } else { lon },
                            )
                    }
                };
                parts.push((key, Some(*spot)));
            }
        }
        // The parts are independent: read them together.
        let lists = join_all(parts.into_iter().map(|(key, spot)| async move {
            let slot = Rc::clone(
                self.list_cache
                    .borrow_mut()
                    .entry((
                        layout.offset,
                        // Whole lists and top lists do not depend on the
                        // filter (and short lists come with their word,
                        // already under key 0).
                        if key < 2 {
                            key
                        } else {
                            key | self.window_space.get()
                        },
                    ))
                    .or_default(),
            );
            let mut held = slot.lock().await;
            if held.is_none() {
                let read = match (key, spot) {
                    (_, Some(spot)) => self.window(layout, spot, accept, max_radius).await,
                    (0, None) => {
                        self.read_entries("whole", layout.entries_offset(), layout.df)
                            .await
                    }
                    (_, None) => {
                        self.read_entries("top", layout.top_offset(), layout.top_entries())
                            .await
                    }
                };
                *held = Some(Rc::new(read));
            }
            Rc::clone(held.as_ref().expect("just filled"))
        }))
        .await;
        let mut out: Vec<Entry> = Vec::new();
        for entries in lists {
            out.extend(entries.iter().filter(|entry| accept(entry)).copied());
        }
        out
    }

    // ---- records --------------------------------------------------------

    async fn fetch_records(&self, docs: &[u32]) -> HashMap<u32, String> {
        if !self.given_lines.borrow().is_empty() {
            return docs
                .iter()
                .filter_map(|doc| Some((*doc, self.given_lines.borrow().get(doc)?.clone())))
                .collect();
        }
        let mut blocks: Vec<u32> = docs.iter().map(|doc| doc / RECORD_BLOCK as u32).collect();
        blocks.sort_unstable();
        blocks.dedup();
        // A query that verifies nothing would otherwise read every finalist
        // of every mode: stop at the budget instead.
        let allowed = (RECORD_BUDGET.saturating_sub(self.record_reads.get()))
            .min(MODE_RECORD_BUDGET.saturating_sub(self.mode_record_reads.get()));
        blocks.truncate(allowed);
        self.record_reads
            .set(self.record_reads.get() + blocks.len());
        self.mode_record_reads
            .set(self.mode_record_reads.get() + blocks.len());
        let raws = self.record_blocks_of(&blocks).await;
        let mut lines: HashMap<u32, String> = HashMap::new();
        for (block, raw) in blocks.into_iter().zip(raws) {
            let text = String::from_utf8_lossy(&raw);
            for (index, line) in text.lines().enumerate() {
                let doc = block * RECORD_BLOCK as u32 + index as u32;
                if docs.contains(&doc) {
                    lines.insert(doc, line.to_string());
                }
            }
        }
        lines
    }

    /// These record blocks, read together unless this query already holds them.
    async fn record_blocks_of(&self, blocks: &[u32]) -> Vec<Rc<Vec<u8>>> {
        let missing: Vec<u32> = blocks
            .iter()
            .copied()
            .filter(|block| !self.record_blocks.borrow().contains_key(block))
            .collect();
        let raws = join_all(missing.iter().map(|&block| {
            let start = self.tables.record_offsets.get(block as usize);
            let end = self.tables.record_offsets.get(block as usize + 1);
            self.read_at("record", RECORDS, start, (end - start) as usize)
        }))
        .await;
        let mut held = self.record_blocks.borrow_mut();
        for (block, raw) in missing.into_iter().zip(raws) {
            held.insert(block, Rc::new(raw));
        }
        blocks.iter().map(|block| Rc::clone(&held[block])).collect()
    }

    /// Reads the house-number blocks the first batch will ask for while its
    /// records are still on their way, using `pointers.bin` instead of the
    /// pointer inside each street's record. Only fills the cache: which
    /// blocks count against `NUMBER_BLOCKS` is decided later, as before.
    async fn read_numbers_ahead(
        &self,
        batch: &[Candidate],
        interpretations: &[Interpretation],
        query: &Query<'_>,
    ) {
        if self.tables.pointer_rows == 0 || !self.tables.has_numbers || !self.numbers_ahead.get() {
            return;
        }
        let docs: Vec<u32> = batch
            .iter()
            .filter(|candidate| {
                interpretations[candidate.interpretation].number.is_some()
                    && !self.outside_block(candidate, query)
            })
            .map(|candidate| candidate.entry.doc)
            .collect();
        if docs.is_empty() {
            return;
        }
        let page_of = |doc: u32| {
            self.tables
                .pointer_index
                .partition_point(|&first| first <= doc)
                .checked_sub(1)
        };
        let mut pages: Vec<usize> = docs.iter().filter_map(|&doc| page_of(doc)).collect();
        pages.sort_unstable();
        pages.dedup();
        let page_bytes = (POINTER_PAGE_ROWS * POINTER_ROW) as u64;
        let total = self.tables.pointer_rows * POINTER_ROW as u64;
        let raws = join_all(pages.iter().map(|&page| {
            let offset = page as u64 * page_bytes;
            self.read_at(
                "pointer",
                POINTERS,
                offset,
                page_bytes.min(total - offset) as usize,
            )
        }))
        .await;
        let room = NUMBER_BLOCKS.saturating_sub(self.numbers_used.borrow().len());
        let mut blocks: Vec<(u64, usize)> = Vec::new();
        for doc in docs {
            let Some(raw) = page_of(doc)
                .and_then(|page| pages.binary_search(&page).ok())
                .map(|at| &raws[at])
            else {
                continue;
            };
            let rows = raw.len() / POINTER_ROW;
            let key =
                |row: usize| u32::from_le_bytes(raw[row * POINTER_ROW..][..4].try_into().unwrap());
            let (mut low, mut high) = (0, rows);
            while low < high {
                let middle = (low + high) / 2;
                if key(middle) < doc {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            if low < rows && key(low) == doc {
                let row = &raw[low * POINTER_ROW..][..POINTER_ROW];
                let block = (
                    u64::from_le_bytes(row[8..16].try_into().unwrap()),
                    u32::from_le_bytes(row[4..8].try_into().unwrap()) as usize,
                );
                if blocks.len() < room && !blocks.contains(&block) {
                    blocks.push(block);
                }
            }
        }
        join_all(
            blocks
                .into_iter()
                .map(|(offset, length)| self.number_block(offset, length)),
        )
        .await;
    }

    /// Reads ahead the record blocks of a mode's first finalists, as far as
    /// the budgets would let the batches read them anyway. Nothing is charged
    /// here: each batch still charges what it uses, so the budgets cut off
    /// exactly where they did.
    async fn read_records_ahead(&self, candidates: &[Candidate]) {
        let mut blocks: Vec<u32> = candidates
            .iter()
            .map(|candidate| candidate.entry.doc / RECORD_BLOCK as u32)
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        let allowed = (RECORD_BUDGET.saturating_sub(self.record_reads.get()))
            .min(MODE_RECORD_BUDGET.saturating_sub(self.mode_record_reads.get()));
        blocks.truncate(allowed);
        self.record_blocks_of(&blocks).await;
    }

    /// Whether the locality words are the record's own city, then nothing
    /// but where that city is: the record's region or country, by code or
    /// by name, and perhaps a postcode ("hermiston or 97838").
    async fn city_text_matches(&self, fields: &[&str; ROW_FIELDS], locality: &[String]) -> bool {
        if self.city_with_qualifiers(fields, fields[4], locality).await {
            return true;
        }
        if self.tables.postal_aliases {
            if let Some(alias) = postal_city(fields) {
                return self.city_with_qualifiers(fields, alias, locality).await;
            }
        }
        false
    }

    async fn city_with_qualifiers(
        &self,
        fields: &[&str; ROW_FIELDS],
        name: &str,
        locality: &[String],
    ) -> bool {
        let city = tokenize_query(name);
        if city.is_empty() || !locality.starts_with(&city) {
            return false;
        }
        let mut rest = &locality[city.len()..];
        while rest
            .last()
            .is_some_and(|token| token.chars().any(|ch| ch.is_ascii_digit()))
        {
            rest = &rest[..rest.len() - 1];
        }
        let suffix = fields[5]
            .split_once('-')
            .map_or(fields[5], |(_, suffix)| suffix);
        let region = (!suffix.is_empty()).then(|| region_code_hash(suffix));
        let country = (!fields[6].is_empty()).then(|| country_code_hash(fields[6]));
        self.rest_fits(rest, region, country).await
    }

    fn rest_fits<'a>(
        &'a self,
        rest: &'a [String],
        region: Option<u16>,
        country: Option<u8>,
    ) -> Pin<Box<dyn Future<Output = bool> + 'a>> {
        Box::pin(async move {
            if rest.is_empty() {
                return true;
            }
            for length in 1..=QUALIFIER_WORDS.min(rest.len()) {
                let (group, later) = rest.split_at(length);
                let by_code = length == 1
                    && group[0].chars().count() <= 3
                    && (Some(region_code_hash(&group[0])) == region
                        || Some(country_code_hash(&group[0])) == country);
                let fits = by_code
                    || self.area_rows(group).await.iter().any(|parent| {
                        if parent.kind & AREA_REGION != 0 {
                            Some(parent.region_code) == region
                                && Some(parent.country_code) == country
                        } else {
                            parent.kind & AREA_COUNTRY != 0 && Some(parent.country_code) == country
                        }
                    });
                if fits && self.rest_fits(later, region, country).await {
                    return true;
                }
            }
            false
        })
    }

    /// The row for a house number on an address street, read from the
    /// street's block. At most `NUMBER_BLOCKS` blocks are read per query.
    #[allow(clippy::too_many_arguments)]
    async fn house_number(
        &self,
        pointer: &str,
        country: &str,
        number: &str,
        partial: bool,
        postcode: Option<&str>,
        written_number: Option<&str>,
        trailing_cep: Option<&str>,
        outside: bool,
        bbox: Option<crate::viewbox::Viewbox>,
    ) -> Option<NumberRow> {
        if !self.tables.has_numbers {
            return None;
        }
        let (offset, length) = parse_pointer(pointer)?;
        {
            let mut used = self.numbers_used.borrow_mut();
            if !used.contains(&offset) && used.len() >= NUMBER_BLOCKS {
                return None;
            }
            used.insert(offset);
        }
        // Charge the same candidate slot even if we skip reading it. Freeing
        // slots expands the tail and can turn a miss into a wrong street.
        if outside {
            return None;
        }
        let rows = self.number_block(offset, length).await;
        // A postcode on a street block does not describe every number in it.
        // Filter *before* choosing between units, spellings or completions.
        let eligible = |row: &&NumberRow| {
            (written_number.is_some()
                || row.written.is_empty()
                || !crate::written::separated(&row.written, country))
                && bbox.is_none_or(|b| b.contains(row.lon, row.lat))
                && trailing_cep.is_none_or(|code| {
                    let stored = crate::numbers::postcode_key(&row.postcode);
                    stored.is_empty()
                        || stored == code
                        || (code.len() == 7 && stored.strip_prefix('0') == Some(code))
                })
                && postcode.is_none_or(|code| {
                    crate::numbers::postcode_key(&row.postcode).eq_ignore_ascii_case(code)
                })
        };
        if let Some(given) = written_number {
            // 12/34 and 1/234 have the same normalized key. Check the
            // original separators and component boundaries as well.
            return rows
                .iter()
                .filter(|row| {
                    let source = if row.written.is_empty() {
                        &row.number
                    } else {
                        &row.written
                    };
                    row.number == number && source.eq_ignore_ascii_case(given)
                })
                .filter(eligible)
                .min_by_key(|row| row.unit.len())
                .cloned();
        }
        // The bare number before any of its units.
        let exact = |row: &&NumberRow| {
            row.number == number
                || (country == "TW" && crate::written::taiwan_number_matches(&row.number, number))
        };
        // "5B" for "5bis"; "12b" for number 12, unit b.
        let written = self.written_on.get();
        let forms = if written {
            crate::written::number_forms(number)
        } else {
            Vec::new()
        };
        let split = crate::written::number_and_unit(number).filter(|_| written);
        let codes = self.typed_codes.borrow();
        let other_postcode = |row: &NumberRow| {
            row.postcode.is_empty() || !codes.contains(&crate::numbers::postcode_key(&row.postcode))
        };
        rows.iter()
            .filter(exact)
            .filter(eligible)
            .min_by_key(|row| (other_postcode(row), row.unit.len()))
            .or_else(|| {
                rows.iter()
                    .find(|row| forms.contains(&row.number) && eligible(row))
            })
            .or_else(|| {
                let (digits, unit) = split?;
                rows.iter().find(|row| {
                    row.number == digits && normalize_number(&row.unit) == unit && eligible(row)
                })
            })
            .or_else(|| {
                rows.iter()
                    .filter(|row| partial && row.number.starts_with(number))
                    .filter(eligible)
                    .min_by_key(|row| (row.number.len(), row.unit.len()))
            })
            .cloned()
    }

    async fn number_block(&self, offset: u64, length: usize) -> Rc<Vec<NumberRow>> {
        let slot = Rc::clone(self.number_cache.borrow_mut().entry(offset).or_default());
        let mut held = slot.lock().await;
        if held.is_none() {
            let raw = self.read_at("numbers", NUMBERS, offset, length).await;
            *held = Some(Rc::new(if self.tables.numbers_newer {
                checked_decode_block_v2(&raw).unwrap_or_else(|message| {
                    self.fail(message);
                    Vec::new()
                })
            } else {
                decode_block(&raw)
            }));
        }
        Rc::clone(held.as_ref().expect("just filled"))
    }

    // ---- query ----------------------------------------------------------

    /// Answer a query, or say which storage read failed.
    pub async fn search(&self, query: &Query<'_>) -> Result<Vec<Hit>, String> {
        self.list_cache.borrow_mut().clear();
        self.dict_cache.borrow_mut().clear();
        self.neighbours.borrow_mut().clear();
        self.area_cache.borrow_mut().clear();
        self.area_rows.borrow_mut().clear();
        self.number_cache.borrow_mut().clear();
        self.numbers_used.borrow_mut().clear();
        self.pass_reads.borrow_mut().clear();
        self.record_reads.set(0);
        self.record_blocks.borrow_mut().clear();
        self.failure.borrow_mut().take();
        self.stopped.set(false);
        self.name_answer.set(false);
        if query.filters.address_only()
            && query
                .filters
                .bbox
                .is_some_and(|b| !b.may_have_house(&self.tables.address_grid))
        {
            return Ok(Vec::new());
        }
        let hits = if let Some(cache) = self
            .tables
            .suggestions
            .as_ref()
            .filter(|_| query.autocomplete)
        {
            let directory = cache
                .load(&self.storage)
                .await?
                .ok_or("missing suggestion index")?;
            let key = crate::suggest::key(query.text);
            if let Some((offset, len)) = directory
                .find(&key)
                .filter(|_| query.filters.allows_suggestions())
            {
                let page = self.read_at("suggest", "suggest.bin", offset, len).await;
                match crate::suggest::rank(&page, &key, query) {
                    Ok(hits) => hits,
                    Err(error) => {
                        self.fail(error);
                        Vec::new()
                    }
                }
            } else {
                Vec::new()
            }
        } else {
            self.run(query).await
        };
        if self.stopping() {
            // Whatever was found was found from reads that came back empty.
            return Err(STOPPED.to_string());
        }
        match self.failure.borrow_mut().take() {
            Some(message) => Err(message),
            None => Ok(hits),
        }
    }

    /// The best-known divisions with exactly this name. One page read.
    async fn area_rows(&self, name: &[String]) -> Rc<Vec<AreaRow>> {
        let key = locality_key(name);
        if !self.tables.may_have_area(key) {
            return Rc::new(Vec::new());
        }
        let slot = Rc::clone(self.area_rows.borrow_mut().entry(key).or_default());
        let mut held = slot.lock().await;
        if held.is_none() {
            let rows = self
                .directory_rows(
                    "areas",
                    AREAS,
                    self.tables.areas_len,
                    &self.tables.areas_index,
                    AREA_ROW_BYTES,
                    key,
                    AREA_PAGES,
                )
                .await
                .iter()
                .map(|row| AreaRow::decode(row))
                .collect();
            *held = Some(Rc::new(rows));
        }
        Rc::clone(held.as_ref().expect("just filled"))
    }

    /// Whether the words after a place name all say where it is: each run of
    /// them is its region's or country's code ("ma", "us"), or names a
    /// region, country or area that holds it ("massachusetts", "middlesex
    /// county").
    fn qualifies<'a>(
        &'a self,
        row: &'a AreaRow,
        qualifiers: &'a [String],
    ) -> Pin<Box<dyn Future<Output = bool> + 'a>> {
        Box::pin(async move {
            if qualifiers.is_empty() {
                return true;
            }
            for length in 1..=QUALIFIER_WORDS.min(qualifiers.len()) {
                let (group, rest) = qualifiers.split_at(length);
                let by_code = length == 1
                    && group[0].chars().count() <= 3
                    && (region_code_hash(&group[0]) == row.region_code
                        || country_code_hash(&group[0]) == row.country_code);
                let fits = by_code
                    || self.area_rows(group).await.iter().any(|parent| {
                        parent.doc != row.doc
                            && if parent.kind & AREA_REGION != 0 {
                                parent.region_code == row.region_code
                                    && parent.country_code == row.country_code
                            } else if parent.kind & AREA_COUNTRY != 0 {
                                parent.country_code == row.country_code
                            } else {
                                parent.covers(row.lat, row.lon)
                            }
                    });
                if fits && self.qualifies(row, rest).await {
                    return true;
                }
            }
            false
        })
    }

    /// The divisions a run of words names ("stoneham ma"), best first: the
    /// longest leading run that is a division's name, the rest qualifying
    /// it. Trailing words with digits (a postcode) are ignored.
    async fn resolve_areas(&self, locality: &[String]) -> Vec<Area> {
        let mut tokens = locality;
        while tokens.len() > 1
            && tokens
                .last()
                .is_some_and(|token| token.chars().any(|ch| ch.is_ascii_digit()))
        {
            tokens = &tokens[..tokens.len() - 1];
        }
        let key = tokens.join(" ");
        let cached = self.area_cache.borrow().get(&key).cloned();
        if let Some(areas) = cached {
            return areas;
        }
        let mut areas: Vec<Area> = Vec::new();
        for length in (1..=tokens.len()).rev() {
            let (name, qualifiers) = tokens.split_at(length);
            let rows = self.area_rows(name).await;
            let mut fitting: Vec<&AreaRow> = Vec::new();
            for row in rows.iter() {
                if fitting.len() == RESOLVED_AREAS {
                    break;
                }
                if self.qualifies(row, qualifiers).await {
                    fitting.push(row);
                }
            }
            areas = fitting
                .into_iter()
                .map(|row| Area {
                    short_id: format!("{:08x}", row.short_id),
                    lat: row.lat,
                    lon: row.lon,
                    extent: (row.kind & AREA_HAS_EXTENT != 0).then_some(row.extent),
                    radius_km: (3.0 + (f64::from(row.prominence) - 100.0) / 8.0).clamp(3.0, 25.0),
                    qualified_name_words: (!qualifiers.is_empty()).then_some(length),
                    region_code: (row.kind & AREA_REGION != 0).then_some(row.region_code),
                    country_code: (row.kind & AREA_COUNTRY != 0).then_some(row.country_code),
                })
                .collect();
            if !areas.is_empty() {
                break;
            }
        }
        self.area_cache.borrow_mut().insert(key, areas.clone());
        areas
    }

    async fn run(&self, query: &Query<'_>) -> Vec<Hit> {
        // The query as the index wants it, where how it was written differs
        // only in order or in a postcode the index does not have.
        {
            let bare: Vec<String> = query
                .text
                .split_whitespace()
                .map(crate::numbers::postcode_key)
                .filter(|word| !word.is_empty())
                .collect();
            let mut codes: Vec<String> = bare.clone();
            codes.extend(bare.windows(2).map(|pair| pair.concat()));
            codes.retain(|code| {
                code.chars().count() >= POSTCODE_MIN_CHARS
                    && code.chars().any(|ch| ch.is_ascii_digit())
            });
            *self.typed_codes.borrow_mut() = codes;
        }
        let written = self.written_on.get();
        let japanese = if written {
            crate::written::japanese_small_to_large(query.text)
        } else {
            None
        };
        let local = if written && self.tables.numbers_newer && !query.autocomplete {
            match japanese.as_deref() {
                Some(text) => crate::written::native_japanese(text),
                None => crate::written::local_address(query.text),
            }
        } else {
            None
        };
        let split = if written && japanese.is_none() && local.is_none() {
            crate::written::split_postcode(query.text, self.tables.numbers_newer)
        } else {
            None
        };
        let query = &Query {
            text: local
                .as_ref()
                .map(|l| l.text.as_str())
                .or(japanese.as_deref())
                .or_else(|| split.as_ref().map(|(text, _)| text.as_str()))
                .unwrap_or(query.text),
            ..*query
        };
        let words: Vec<&str> = query.text.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let prefix_last = query.autocomplete && ends_mid_word(query.text);
        let written_suffix = query
            .text
            .rsplit(|c: char| !c.is_alphanumeric())
            .find(|word| !word.is_empty() && !word.chars().any(|c| c.is_ascii_digit()))
            .unwrap_or_default();
        let mut interpretations = Vec::new();
        for locality_words in 0..=MAX_LOCALITY_WORDS.min(words.len() - 1) {
            let split = words.len() - locality_words;
            let sequence = tokenize_query(&words[..split].join(" "));
            if sequence.is_empty() {
                continue;
            }
            let mut name: Vec<String> = Vec::new();
            for token in &sequence {
                if !name.contains(token) {
                    name.push(token.clone());
                }
            }
            let locality = tokenize_query(&words[split..].join(" "));
            if locality_words > 0 && locality.is_empty() {
                continue;
            }
            let prefix_last = prefix_last
                && locality_words == 0
                && sequence.last().is_some_and(|token| !is_gram(token))
                && sequence.last() == name.last();
            // The same words as a street address, if they start or end with
            // a number.
            let numbered = |token: &String| token.starts_with(|ch: char| ch.is_ascii_digit());
            let mut addresses: Vec<(Vec<String>, String, bool)> = Vec::new();
            if sequence.len() >= 2 {
                let last = sequence.len() - 1;
                // 號 belongs to the number even across a space. A bare
                // reading would let the ignore-locality pass discard it
                // and return a different house on the same street.
                if numbered(&sequence[0]) && sequence[1] != "號" {
                    addresses.push((sequence[1..].to_vec(), sequence[0].clone(), false));
                } else if numbered(&sequence[last])
                    && !locality.first().is_some_and(|word| word == "號")
                {
                    addresses.push((sequence[..last].to_vec(), sequence[last].clone(), true));
                }
                // "8 bis Rue Saint Germain", "Waalderweg 32 d": the word
                // after the number is part of it.
                if self.written_on.get() && sequence.len() >= 3 {
                    if numbered(&sequence[0]) && crate::written::is_number_suffix(&sequence[1]) {
                        addresses.push((
                            sequence[2..].to_vec(),
                            format!("{}{}", sequence[0], sequence[1]),
                            false,
                        ));
                    } else if numbered(&sequence[last - 1])
                        && crate::written::is_number_suffix(&sequence[last])
                    {
                        addresses.push((
                            sequence[..last - 1].to_vec(),
                            format!("{}{}", sequence[last - 1], sequence[last]),
                            true,
                        ));
                    }
                }
            }
            interpretations.push(Interpretation {
                name,
                sequence,
                locality: locality.clone(),
                prefix_last,
                number: None,
                number_last: false,
                respelled: false,
                joined: false,
                // Not while a word is still being typed: "Streamline Au"
                // is not yet "Streamline" in Australia.
                typed: if query.autocomplete && ends_mid_word(query.text) {
                    String::new()
                } else {
                    words[..split].join(" ").to_lowercase()
                },
                postcode: None,
            });
            for (street, number, number_last) in addresses {
                let mut name: Vec<String> = Vec::new();
                for token in &street {
                    if !name.contains(token) {
                        name.push(token.clone());
                    }
                }
                interpretations.push(Interpretation {
                    prefix_last: prefix_last && !number_last && street.last() == name.last(),
                    name,
                    sequence: street,
                    locality: locality.clone(),
                    number: Some(normalize_number(&number)),
                    number_last,
                    respelled: false,
                    joined: false,
                    typed: String::new(),
                    postcode: None,
                });
            }
        }

        // "Pennsylvania Ave NW" is "Pennsylvania Avenue Northwest" in one
        // source and "PENNSYLVANIA AVE NW" in another: each reading is also
        // tried with its compass words written the other way.
        let mut with_compass = Vec::with_capacity(interpretations.len());
        for interpretation in interpretations {
            let apart: Vec<String> = interpretation
                .sequence
                .iter()
                .map(|token| {
                    compass_other_form(token).map_or_else(|| token.clone(), str::to_string)
                })
                .collect();
            let swapped = join_single_letters(apart.clone());
            // In one form "7th" is already "7" here, and "n 7" would be
            // joined as "N 7 ST" is stored; "N 7TH ST" is stored apart. Both.
            let also_apart = crate::text::one_form() && apart != swapped;
            let varied = interpretation.sequence.len() >= 2 && swapped != interpretation.sequence;
            let variants: Vec<Interpretation> = [Some(swapped), also_apart.then_some(apart)]
                .into_iter()
                .flatten()
                .filter(|_| varied)
                .map(|sequence| {
                    let mut name: Vec<String> = Vec::new();
                    for token in &sequence {
                        if !name.contains(token) {
                            name.push(token.clone());
                        }
                    }
                    Interpretation {
                        name,
                        sequence,
                        typed: String::new(),
                        ..interpretation.clone()
                    }
                })
                .collect();
            with_compass.push(interpretation);
            with_compass.extend(variants);
        }
        // "350 Fifth Avenue" is "350 5 AVE" in New York's own addresses,
        // "5th Ave" in most cities' and "01ST ST" in San Francisco's: a
        // street reading is also tried with its numbered word written each
        // other way. Not a plain reading that begins or ends with a number
        // (its address reading is varied instead).
        let mut with_ordinals = Vec::with_capacity(with_compass.len());
        for interpretation in with_compass {
            let numeric = |token: &String| token.starts_with(|ch: char| ch.is_ascii_digit());
            let sequence = &interpretation.sequence;
            let plain_address = interpretation.number.is_none()
                && sequence.len() >= 2
                && (numeric(&sequence[0]) || numeric(&sequence[sequence.len() - 1]))
                && ordinal_at(sequence, 0, false).is_none();
            let variants: Vec<Interpretation> = if sequence.len() < 2 || plain_address {
                Vec::new()
            } else {
                ordinal_variants(sequence, interpretation.number.is_some())
                    .into_iter()
                    .map(|sequence| {
                        let mut name: Vec<String> = Vec::new();
                        for token in &sequence {
                            if !name.contains(token) {
                                name.push(token.clone());
                            }
                        }
                        Interpretation {
                            name,
                            sequence,
                            typed: String::new(),
                            respelled: interpretation.number.is_none(),
                            ..interpretation.clone()
                        }
                    })
                    .collect()
            };
            with_ordinals.push(interpretation);
            if self.ordinals_on.get() {
                with_ordinals.extend(variants);
            }
        }
        // "Herderstr. 3", "C/ Doctor Fleming 56", "Via Nilde Jotti 6, S. Donà
        // di Piave": a reading is also tried with a short street type, or
        // "S." for "San", written out.
        let mut interpretations = with_ordinals;
        if self.written_on.get() {
            let mut with_long = Vec::with_capacity(interpretations.len());
            for interpretation in interpretations {
                let mut variants: Vec<Interpretation> = Vec::new();
                for sequence in crate::written::long_form_variants(&interpretation.sequence, false)
                {
                    let mut name: Vec<String> = Vec::new();
                    for token in &sequence {
                        if !name.contains(token) {
                            name.push(token.clone());
                        }
                    }
                    variants.push(Interpretation {
                        name,
                        sequence,
                        typed: String::new(),
                        respelled: interpretation.number.is_none(),
                        ..interpretation.clone()
                    });
                }
                for locality in crate::written::long_form_variants(&interpretation.locality, true) {
                    variants.push(Interpretation {
                        locality,
                        typed: String::new(),
                        respelled: interpretation.number.is_none(),
                        ..interpretation.clone()
                    });
                }
                with_long.push(interpretation);
                with_long.extend(variants);
            }
            interpretations = with_long;
        }
        // "Anne Frank huis" for "Anne Frankhuis": two neighbouring words
        // of the name, both without a digit, read as one word.
        if self.joined_on.get() {
            let mut with_joined = Vec::with_capacity(interpretations.len());
            for interpretation in interpretations {
                let mut variants: Vec<Interpretation> = Vec::new();
                let sequence = &interpretation.sequence;
                if !interpretation.respelled && (2..=5).contains(&sequence.len()) {
                    for at in 0..sequence.len() - 1 {
                        let (left, right) = (&sequence[at], &sequence[at + 1]);
                        let wordy = |word: &String| {
                            word.chars().count() >= 2 && !word.chars().any(|ch| ch.is_numeric())
                        };
                        if !wordy(left) || !wordy(right) {
                            continue;
                        }
                        let mut joined: Vec<String> = sequence[..at].to_vec();
                        joined.push(format!("{left}{right}"));
                        joined.extend_from_slice(&sequence[at + 2..]);
                        let mut name: Vec<String> = Vec::new();
                        for token in &joined {
                            if !name.contains(token) {
                                name.push(token.clone());
                            }
                        }
                        variants.push(Interpretation {
                            name,
                            sequence: joined,
                            typed: String::new(),
                            respelled: true,
                            joined: true,
                            ..interpretation.clone()
                        });
                    }
                }
                with_joined.push(interpretation);
                with_joined.extend(variants);
            }
            interpretations = with_joined;
        }
        // "Keizersgracht 109, 1015 CJ", "350 5th Ave 10118": one or two
        // words after the name that hold a digit may be a postcode. Index
        // v9 has a street's postcodes among its words, so the reading is
        // the name and the postcode together, and costs one short list.
        if self.tables.numbers_newer {
            let mut with_postcodes = Vec::with_capacity(interpretations.len());
            for interpretation in interpretations {
                let code = interpretation.locality.concat();
                let sibling = ((1..=2).contains(&interpretation.locality.len())
                    && postcode_shaped(&code))
                .then(|| Interpretation {
                    locality: Vec::new(),
                    postcode: Some(code),
                    typed: String::new(),
                    ..interpretation.clone()
                });
                // "1015 CJ", "1015CJ 109", "10118 New York": what stands
                // where the name does may itself be the postcode.
                let code = interpretation.sequence.concat();
                let alone = ((1..=2).contains(&interpretation.sequence.len())
                    && postcode_shaped(&code))
                .then(|| Interpretation {
                    name: Vec::new(),
                    sequence: Vec::new(),
                    prefix_last: false,
                    postcode: Some(code),
                    typed: String::new(),
                    ..interpretation.clone()
                });
                // "1015CJ 109", "1015 CJ 109": a postcode and a house
                // number, which in the Netherlands is a whole address.
                let numbered = match interpretation.sequence.split_last() {
                    Some((number, code))
                        if interpretation.number.is_none()
                            && (1..=2).contains(&code.len())
                            && number.chars().count() <= 6
                            && number.starts_with(|ch: char| ch.is_ascii_digit())
                            && postcode_shaped(&code.concat()) =>
                    {
                        Some(Interpretation {
                            name: Vec::new(),
                            sequence: Vec::new(),
                            postcode: Some(code.concat()),
                            number: Some(number.clone()),
                            number_last: true,
                            prefix_last: false,
                            typed: String::new(),
                            ..interpretation.clone()
                        })
                    }
                    _ => None,
                };
                with_postcodes.push(interpretation);
                with_postcodes.extend(sibling);
                with_postcodes.extend(alone);
                with_postcodes.extend(numbered);
            }
            interpretations = with_postcodes;
        }
        // Index v9 keeps "5th", "Fifth" and "05TH" under one form, and the
        // short and long street types likewise: the readings above that
        // differ only in such a word are one reading there.
        if crate::text::one_form() {
            let mut kept: Vec<Interpretation> = Vec::with_capacity(interpretations.len());
            for mut interpretation in interpretations {
                interpretation.sequence = crate::text::in_one_form(&interpretation.sequence);
                interpretation.locality = crate::text::in_one_form(&interpretation.locality);
                // Restore Alabama only after the final street abbreviation
                // pass. A ZIP may follow the code in a numbered address.
                if interpretation.number.is_some() && written_suffix.eq_ignore_ascii_case("AL") {
                    if let Some(last) = interpretation
                        .locality
                        .iter_mut()
                        .rev()
                        .find(|word| !word.chars().any(|c| c.is_ascii_digit()))
                    {
                        if last == "alameda" {
                            *last = "al".to_owned();
                        }
                    }
                }
                let mut name: Vec<String> = Vec::new();
                for token in &interpretation.sequence {
                    if !name.contains(token) {
                        name.push(token.clone());
                    }
                }
                interpretation.name = name;
                let same = |other: &Interpretation| {
                    other.sequence == interpretation.sequence
                        && other.locality == interpretation.locality
                        && other.number == interpretation.number
                        && other.number_last == interpretation.number_last
                        && other.prefix_last == interpretation.prefix_last
                        && other.postcode == interpretation.postcode
                };
                if !kept.iter().any(same) {
                    kept.push(interpretation);
                }
            }
            // "shah al" while typing: "al" is "alameda" in its one form,
            // which "Shah Alam" does not begin with. A last word still
            // being typed is also tried as it was written.
            let written_last = crate::text::tokens_as_written(query.text).pop();
            if let Some(written_last) = written_last.filter(|_| ends_mid_word(query.text)) {
                let mut as_typed: Vec<Interpretation> = Vec::new();
                for interpretation in &kept {
                    let folded = crate::text::in_one_form(std::slice::from_ref(&written_last));
                    if interpretation.prefix_last
                        && folded.len() == 1
                        && folded[0] != written_last
                        && interpretation.sequence.last() == folded.first()
                    {
                        let mut other = interpretation.clone();
                        *other.sequence.last_mut().unwrap() = written_last.clone();
                        if let Some(last) = other.name.last_mut().filter(|last| **last == folded[0])
                        {
                            *last = written_last.clone();
                        }
                        as_typed.push(other);
                    }
                }
                for other in as_typed {
                    if !kept.iter().any(|kept| {
                        kept.sequence == other.sequence
                            && kept.locality == other.locality
                            && kept.number == other.number
                    }) {
                        kept.push(other);
                    }
                }
            }
            interpretations = kept;
        }

        let multipart = local
            .as_ref()
            .and_then(|address| Interpretation::add_multipart(&mut interpretations, address));

        // Which divisions the trailing words of each interpretation name.
        // Interpretations run from the shortest locality to the longest. Once
        // one resolves to a division named with its context ("stoneham ma"),
        // skip longer ones ("st stoneham ma") unless a numbered address may
        // name a longer town with the same qualifier ("new york ny").
        // The area directory answers each lookup with one page read.
        // Every word of the query is looked up sooner or later: do it in one
        // round of dictionary reads.
        let all = tokenize_query(query.text);
        // The place names the trailing words may hold are looked up at the
        // same time: every run of up to `QUALIFIER_WORDS` of the last few
        // words, and every run ending at the last. A few of these lookups
        // will not be needed; one round trip is worth more than they cost.
        let tail_words = MAX_LOCALITY_WORDS.min(words.len() - 1);
        let mut tail = tokenize_query(&words[words.len() - tail_words..].join(" "));
        while tail.len() > 1
            && tail
                .last()
                .is_some_and(|token| token.chars().any(|ch| ch.is_ascii_digit()))
        {
            tail.pop();
        }
        let tail = &tail[tail.len().saturating_sub(PREFETCH_TAIL_TOKENS)..];
        let mut runs: Vec<&[String]> = Vec::new();
        for start in 0..tail.len() {
            for end in start + 1..=tail.len() {
                if end - start <= QUALIFIER_WORDS || end == tail.len() {
                    runs.push(&tail[start..end]);
                }
            }
        }
        // Pair lists exist only for two common words side by side; which
        // words are common is known up front, so those lookups go out now too.
        let pairs: Vec<String> = all
            .windows(2)
            .filter(|pair| {
                self.tables.common.contains(&pair[0]) && self.tables.common.contains(&pair[1])
            })
            .map(|pair| pair_term(&pair[0], &pair[1]))
            .collect();
        // And, in the same round, whether the whole query is the name of a
        // country, a region or a large town.
        // Not during typeahead: "Tama" may be the start of "Tamale", and
        // answering with the town called Tama lost four division cases.
        self.name_answer.set(false);
        let try_names = self.names_on.get()
            && query.filters.divisions()
            && query.proximity.is_none()
            && !(query.autocomplete && ends_mid_word(query.text));
        let (_, _, _, named) = futures_util::future::join4(
            join_all(all.iter().map(|token| self.lookup(token))),
            join_all(runs.into_iter().map(|run| self.area_rows(run))),
            join_all(pairs.iter().map(|term| self.lookup(term))),
            async {
                if try_names {
                    self.named(&all).await
                } else {
                    Vec::new()
                }
            },
        )
        .await;
        if !named.is_empty() {
            // Score the table's records as the whole-name reading of the
            // query, with the code every other record goes through.
            if let Some(reading) = interpretations.iter().position(|reading| {
                reading.locality.is_empty() && reading.number.is_none() && reading.sequence == all
            }) {
                let candidates: Vec<Candidate> = (0..named.len())
                    .map(|at| Candidate {
                        entry: Entry {
                            doc: u32::MAX - at as u32,
                            flags: FLAG_DIVISION,
                            ..Entry::default()
                        },
                        interpretation: reading,
                        pre: 0.0,
                        doomed: false,
                    })
                    .collect();
                *self.given_lines.borrow_mut() = candidates
                    .iter()
                    .map(|candidate| candidate.entry.doc)
                    .zip(named)
                    .collect();
                let none: Vec<Vec<Area>> = vec![Vec::new(); interpretations.len()];
                let (mut hits, mut seen) = (Vec::new(), HashSet::new());
                self.verify_batch(
                    &candidates,
                    &interpretations,
                    query,
                    Mode::Strict,
                    &Scope {
                        areas: &none,
                        us_state: None,
                        removed_postcode: None,
                        multipart: None,
                        recovered: false,
                        local: None,
                    },
                    &mut hits,
                    &mut seen,
                )
                .await;
                self.given_lines.borrow_mut().clear();
                hits.sort_by(|left, right| {
                    right
                        .score
                        .total_cmp(&left.score)
                        .then(left.id.cmp(&right.id))
                });
                if hits
                    .first()
                    .is_some_and(|hit| hit.score >= NAME_ANSWER_MIN_SCORE)
                {
                    hits.truncate(query.limit);
                    self.name_answer.set(true);
                    return hits;
                }
            }
        }
        // The words of the other forms of the query ("3rd" beside "third",
        // "strasse" beside "str"): every reading's finished words are looked
        // up in the strict pass whatever happens, so they are asked for
        // together here and not one after the other below.
        let mut others: Vec<&String> = interpretations
            .iter()
            .flat_map(|reading| {
                let finished = reading.name.len() - usize::from(reading.prefix_last);
                reading.name[..finished].iter()
            })
            .collect();
        others.extend(
            interpretations
                .iter()
                .filter_map(|reading| reading.postcode.as_ref()),
        );
        others.sort_unstable();
        others.dedup();
        if self.together.get() {
            join_all(others.into_iter().map(|token| self.lookup(token))).await;
        }
        let mut settled: Option<(&[String], Vec<Area>, usize)> = None;
        let mut areas: Vec<Vec<Area>> = Vec::new();
        for interpretation in &interpretations {
            areas.push({
                if let Some((locality, found, words)) = settled
                    .as_ref()
                    .filter(|(locality, _, _)| *locality != interpretation.locality)
                {
                    // "city of berlin wi" after "berlin wi": the same place.
                    let extra = interpretation.locality.len().saturating_sub(locality.len());
                    let generic = interpretation.locality.ends_with(locality)
                        && AREA_NAME_PREFIXES.iter().any(|prefix| {
                            prefix
                                .iter()
                                .copied()
                                .eq(interpretation.locality[..extra].iter().map(String::as_str))
                        });
                    if generic {
                        found.clone()
                    } else if interpretation.number.is_some()
                        && !query.autocomplete
                        && extra > 0
                        && interpretation.locality.ends_with(locality)
                        && self
                            .tables
                            .may_have_area(locality_key(&interpretation.locality[..extra + words]))
                    {
                        // York, NY and New York, NY both exist. Only pay for
                        // another lookup if the longer name may be indexed.
                        self.resolve_areas(&interpretation.locality).await
                    } else {
                        Vec::new()
                    }
                } else {
                    // Not worth a lookup unless the rest of the query could be a
                    // name: at most one of its words absent from the index.
                    let mut unknown = 0;
                    for token in &interpretation.name {
                        if self.lookup(token).await.is_none() {
                            unknown += 1;
                        }
                    }
                    if interpretation.locality.is_empty()
                        || unknown > usize::from(interpretation.name.len() >= 2)
                    {
                        Vec::new()
                    } else {
                        let areas = self.resolve_areas(&interpretation.locality).await;
                        // ("massachusetts usa" does not settle it: a town may
                        // still come before.)
                        if let Some(words) = areas
                            .iter()
                            .filter(|area| {
                                area.region_code.is_none() && area.country_code.is_none()
                            })
                            .find_map(|area| area.qualified_name_words)
                        {
                            settled = Some((&interpretation.locality, areas.clone(), words));
                        }
                        areas
                    }
                }
            });
        }
        // Strict first; widen only when strict finds nothing.
        let scope = Scope {
            areas: &areas,
            us_state: us_state_code(written_suffix),
            removed_postcode: split.as_ref().map(|(_, code)| code.as_str()),
            multipart,
            recovered: false,
            local: local.as_ref(),
        };
        for mode in [
            Mode::Strict,
            Mode::OneTypo,
            Mode::Fuzzy,
            Mode::IgnoreLocality,
        ] {
            // A query that has cost this much and found nothing exactly is
            // not worth the wider passes.
            let spent = self.reads.get();
            if mode != Mode::Strict && self.give_up.get() != 0 && spent > self.give_up.get() {
                break;
            }
            if self.stopping() {
                break;
            }
            self.pass_reads.borrow_mut().push(spent);
            self.mode_record_reads.set(0);
            // The typo passes may spend every record read there is and find
            // nothing ("Essen North Rhin", with the last word half typed);
            // the pass that leaves the place out is cheap and is then the
            // one that answers, so a few reads are kept for it.
            if mode == Mode::IgnoreLocality {
                self.record_reads.set(
                    self.record_reads
                        .get()
                        .min(RECORD_BUDGET - LAST_PASS_RECORD_BUDGET),
                );
            }
            let candidates = self.candidates(&interpretations, query, mode, &scope).await;
            let hits = self
                .verify(candidates, &interpretations, query, mode, &scope)
                .await;
            if !hits.is_empty() {
                self.pass_reads.borrow_mut().push(self.reads.get());
                return hits;
            }
            // "windsor", "machu": the most prominent records of the
            // three-letter list hold no word that begins so, and the list is
            // too long to read whole. Before any typo is assumed, the words
            // that do begin with what was typed are read themselves (what
            // `completions=2` does from the start).
            if mode == Mode::Strict
                && self.completions.get() == 1
                && self.empty_retry_on.get()
                && query.autocomplete
                && ends_mid_word(query.text)
            {
                self.completions.set(2);
                self.window_space.set(1 << 62);
                // Its record reads are its own, a few, and are not taken
                // from what the later passes may read.
                let (total, in_mode) = (self.record_reads.get(), self.mode_record_reads.get());
                self.record_reads
                    .set(total.min(RECORD_BUDGET - RETRY_RECORD_BUDGET));
                self.mode_record_reads
                    .set(MODE_RECORD_BUDGET - RETRY_RECORD_BUDGET);
                let candidates = self.candidates(&interpretations, query, mode, &scope).await;
                let hits = self
                    .verify(candidates, &interpretations, query, mode, &scope)
                    .await;
                self.record_reads.set(total);
                self.mode_record_reads.set(in_mode);
                self.window_space.set(0);
                self.completions.set(1);
                if !hits.is_empty() {
                    self.pass_reads.borrow_mut().push(self.reads.get());
                    return hits;
                }
            }
            // Nothing as written: two neighbouring words read as one,
            // before any typo is assumed.
            if mode == Mode::Strict && interpretations.iter().any(|reading| reading.joined) {
                self.joined_pass.set(true);
                let candidates = self.candidates(&interpretations, query, mode, &scope).await;
                let hits = self
                    .verify(candidates, &interpretations, query, mode, &scope)
                    .await;
                self.joined_pass.set(false);
                if !hits.is_empty() {
                    self.pass_reads.borrow_mut().push(self.reads.get());
                    return hits;
                }
            }
            // Share both the strict pass record budget and the request's
            // number-block budget. Do not retry constrained multipart inputs.
            if mode == Mode::Strict
                && !query.autocomplete
                && query.filters.allows_reading(true)
                && scope.local.is_none()
                && scope.removed_postcode.is_none()
                && !self.stopping()
                && (self.give_up.get() == 0 || self.reads.get() <= self.give_up.get())
            {
                let (houses, locations): (Vec<_>, Vec<_>) = interpretations
                    .iter()
                    .zip(&areas)
                    .filter_map(|(r, a)| Some((r.recover_house(query.text)?, a.clone())))
                    .take(4)
                    .unzip();
                if !houses.is_empty() {
                    let retry = Scope {
                        areas: &locations,
                        recovered: true,
                        ..scope
                    };
                    let candidates = self.candidates(&houses, query, mode, &retry).await;
                    let hits = self.verify(candidates, &houses, query, mode, &retry).await;
                    if !hits.is_empty() {
                        self.pass_reads.borrow_mut().push(self.reads.get());
                        return hits;
                    }
                }
            }
        }
        self.pass_reads.borrow_mut().push(self.reads.get());
        Vec::new()
    }

    /// The finalists of every reading of the query, best pre-ranked first.
    /// The readings are independent, so their lists are read together.
    async fn candidates(
        &self,
        interpretations: &[Interpretation],
        query: &Query<'_>,
        mode: Mode,
        scope: &Scope<'_>,
    ) -> Vec<Candidate> {
        let pools = join_all(
            interpretations
                .iter()
                .enumerate()
                .map(|(index, interpretation)| {
                    self.candidates_of(index, interpretation, query, mode, scope)
                }),
        )
        .await;
        let mut ranked: Vec<Candidate> = pools.into_iter().flat_map(HashMap::into_values).collect();
        ranked.sort_by(|left, right| {
            right
                .pre
                .total_cmp(&left.pre)
                .then(left.entry.doc.cmp(&right.entry.doc))
        });
        // Divisions answering the whole query ("Central African Republic")
        // are counted apart from those answering its first words with the
        // rest read as a place ("Central" in "African Republic"): there can
        // be dozens of the latter, and they must not use up the room.
        let whole = |candidate: &Candidate| {
            let reading = &interpretations[candidate.interpretation];
            reading.locality.is_empty() && reading.number.is_none()
        };
        let (mut places, mut divisions, mut whole_divisions) = (0usize, 0usize, 0usize);
        ranked.retain(|candidate| {
            let (count, limit) = if candidate.entry.flags & FLAG_DIVISION == 0 {
                (&mut places, FINALISTS)
            } else if whole(candidate) {
                (&mut whole_divisions, DIVISION_FINALISTS)
            } else {
                (&mut divisions, DIVISION_FINALISTS)
            };
            *count += 1;
            *count <= limit
        });
        // The best divisions go first whatever their pre-rank: the query may
        // be a division's whole name ("North Korea") while its first word
        // also matches plenty inside the place its last word names. One
        // answering the whole query goes before the others.
        let mut head = 0;
        for whole_first in [true, false] {
            let start = head;
            for at in start..ranked.len() {
                if head == DIVISION_HEAD || (whole_first && head == 1) {
                    break;
                }
                if ranked[at].entry.flags & FLAG_DIVISION != 0
                    && (!whole_first || whole(&ranked[at]))
                {
                    ranked[head..=at].rotate_right(1);
                    head += 1;
                }
            }
        }
        ranked
    }

    /// One reading's candidates. Keyed by record and interpretation: "Cesar
    /// Department" must be checked as that whole name even though the same
    /// region also looks like "Cesar" followed by a locality.
    async fn candidates_of(
        &self,
        index: usize,
        interpretation: &Interpretation,
        query: &Query<'_>,
        mode: Mode,
        scope: &Scope<'_>,
    ) -> HashMap<(u32, usize), Candidate> {
        let mut pool: HashMap<(u32, usize), Candidate> = HashMap::new();
        if mode != Mode::Strict && scope.multipart == Some(index) {
            return pool;
        }
        if !query
            .filters
            .allows_reading(interpretation.number.is_some())
            || interpretation.joined != self.joined_pass.get()
        {
            return pool;
        }
        // A reading with a postcode is gathered as the name and the
        // postcode together: the postcode's list is the short one.
        // (A postcode with nothing or only a number beside it is taken as
        // typed or not at all; see `verify_batch`.)
        if interpretation.postcode.is_some()
            && interpretation.name.is_empty()
            && mode != Mode::Strict
        {
            return pool;
        }
        let postcode_alone = interpretation.postcode.is_some()
            && interpretation.name.is_empty()
            && interpretation.number.is_none();
        let with_code;
        let interpretation = match &interpretation.postcode {
            Some(code) => {
                let term = crate::text::postcode_term(code);
                let mut wider = interpretation.clone();
                wider.name.push(term.clone());
                wider.sequence.push(term);
                with_code = wider;
                &with_code
            }
            None => interpretation,
        };
        // Ignoring the place is a last resort for a name followed by a
        // short place that did not match, not for one word (or a bare
        // number) followed by four words of anything.
        if mode == Mode::IgnoreLocality
            && (interpretation.locality.is_empty()
                || interpretation.locality.len() > IGNORABLE_LOCALITY_WORDS
                || interpretation
                    .name
                    .iter()
                    .all(|token| token.chars().all(|ch| ch.is_ascii_digit())))
        {
            return pool;
        }
        let name = &interpretation.name;
        // Exact tokens: all but an unfinished last word.
        let (exact, prefix): (&[String], Option<&String>) = if interpretation.prefix_last {
            (&name[..name.len() - 1], name.last())
        } else {
            (&name[..], None)
        };
        let mut known: Vec<(&String, TermLayout)> = Vec::new();
        for token in exact {
            if let Some(layout) = self.lookup(token).await {
                known.push((token, layout));
            }
        }
        let missing = exact.len() - known.len();
        let allowed_misses = usize::from(matches!(mode, Mode::OneTypo | Mode::Fuzzy));
        if missing > allowed_misses {
            return pool;
        }
        let locality = if mode == Mode::IgnoreLocality {
            0
        } else {
            locality_hash(&interpretation.locality)
        };
        // A place's own city text may be the first of the locality words,
        // the rest saying where the city is ("hermiston or"): the hash
        // of every leading run of them. The rest is checked on the
        // record.
        let city_hashes: Vec<u16> = if locality == 0 {
            Vec::new()
        } else {
            (1..=interpretation.locality.len())
                .map(|length| locality_hash(&interpretation.locality[..length]))
                .collect()
        };
        let prefix_bits = prefix.map_or(0, |token| prefix2_bit(token) | prefix3_bit(token));
        let prefix_list = match prefix.and_then(|token| prefix3_term(token)) {
            Some(term) => self.lookup(&term).await,
            None => None,
        };

        // (list, what it stands for, signature misses allowed)
        let mut drivers: Vec<(TermLayout, Driver, usize)> = Vec::new();
        let mut completing: Option<(Vec<TermLayout>, Vec<u64>)> = None;
        let mut by_rarity = known.clone();
        by_rarity.sort_by_key(|(_, layout)| layout.df);
        match mode {
            Mode::Strict | Mode::IgnoreLocality => {
                let mut options: Vec<(TermLayout, Driver, usize)> = Vec::new();
                if let Some((token, layout)) = by_rarity.first() {
                    options.push((*layout, Driver::Token(token), 0));
                    // No rare word: see whether a pair of adjacent words
                    // is rare instead.
                    if layout.df > SMALL_LIST && missing == 0 {
                        let pairs: Vec<String> = interpretation
                            .sequence
                            .windows(2)
                            .filter(|pair| {
                                Some(&pair[1]) != prefix && !is_gram(&pair[0]) && !is_gram(&pair[1])
                            })
                            .map(|pair| pair_term(&pair[0], &pair[1]))
                            .collect();
                        for list in join_all(pairs.iter().map(|term| self.lookup(term)))
                            .await
                            .into_iter()
                            .flatten()
                        {
                            options.push((list, Driver::Pair, 0));
                        }
                    }
                }
                completing = match prefix {
                    Some(token) => self.completion_lists(token).await,
                    None => None,
                };
                let widen = self.completions.get() == 2 && completing.is_some();
                if let (Some(layout), false) = (prefix_list, widen) {
                    options.push((layout, Driver::Prefix, 0));
                }
                // Drive from the shortest list.
                let shortest = options.into_iter().min_by_key(|(layout, _, _)| layout.df);
                match (shortest, &completing) {
                    (Some(option), Some((lists, _)))
                        if widen
                            && option.0.df > lists.iter().map(|list| list.df).sum::<usize>() =>
                    {
                        drivers.extend(lists.iter().map(|list| (*list, Driver::Completion, 0)));
                    }
                    (None, Some((lists, _))) if widen => {
                        drivers.extend(lists.iter().map(|list| (*list, Driver::Completion, 0)));
                    }
                    (shortest, _) => drivers.extend(shortest),
                }
            }
            Mode::OneTypo => {
                // The rarest token may itself be the misspelling, so try
                // the three rarest with one filter miss allowed.
                if name.len() >= 2 {
                    let budget = allowed_misses - missing;
                    for (token, layout) in by_rarity.iter().take(3) {
                        drivers.push((*layout, Driver::Token(token), budget));
                    }
                }
            }
            Mode::Fuzzy => {
                // Lists of terms one edit away from the likeliest
                // suspect: an unknown word if there is one, else the
                // rarest.
                let mut suspects: Vec<(&String, Option<TermLayout>)> = Vec::new();
                for token in exact
                    .iter()
                    .filter(|token| token.chars().count() >= 4 && !is_gram(token))
                {
                    suspects.push((token, self.lookup(token).await));
                }
                suspects.sort_by_key(|(_, layout)| layout.map_or(0, |layout| layout.df));
                for (token, own) in suspects.into_iter().take(FUZZY_TOKENS) {
                    if missing == 1 && own.is_some() {
                        continue;
                    }
                    for list in self
                        .fuzzy_lists(
                            token,
                            own,
                            query.filters.posting_mask(interpretation.number.is_some()),
                        )
                        .await
                    {
                        drivers.push((list, Driver::Token(token), 0));
                    }
                }
            }
        }

        // Where to look in a long list: the stated point, else the
        // locality's clusters.
        let needs_place = drivers
            .iter()
            .any(|(layout, _, _)| layout.df > FULL_READ_MAX);
        let areas: &[Area] = if mode == Mode::IgnoreLocality {
            &[]
        } else {
            &scope.areas[index]
        };
        // Codes the locality words may be: typed outright ("ma", "us")
        // or those of a region or country they name ("massachusetts").
        let mut region_codes: Vec<u16> = Vec::new();
        let mut country_codes: Vec<u8> = Vec::new();
        if locality != 0 {
            for token in &interpretation.locality {
                if token.chars().count() <= 3 {
                    region_codes.push(region_code_hash(token));
                    country_codes.push(country_code_hash(token));
                }
            }
            region_codes.extend(areas.iter().filter_map(|area| area.region_code));
            country_codes.extend(areas.iter().filter_map(|area| area.country_code));
        }
        let has_parent = !region_codes.is_empty() || !country_codes.is_empty() || !areas.is_empty();
        // A destination named in the query outranks the displayed map.
        let proximity = if query.viewbox.is_some() && !areas.is_empty() {
            None
        } else {
            query.proximity
        };
        // Read a small hard box directly, even if a supplied ranking point
        // is far outside it. Larger boxes use the usual bounded retrieval.
        // For a house, the street posting itself can lie outside the box.
        let points: Vec<Spot> = match proximity {
            Some(point) if query.filters.bbox.is_some() => {
                let b = query.filters.bbox.unwrap();
                let [w, s, e, n] = b.bounds();
                let (x0, y0) = cell_xy(s, w);
                let (x1, y1) = cell_xy(n, e);
                let side = 1u32 << CELL_BITS;
                let width = if e < w { side + x1 - x0 } else { x1 - x0 };
                if interpretation.number.is_none()
                    && interpretation.postcode.is_none()
                    && i64::from(width) < BOX_MAX_CELLS
                    && i64::from(y1 - y0) < BOX_MAX_CELLS
                {
                    vec![Spot::Within(b.bounds())]
                } else {
                    let (x, y) = if b.contains(point.0, point.1) {
                        point
                    } else {
                        b.center()
                    };
                    vec![Spot::Near(x, y)]
                }
            }
            Some((lon, lat)) => vec![Spot::Near(lon, lat)],
            // A division the query named: read long lists inside it, or
            // around its centre if it is a whole region or country.
            None if !areas.is_empty() => {
                let mut spots: Vec<Spot> = areas
                    .iter()
                    .map(|area| match area.extent {
                        _ if area.region_code.is_some() || area.country_code.is_some() => {
                            Spot::Near(area.lon, area.lat)
                        }
                        Some(extent) => Spot::Within(extent),
                        None => {
                            let dy = area.radius_km / 111.0;
                            let dx = dy / area.lat.to_radians().cos().max(0.1);
                            Spot::Within([
                                area.lon - dx,
                                area.lat - dy,
                                area.lon + dx,
                                area.lat + dy,
                            ])
                        }
                    })
                    .collect();
                // Records may give these words as their town where no
                // division of that name is ("Haldimand" the county, beside
                // Haldimand the township): look around those clusters too,
                // unless an area found already holds them. Only once the
                // exact pass has found nothing: it is one more lookup.
                if needs_place && mode != Mode::Strict {
                    for (lon, lat) in self.locality_points(&interpretation.locality).await {
                        if !areas.iter().any(|area| area.covers(lat, lon)) {
                            spots.push(Spot::Near(lon, lat));
                        }
                    }
                }
                spots
            }
            None if needs_place && !interpretation.locality.is_empty() => self
                .locality_points(&interpretation.locality)
                .await
                .into_iter()
                .map(|(lon, lat)| Spot::Near(lon, lat))
                .collect(),
            None => Vec::new(),
        };

        // A word allowed to be wrong must still be near some real word the
        // record has: the signatures of the terms one edit from it, where
        // the typo file holds them. (word, its signature, those of its
        // neighbours)
        let mut near: Vec<(&String, u64, Vec<u64>)> = Vec::new();
        if mode == Mode::OneTypo {
            let checked: Vec<&String> = exact
                .iter()
                .filter(|token| {
                    // A driver word never needs its own typo signatures.
                    // When an unknown word spends the only miss, the other
                    // words must pass their exact signature filters anyway.
                    (4..TWO_EDIT_LENGTH).contains(&token.chars().count())
                        && !is_gram(token)
                        && drivers
                            .iter()
                            .any(|(_, driver, _)| *driver != Driver::Token(token))
                        && (missing == 0 || !known.iter().any(|(word, _)| word == token))
                })
                .collect();
            let found =
                join_all(checked.iter().map(|token| self.neighbour_signatures(token))).await;
            for (token, signatures) in checked.into_iter().zip(found) {
                if let Some(signatures) = signatures {
                    near.push((token, signature_bits(token), signatures));
                }
            }
        }
        let near = &near;
        // A word being typed: the record must have a word that begins with
        // it. Its three-letter list alone says "moz", not "mozambique".
        let completions = match prefix {
            Some(token) => self.completions(token).await,
            None => None,
        };
        let completions = &completions;
        // Typeahead from the three-letter list: also read the lists of the
        // words that begin with what was typed, to know which candidates
        // have one. (Not near a point: there the list is read in windows.)
        let mut unread: Vec<u64> = Vec::new();
        let mut checked = false;
        let widened = self.completions.get() == 2;
        // The typed word's letters four to six, checked on a prefix list's
        // own entries where the index has them.
        let continues = prefix
            .filter(|_| self.tables.prefix_continuations && self.completions.get() != 0)
            .map_or(0, |token| typed_continuation_bits(token));
        if self.completions.get() == 1
            && continues == 0
            && points.is_empty()
            && drivers.len() == 1
            && drivers[0].1 == Driver::Prefix
        {
            if let Some((lists, rest)) = completing.take() {
                if rest.len() <= COMPLETION_TERMS {
                    drivers.extend(lists.into_iter().map(|list| (list, Driver::Completion, 0)));
                    unread = rest;
                    checked = true;
                }
            }
        }
        let mut matching: HashSet<u32> = HashSet::new();
        // The drivers are independent: read their lists together.
        let (known, points) = (&known, &points);
        let (region_codes, country_codes, city_hashes) =
            (&region_codes, &country_codes, &city_hashes);
        let per_driver = join_all(
            drivers
                .iter()
                .map(|(layout, stands_for, budget)| async move {
                    let others: Vec<u64> = known
                        .iter()
                        .filter(|(token, _)| *stands_for != Driver::Token(token))
                        .map(|(token, _)| signature_bits(token))
                        .collect();
                    let numbered = interpretation.number.is_some();
                    let accept = |entry: &Entry| {
                        if !query.filters.possible(entry) {
                            return false;
                        }
                        let is_division = entry.flags & FLAG_DIVISION != 0;
                        // A numbered reading is of streets only; an address
                        // street answers nothing else.
                        if numbered {
                            if entry.flags & (FLAG_ADDRESS | FLAG_STREET) == 0 {
                                return false;
                            }
                        } else if interpretation.postcode.is_some() {
                            // A postcode after a name is among the words
                            // of address streets; alone, it is its own
                            // place row.
                            if (entry.flags & FLAG_ADDRESS == 0) != postcode_alone {
                                return false;
                            }
                        } else if entry.flags & FLAG_ADDRESS != 0 {
                            return false;
                        }
                        // A division named with its parent ("vista ca") must be
                        // in a region or country of that code, or inside a
                        // smaller area the parent words resolved to. Without
                        // this the few divisions that get verified are the
                        // world's most prominent Vistas, not California's.
                        if is_division
                            && has_parent
                            && !region_codes.contains(&entry.locality)
                            && !country_codes.contains(&entry.country)
                            && !areas.iter().any(|area| {
                                area.region_code.is_none()
                                    && area.country_code.is_none()
                                    && area.covers(entry.lat(), entry.lon())
                            })
                        {
                            return false;
                        }
                        // The locality words must match the record's own city
                        // text, or name a division whose box holds the record
                        // (containment proper is checked on the record). A
                        // division's context is checked on its record.
                        if locality != 0
                            && !city_hashes.contains(&entry.locality)
                            && !(self.tables.postal_aliases
                                && entry.flags & FLAG_ADDRESS != 0
                                && entry.country != 0
                                && city_hashes
                                    .iter()
                                    .any(|&hash| postal_tag(hash) == entry.country))
                            && !is_division
                            && !areas
                                .iter()
                                .any(|area| area.covers(entry.lat(), entry.lon()))
                        {
                            return false;
                        }
                        if *stands_for == Driver::Prefix && self.tables.prefix_continuations {
                            // Level 2 leaves such entries out; level 1 keeps
                            // the candidates as they were and only spares
                            // their records (below).
                            if widened && entry.prefix_sig & continues != continues {
                                return false;
                            }
                        } else if entry.prefix_sig & prefix_bits != prefix_bits {
                            return false;
                        }
                        // Level 2 leaves out a record with no word that
                        // begins with what is being typed; level 1 keeps
                        // the candidates as they were and spares its record.
                        if widened
                            && completions.as_ref().is_some_and(|signatures| {
                                !signatures.iter().any(|bits| entry.name_sig & bits == *bits)
                            })
                        {
                            return false;
                        }
                        let misses = others
                            .iter()
                            .filter(|bits| entry.name_sig & **bits != **bits)
                            .count();
                        if misses > *budget {
                            return false;
                        }
                        // Every word the record lacks (a known one it may
                        // miss, or one not in the index at all) must be one
                        // edit from a word it has.
                        near.iter().all(|(token, own, signatures)| {
                            *stands_for == Driver::Token(token)
                                || entry.name_sig & own == *own
                                || signatures.iter().any(|bits| entry.name_sig & bits == *bits)
                        })
                    };
                    let max_radius = if matches!(stands_for, Driver::Prefix | Driver::Completion) {
                        PREFIX_WINDOW_RADIUS
                    } else {
                        i64::MAX
                    };
                    let wide_parent = areas
                        .iter()
                        .any(|area| area.region_code.is_some() || area.country_code.is_some());
                    // A viewbox asks for local suggestions and still allows
                    // navigation to a distant landmark by its full name.
                    let also_top = (query.viewbox.is_some()
                        || *stands_for == Driver::Prefix
                        || (wide_parent && proximity.is_none()))
                        && !points.is_empty()
                        && layout.top_entries() > 0;
                    // Whether the top of the list is read too is known
                    // before the windows are: both go out together.
                    let windows = self.gather(layout, points, &accept, max_radius, false);
                    let top = async {
                        if also_top {
                            self.gather(layout, &[], &accept, max_radius, true).await
                        } else {
                            Vec::new()
                        }
                    };
                    let (mut entries, top) = if self.together.get() {
                        futures_util::future::join(windows, top).await
                    } else {
                        (windows.await, top.await)
                    };
                    if also_top {
                        // Typeahead reads a prefix list near the point only, so
                        // also take its most prominent entries anywhere: that is
                        // how "Par" typed in Seattle still offers Paris. Likewise
                        // when the place named is a whole region or country: a
                        // window around its centre would miss "Vista" in "Vista
                        // CA", so the list's most prominent entries are read too.
                        entries.extend(top);
                    }
                    entries
                }),
        )
        .await;
        for (entries, (_, stands_for, _)) in per_driver.iter().zip(&drivers) {
            if *stands_for == Driver::Completion && !widened {
                matching.extend(entries.iter().map(|entry| entry.doc));
            }
        }
        for (entries, (_, stands_for, _)) in per_driver.into_iter().zip(&drivers) {
            if *stands_for == Driver::Completion && !widened {
                continue;
            }
            for entry in entries {
                let mut pre = f64::from(entry.prominence) / 255.0 * 0.5
                    + f64::from(entry.signals.count_ones()) * 0.03;
                let name_tokens = usize::from(entry.flags & FLAG_NAME_TOKENS_MASK);
                if prefix.is_none() && name_tokens == interpretation.sequence.len() {
                    pre += 1.0;
                } else if other_name_trial()
                    && prefix.is_none()
                    && name_tokens < interpretation.sequence.len()
                    && entry.prominence >= OTHER_NAME_WEIGHT
                    && entry.flags & (FLAG_DIVISION | FLAG_ADDRESS) == 0
                {
                    // Its shortest name with this word is shorter than what
                    // was typed, so it answers through a longer other name:
                    // a record of this weight is read with the exact ones.
                    pre += 1.0;
                } else if name_tokens > interpretation.sequence.len() {
                    pre -= 0.05 * (name_tokens - interpretation.sequence.len()).min(6) as f64;
                }
                if entry.flags & FLAG_BRAND_ONLY != 0 && interpretation.postcode.is_none() {
                    pre -= 0.1;
                }
                // A record under the postcode typed is the few the query
                // can mean: read before the house-number blocks are spent
                // on streets of another reading.
                if interpretation.postcode.is_some() {
                    pre += 2.0;
                }
                if entry.flags & FLAG_ADDRESS != 0 {
                    // "1600 Pennsylvania Avenue" is on "Pennsylvania Avenue
                    // Northwest": the streets called exactly "Pennsylvania
                    // Avenue" must not fill the list before it is read.
                    pre += 0.6;
                } else if interpretation.number.is_some() && self.ordinals_on.get() {
                    // A street standing in for a house number is read after
                    // the addresses, also one with exactly the name typed.
                    pre -= 1.0;
                }
                let is_division = entry.flags & FLAG_DIVISION != 0;
                if is_division {
                    pre += division_bonus(f64::from(entry.prominence)) * 2.0;
                } else if locality != 0 {
                    pre += 0.5;
                    // Its city is the locality words exactly, or it is
                    // inside a place they name: either beats its city
                    // being only the first of those words.
                    if entry.locality == locality
                        || areas
                            .iter()
                            .any(|area| area.covers(entry.lat(), entry.lon()))
                    {
                        pre += 0.3;
                    }
                }
                if let Some((lon, lat)) = proximity {
                    let distance = haversine_km(lat, lon, entry.lat(), entry.lon());
                    pre += match query.viewbox {
                        Some(view) => {
                            1.5 * view.weight(entry.lon(), entry.lat(), 5.0 / (5.0 + distance))
                        }
                        None => 1.5 * 5.0 / (5.0 + distance),
                    };
                }
                let candidate = Candidate {
                    entry,
                    interpretation: index,
                    pre,
                    doomed: (checked
                        && !matching.contains(&entry.doc)
                        && !unread.iter().any(|bits| entry.name_sig & bits == *bits))
                        || (*stands_for == Driver::Prefix
                            && entry.prefix_sig & continues != continues)
                        // Found through another word of the query: it must
                        // still have a word that begins with the typed one.
                        // (Not in the typo passes: there the typed word
                        // may itself be the misspelled one.)
                        || (matches!(stands_for, Driver::Token(_) | Driver::Pair)
                            && matches!(mode, Mode::Strict | Mode::IgnoreLocality)
                            && completions.as_ref().is_some_and(|signatures| {
                                !signatures.iter().any(|bits| entry.name_sig & bits == *bits)
                            })),
                };
                match pool.get(&(entry.doc, index)) {
                    Some(existing) if existing.pre >= pre => {}
                    _ => {
                        pool.insert((entry.doc, index), candidate);
                    }
                }
            }
        }
        pool
    }

    fn outside_block(&self, candidate: &Candidate, query: &Query<'_>) -> bool {
        let entry = &candidate.entry;
        self.tables.split_search
            && entry.flags & FLAG_ADDRESS != 0
            && entry.prefix_sig != u32::MAX
            && query.filters.bbox.is_some_and(|b| !b.overlaps_block(entry))
    }

    /// Verify finalists in batches, best pre-ranked first, and stop once the
    /// requested number of results is confirmed. Records are the most
    /// expensive thing a query reads, so most queries should fetch about
    /// `limit` of them rather than every finalist.
    async fn verify(
        &self,
        candidates: Vec<Candidate>,
        interpretations: &[Interpretation],
        query: &Query<'_>,
        mode: Mode,
        scope: &Scope<'_>,
    ) -> Vec<Hit> {
        let mut hits: Vec<Hit> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let candidates: Vec<Candidate> = candidates
            .into_iter()
            .filter(|candidate| !candidate.doomed)
            .collect();
        // Each finalist is usually its own record read, so after the first
        // batch only the shortfall (and a little over) is fetched.
        let mut rest = &candidates[..];
        let mut size = query.limit.max(VERIFY_BATCH_MIN);
        // A query with a house number can confirm `NUMBER_BLOCKS` address
        // streets at most: their records are read in one round, not three.
        if self.ordinals_on.get()
            && candidates
                .first()
                .is_some_and(|candidate| candidate.entry.flags & FLAG_ADDRESS != 0)
        {
            size = size.max(NUMBER_BLOCKS);
        }
        // The first round: the records of the first batch (or further
        // ahead), and beside them the house numbers that batch will want.
        let first = size.min(candidates.len());
        let wanted = if mode == Mode::Strict && !self.record_ahead_strict.get() {
            0
        } else {
            self.record_ahead.get()
        };
        let ahead = wanted.min(candidates.len()).max(first);
        // In two steps: the first batch ends with the nth address street.
        let step = self.numbers_first.get();
        let numbered =
            |candidate: &Candidate| interpretations[candidate.interpretation].number.is_some();
        let mut first_step = 0;
        if step > 0 {
            let mut streets = 0;
            for (at, candidate) in candidates[..first].iter().enumerate() {
                if numbered(candidate) && candidate.entry.flags & FLAG_ADDRESS != 0 {
                    streets += 1;
                    if streets == step {
                        first_step = at + 1;
                        break;
                    }
                }
            }
            // Fewer address streets than that: one step, as before.
            if first_step == first {
                first_step = 0;
            }
        }
        futures_util::future::join(
            self.read_records_ahead(&candidates[..ahead]),
            self.read_numbers_ahead(
                &candidates[..if first_step > 0 { first_step } else { first }],
                interpretations,
                query,
            ),
        )
        .await;
        if first_step > 0 {
            size = first_step;
        }
        let mut found_address = false;
        while !rest.is_empty() && hits.len() < query.limit {
            // Once the query's house-number blocks are used up, an address
            // street cannot be confirmed any more: its record is not read.
            // Nor, in two steps, once the address itself has been found.
            let spent = self.numbers_used.borrow().len() >= NUMBER_BLOCKS || found_address;
            let mut batch: Vec<Candidate> = Vec::with_capacity(size);
            let mut taken = 0;
            for candidate in rest {
                if batch.len() == size {
                    break;
                }
                taken += 1;
                if !(spent && candidate.entry.flags & FLAG_ADDRESS != 0 && numbered(candidate)) {
                    batch.push(candidate.clone());
                }
            }
            rest = &rest[taken..];
            if batch.is_empty() {
                continue;
            }
            self.verify_batch(
                &batch,
                interpretations,
                query,
                mode,
                scope,
                &mut hits,
                &mut seen,
            )
            .await;
            size = (query.limit.saturating_sub(hits.len()) + 2).max(VERIFY_BATCH_SPARE);
            if first_step > 0 {
                found_address = hits.iter().any(|hit| hit.numbered == Numbered::Address);
                // The rest of what was the first batch.
                if rest.len() + first > candidates.len() {
                    size = size.max(first - first_step);
                }
            }
        }
        let global_name = !query.autocomplete
            && query.proximity.is_none()
            && mode == Mode::Strict
            && hits.iter().all(|h| h.numbered == Numbered::No);
        if global_name {
            corroborate(&mut hits, query.text);
        }
        // "1600 Pennsylvania Avenue, Washington DC": the address is on
        // "Pennsylvania Avenue Northwest", so the street called exactly
        // "Pennsylvania Avenue" scored higher. An address whose number,
        // street and place all match is what was asked for: no street
        // standing in for a number comes before it.
        let address = hits
            .iter()
            .filter(|hit| hit.numbered == Numbered::Address)
            .map(|hit| hit.score)
            .fold(f64::NEG_INFINITY, f64::max);
        if self.ordinals_on.get() && address.is_finite() {
            for hit in &mut hits {
                if hit.numbered == Numbered::StandIn && hit.score >= address - 0.01 {
                    hit.score = address - 0.01;
                }
            }
        }
        hits.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then(left.id.cmp(&right.id))
        });
        if global_name {
            self.prefer_landmark(&mut hits, &candidates, interpretations, query, scope)
                .await;
        }
        hits.truncate(query.limit);
        hits
    }

    #[allow(clippy::too_many_arguments)]
    async fn verify_batch(
        &self,
        candidates: &[Candidate],
        interpretations: &[Interpretation],
        query: &Query<'_>,
        mode: Mode,
        scope: &Scope<'_>,
        hits: &mut Vec<Hit>,
        seen: &mut HashSet<String>,
    ) {
        if self.stopping() {
            return;
        }
        let typed_words = crate::text::tokens_as_written(query.text);
        let docs: Vec<u32> = candidates
            .iter()
            .map(|candidate| candidate.entry.doc)
            .collect();
        let lines = self.fetch_records(&docs).await;
        // The house-number blocks this batch's address streets will be asked
        // for, read together instead of one per candidate.
        if self.tables.has_numbers {
            let room = NUMBER_BLOCKS.saturating_sub(self.numbers_used.borrow().len());
            let mut blocks: Vec<(u64, usize)> = Vec::new();
            for candidate in candidates {
                if interpretations[candidate.interpretation].number.is_none()
                    || self.outside_block(candidate, query)
                {
                    continue;
                }
                let pointer = lines
                    .get(&candidate.entry.doc)
                    .and_then(|line| split_row(line))
                    .filter(|fields| fields[FIELD_KIND] == "address")
                    .and_then(|fields| parse_pointer(fields[0]));
                if let Some(block) = pointer {
                    if blocks.len() < room && !blocks.contains(&block) {
                        blocks.push(block);
                    }
                }
            }
            join_all(
                blocks
                    .into_iter()
                    .map(|(offset, length)| self.number_block(offset, length)),
            )
            .await;
        }
        for candidate in candidates {
            let Some(line) = lines.get(&candidate.entry.doc) else {
                continue;
            };
            let Some(fields) = split_row(line) else {
                continue;
            };
            let interpretation = &interpretations[candidate.interpretation];
            if scope.recovered
                && (fields[FIELD_KIND] != "address"
                    || tokenize_query(fields[1]) != interpretation.sequence
                    || if interpretation.postcode.is_some() {
                        fields[6] != "BR"
                    } else {
                        tokenize_query(fields[4]) != interpretation.locality
                    })
            {
                continue;
            }
            let unqualified;
            let mut given = None;
            if fields[FIELD_KIND] == "address" && interpretation.number.is_some() {
                if let Some(local) = scope.local {
                    if fields[6] != local.country {
                        continue;
                    }
                    if let Some(parts) = &local.parts {
                        // Never let a secondary reading lose a number component,
                        // even when the town exceeded the locality word budget.
                        if scope.multipart != Some(candidate.interpretation)
                            || tokenize_query(fields[1]) != interpretation.sequence
                        {
                            continue;
                        }
                        given = Some(parts.number.as_str());
                    }
                } else if self.written_on.get() && self.tables.numbers_newer && !query.autocomplete
                {
                    unqualified = crate::written::unqualified_number(query.text, fields[6]);
                    given = unqualified.as_deref();
                }
            } else if scope.multipart == Some(candidate.interpretation) {
                continue;
            }
            let division = is_division(&fields);
            let brand_tokens = tokenize(fields[2]);
            let brand_len = tokenize_query(fields[2]).len();
            // A record answers to any of its names; score it by the best.
            // The primary name and the English one count in full; a match
            // on any other alternate is real but less likely to be meant,
            // least of all while the word is still being typed.
            let alternate_penalty = if interpretation.prefix_last {
                0.20
            } else {
                0.08
            };
            let alternates = fields[FIELD_ALT_NAMES]
                .split('|')
                .enumerate()
                .filter(|(_, name)| !name.is_empty())
                .map(|(slot, name)| {
                    let own = slot == 0
                        || (other_name_trial()
                            && !interpretation.prefix_last
                            && fields[0].starts_with("base:")
                            && fields[7].parse::<u8>().unwrap_or(0) >= OTHER_NAME_WEIGHT
                            && tokenize_query(name) == interpretation.sequence);
                    (name, if own { 0.0 } else { alternate_penalty })
                });
            // A reading with a postcode: the street must have it among its
            // own; a postcode and nothing else is its place row, or (with a
            // house number) any street under it.
            if let Some(code) = &interpretation.postcode {
                // A postcode with nothing or only a number beside it is
                // taken as typed or not at all: the wider passes would make
                // "7011 11th Avenue, New Yo" house 11 in Belgian 7011.
                if interpretation.name.is_empty() && mode != Mode::Strict {
                    continue;
                }
                let fits = match fields[FIELD_KIND] {
                    "address" => {
                        brand_tokens.contains(code)
                            && !(interpretation.name.is_empty() && interpretation.number.is_none())
                    }
                    "postcode" => {
                        interpretation.name.is_empty()
                            && interpretation.number.is_none()
                            && tokenize(fields[1]).concat() == *code
                    }
                    _ => false,
                };
                if !fits {
                    continue;
                }
            }
            let named = if interpretation.name.is_empty() {
                // Nothing but the postcode was typed: the whole of it.
                Some((0.80, 1.0, fields[1]))
            } else {
                std::iter::once((fields[1], 0.0))
                    .chain(alternates)
                    .filter_map(|(name, penalty)| {
                        name_score(
                            interpretation,
                            mode,
                            name,
                            &brand_tokens,
                            brand_len,
                            self.typing_cover.get(),
                        )
                        .map(|(score, completion)| (score - penalty, completion, name))
                    })
                    .max_by(|left, right| left.0.total_cmp(&right.0))
            };
            let Some((mut score, completion, name_matched)) = named else {
                continue;
            };
            // In Taiwan a numbered lane or alley has its own house numbers.
            // 三民路７巷 must not supply a house requested on 三民路. A complete
            // CJK street can be a single trigram.
            let taiwan_house = fields[6] == "TW"
                && fields[FIELD_KIND] == "address"
                && interpretation.number.is_some()
                && !interpretation.sequence.is_empty()
                && !query.autocomplete;
            let exact_name = !interpretation.prefix_last
                && (interpretation.sequence.len() >= 2 || taiwan_house)
                && tokenize_query(name_matched) == interpretation.sequence;
            if taiwan_house && !exact_name {
                continue;
            }
            let whole_name = exact_name && interpretation.sequence.len() >= 2;
            let locality_matched =
                if interpretation.postcode.is_some() && interpretation.locality.is_empty() {
                    true
                } else if interpretation.locality.is_empty() {
                    false
                } else if division {
                    // Every word typed after the name is one of its ancestors'.
                    let context = tokenize(fields[4]);
                    interpretation
                        .locality
                        .iter()
                        .all(|token| context.contains(token))
                } else {
                    let lat: f64 = fields[8].parse().unwrap_or(0.0);
                    let lon: f64 = fields[9].parse().unwrap_or(0.0);
                    self.city_text_matches(&fields, &interpretation.locality)
                        .await
                        || scope.areas[candidate.interpretation].iter().any(|area| {
                            if area.extent.is_some() {
                                // The record was stamped with every division
                                // whose area contains it.
                                fields[FIELD_EXTRA]
                                    .split(' ')
                                    .any(|short| short == area.short_id)
                            } else {
                                // A nearby town can repeat the exact same street grid.
                                // For a multipart reading require a matching city,
                                // postal alias or actual containment above.
                                scope.multipart != Some(candidate.interpretation)
                                    && area.covers(lat, lon)
                            }
                        })
                };
            if !interpretation.locality.is_empty() && !locality_matched {
                if mode != Mode::IgnoreLocality {
                    continue;
                }
                if interpretation.number.is_some()
                    && scope.contradicts(interpretations, &interpretation.locality, fields[5])
                {
                    continue;
                }
            }
            if locality_matched {
                score += 0.10;
                // Of two records with one name in one town, the one that
                // says so itself is the likelier to be meant.
                if !division && tokenize_query(fields[4]) == interpretation.locality {
                    score += 0.02;
                }
            }
            // Of names that differ only in accents or punctuation ("U-Can-Tan",
            // "U Can Tan"), the one written as it was typed.
            if !interpretation.typed.is_empty()
                && std::iter::once(fields[1])
                    .chain(fields[FIELD_ALT_NAMES].split('|'))
                    .any(|name| name.trim().to_lowercase() == interpretation.typed)
            {
                score += EXACT_FORM_BONUS;
            }
            // Index v9 keeps "straat" and "straße", "5th" and "fifth", "Sta"
            // and "Santa" as one word. A record that matches a typed word
            // only in that one form, not as it is written, gives way to one
            // written as typed: as much as a respelled reading does in v8.
            if crate::text::one_form() && !interpretation.sequence.is_empty() {
                let written = crate::text::tokens_as_written(name_matched);
                let unfinished = typed_words.last().filter(|_| interpretation.prefix_last);
                let other_form = typed_words.iter().any(|word| {
                    let folded = crate::text::in_one_form(std::slice::from_ref(word));
                    folded.len() == 1
                        && interpretation.sequence.contains(&folded[0])
                        && !written.contains(word)
                        && !(unfinished == Some(word)
                            && written.iter().any(|name| name.starts_with(word.as_str())))
                });
                if other_form {
                    // A name of one word has nothing to abbreviate: "STA"
                    // the company is not "Santa". It stays findable, well
                    // behind names that are written as typed.
                    let lone = if written.len() == 1 { 2.0 } else { 1.0 };
                    score -= OTHER_FORM_PENALTY * lone;
                }
            }
            if interpretation.respelled {
                score -= RESPELLED_PENALTY;
            }
            // A named building is usually the footprint of a place that has
            // its own record: offer the place first, the building next.
            if fields[FIELD_KIND] == "building" {
                score -= 0.04;
            }
            // A numbered reading: the address street must have the number;
            // a road street stands in, marked down, when none does.
            let mut found: Option<NumberRow> = None;
            // "98765 SW 102nd St Miami": the street is in the town asked
            // for and its numbers were read, but this one is not among
            // them. The street itself is the answer, as a street.
            let mut address_stand_in = false;
            if let Some(number) = &interpretation.number {
                match fields[FIELD_KIND] {
                    "address" => {
                        let partial = interpretation.number_last
                            && query.autocomplete
                            && ends_mid_word(query.text);
                        let context_code = if self.tables.numbers_newer && !fields[2].is_empty() {
                            scope
                                .removed_postcode
                                .or_else(|| interpretation.context_postcode())
                        } else {
                            None
                        };
                        let code = scope
                            .local
                            .and_then(|local| local.postcode.as_deref())
                            .or(interpretation.postcode.as_deref())
                            .or(context_code);
                        // City matching can ignore a trailing numeric word.
                        // Keep a known Brazilian CEP binding even in that
                        // reading, before choosing between units.
                        let trailing_cep = interpretation.locality.last().filter(|word| {
                            fields[6] == "BR"
                                && matches!(word.len(), 7 | 8)
                                && word.bytes().all(|b| b.is_ascii_digit())
                                && query.text.split_whitespace().next_back() == Some(word.as_str())
                        });
                        found = self
                            .house_number(
                                fields[0],
                                fields[6],
                                number,
                                partial,
                                code,
                                given,
                                trailing_cep.map(String::as_str),
                                self.outside_block(candidate, query),
                                query.filters.bbox,
                            )
                            .await;
                        if scope.recovered && found.as_ref().is_none_or(|row| row.number != *number)
                        {
                            continue;
                        }
                        // A postcode with only a number must yield that exact
                        // address. Keep street fallback for Japanese addresses
                        // whose final number component is missing in newer data.
                        if found.is_none()
                            && (interpretation.name.is_empty()
                                || (given.is_some() && fields[6] != "JP"))
                        {
                            continue;
                        }
                        if found.is_some() {
                            score += 0.05;
                        } else {
                            let looked = parse_pointer(fields[0]).is_some_and(|(offset, _)| {
                                self.numbers_used.borrow().contains(&offset)
                            });
                            if !(self.stand_in_on.get()
                                && looked
                                && locality_matched
                                && mode != Mode::IgnoreLocality)
                            {
                                continue;
                            }
                            address_stand_in = true;
                            score -= 0.22;
                        }
                    }
                    "street" => score -= 0.20,
                    _ => continue,
                }
            } else if fields[FIELD_KIND] == "address" {
                // "Keizersgracht, 1015 CJ": the street under that postcode,
                // returned as a street.
                address_stand_in = true;
            }
            if mode == Mode::IgnoreLocality {
                score -= 0.25;
            }
            let prominence: f64 = fields[7].parse().unwrap_or(0.0);
            let signals: u32 = fields[10].parse().unwrap_or(0);
            score += 0.15 * prominence / 255.0 + 0.01 * f64::from(signals.count_ones());
            if division {
                // "Ora" is three letters of "Orange County": not yet a
                // reason to put a county above what is nearby.
                // A point favors what is near over a distant country
                // half typed. A viewport still supports global navigation
                // so it keeps the global completion curve.
                let power = if query.proximity.is_some() && query.viewbox.is_none() {
                    2.0
                } else {
                    self.typing_power.get()
                };
                score += division_bonus(prominence) * completion.powf(power);
                // The whole query is this division's name, word for word
                // ("Volgograd Oblast"): it is meant, rather than the city
                // of Volgograd found inside it, or a street or a business.
                // A city and the region named after it ("Ruse", "Setif"):
                // the city is what the bare name usually means.
                if fields[3] == "locality"
                    && completion == 1.0
                    && interpretation.locality.is_empty()
                {
                    score += CITY_OVER_REGION_BONUS * division_bonus(prominence) / 0.25;
                }
                if whole_name && interpretation.locality.is_empty() {
                    score += WHOLE_DIVISION_BONUS * division_bonus(prominence) / 0.25;
                }
            }
            let (lat, lon) = match &found {
                Some(row) => (row.lat, row.lon),
                None => (
                    fields[8].parse().unwrap_or(0.0),
                    fields[9].parse().unwrap_or(0.0),
                ),
            };
            let kind = match fields[FIELD_KIND] {
                _ if address_stand_in => "street",
                "" => "poi",
                kind => kind,
            };
            if !query.filters.matches(kind, fields[3], lon, lat) {
                continue;
            }
            let (housenumber, street) = match &found {
                Some(row) => (row.house_label(), fields[1].to_string()),
                None => (String::new(), String::new()),
            };
            let (id, name) = match &found {
                Some(row) if interpretation.number_last => {
                    (row.id.clone(), format!("{} {}", fields[1], row.label()))
                }
                Some(row) => (row.id.clone(), format!("{} {}", row.label(), fields[1])),
                // One street of one town is often several address records
                // (one per postcode): offered once.
                // Index v9: the road of the same name gives the street its
                // id.
                None if address_stand_in => (
                    pointer_road(fields[0]).map_or_else(
                        || {
                            format!(
                                "street:{}|{}|{}",
                                fields[1].to_lowercase(),
                                fields[4].to_lowercase(),
                                fields[5]
                            )
                        },
                        str::to_string,
                    ),
                    fields[1].to_string(),
                ),
                None => (fields[0].to_string(), fields[1].to_string()),
            };
            let distance_km = query
                .proximity
                .map(|(point_lon, point_lat)| haversine_km(point_lat, point_lon, lat, lon));
            if let Some(distance) = distance_km {
                let weight = if interpretation.prefix_last {
                    0.45
                } else {
                    0.30
                };
                match query.viewbox {
                    Some(_) if locality_matched => {}
                    Some(view) => score += weight * view.weight(lon, lat, 5.0 / (5.0 + distance)),
                    None => score += weight * 5.0 / (5.0 + distance),
                }
            }
            if !seen.insert(id.clone()) {
                // Already a hit under another reading of the query: keep the
                // better-scoring one.
                match hits.iter_mut().find(|hit| hit.id == id) {
                    Some(existing) if existing.score < score => {
                        existing.score = score;
                        existing.exact_reading = whole_name.then_some(candidate.interpretation);
                    }
                    _ => {}
                }
                continue;
            }
            hits.push(Hit {
                id,
                name,
                housenumber,
                unit: found
                    .as_ref()
                    .map_or_else(String::new, |row| row.unit.clone()),
                street,
                // An address street has its postcodes where a place has its
                // brand.
                brand: if fields[FIELD_KIND] == "address" {
                    String::new()
                } else {
                    fields[2].to_string()
                },
                category: if address_stand_in {
                    "street".to_string()
                } else {
                    fields[3].to_string()
                },
                locality: if division {
                    String::new()
                } else {
                    fields[4].to_string()
                },
                region: fields[5].to_string(),
                country: fields[6].to_string(),
                lat,
                lon,
                score,
                distance_km,
                match_kind: match mode {
                    Mode::Strict => "strict",
                    Mode::OneTypo | Mode::Fuzzy => "one_typo",
                    Mode::IgnoreLocality => "ignored_locality",
                },
                kind: kind.to_string(),
                prominence,
                locality_matched,
                exact_reading: whole_name.then_some(candidate.interpretation),
                extra: fields[FIELD_EXTRA].to_string(),
                postcode: found
                    .as_ref()
                    .map_or_else(String::new, |row| row.postcode.clone()),
                numbered: match (&found, fields[FIELD_KIND]) {
                    (Some(_), _) if locality_matched && mode != Mode::IgnoreLocality => {
                        Numbered::Address
                    }
                    (None, "street") if interpretation.number.is_some() => Numbered::StandIn,
                    (None, _) if address_stand_in => Numbered::StandIn,
                    _ => Numbered::No,
                },
            });
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Every name token present, locality (if any) equal.
    Strict,
    /// One name token may be misspelled: drop it from the filter and drive
    /// from the other words.
    OneTypo,
    /// One name token may be misspelled: drive from the lists of terms one
    /// edit away from it. Costs the deletion-key lookups, so it runs last.
    Fuzzy,
    /// Trailing tokens were taken as a locality but the record's does not
    /// have to match.
    IgnoreLocality,
}

/// What a driving posting list stands for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver<'a> {
    /// The list of one word that begins with the word being typed, read to
    /// learn which records have such a word; not a source of candidates.
    Completion,
    /// One of the query's own words (or a term one edit from it).
    Token(&'a String),
    /// Records with a name word starting with the typed prefix.
    Prefix,
    /// Records with two of the query's words side by side.
    Pair,
}

/// Whether tokens run together could be a postcode: letters and digits, at
/// least one digit, of a postcode's length.
fn postcode_shaped(code: &str) -> bool {
    (POSTCODE_MIN_CHARS..=POSTCODE_MAX_CHARS).contains(&code.chars().count())
        && code.chars().any(|ch| ch.is_ascii_digit())
        && code.chars().all(char::is_alphanumeric)
}

/// A postcode typed after a street is this long, without its spaces.
const POSTCODE_MIN_CHARS: usize = 4;
const POSTCODE_MAX_CHARS: usize = 10;

const ORDINAL_ONES: [&str; 19] = [
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
];
const ORDINAL_TENS: [(&str, &str); 8] = [
    ("twenty", "twentieth"),
    ("thirty", "thirtieth"),
    ("forty", "fortieth"),
    ("fifty", "fiftieth"),
    ("sixty", "sixtieth"),
    ("seventy", "seventieth"),
    ("eighty", "eightieth"),
    ("ninety", "ninetieth"),
];
/// Street-type words as a query's tokens have them (see `abbreviation`).
const STREET_TYPES: [&str; 16] = [
    "st", "ave", "av", "rd", "dr", "blvd", "ln", "ct", "pl", "ter", "pkwy", "cir", "way", "alley",
    "loop", "sq",
];
/// The highest street number written out or given an ending.
const ORDINAL_MAX: u32 = 250;

/// How a numbered street's number is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OrdinalForm {
    /// "5th", "42nd"
    Ending,
    /// "05th": some sources pad one digit to two.
    Padded,
    /// "5", only before a street-type word
    Bare,
    /// "fifth", "forty second"
    Word,
}

/// The numbered word that begins at `at`, if any: its number, its form and
/// how many tokens it takes. A spelled-out or bare number counts only before
/// a street-type word or in a reading that has a house number ("second cup"
/// is a cafe, "route 9" is not Ninth).
fn ordinal_at(sequence: &[String], at: usize, numbered: bool) -> Option<(u32, OrdinalForm, usize)> {
    let token = sequence.get(at)?.as_str();
    let street_next = |after: usize| {
        sequence
            .get(at + after)
            .is_some_and(|next| STREET_TYPES.contains(&next.as_str()))
    };
    let digits = token.trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
    let ending = &token[digits.len()..];
    if !digits.is_empty() && digits.len() <= 3 && digits.chars().all(|ch| ch.is_ascii_digit()) {
        let number: u32 = digits.parse().ok()?;
        if number == 0 || number > ORDINAL_MAX {
            return None;
        }
        return match ending {
            "st" | "nd" | "rd" | "th" if digits.starts_with('0') => {
                Some((number, OrdinalForm::Padded, 1))
            }
            "st" | "nd" | "rd" | "th" => Some((number, OrdinalForm::Ending, 1)),
            "" if street_next(1) => Some((number, OrdinalForm::Bare, 1)),
            _ => None,
        };
    }
    let one = |word: &str| {
        ORDINAL_ONES
            .iter()
            .position(|known| *known == word)
            .map(|at| at as u32 + 1)
    };
    if let Some(number) = one(token) {
        return (numbered || street_next(1)).then_some((number, OrdinalForm::Word, 1));
    }
    for (tens_at, (tens, whole)) in ORDINAL_TENS.iter().enumerate() {
        let base = (tens_at as u32 + 2) * 10;
        if token == *whole {
            return (numbered || street_next(1)).then_some((base, OrdinalForm::Word, 1));
        }
        if token == *tens {
            let unit = sequence
                .get(at + 1)
                .and_then(|next| one(next))
                .filter(|n| *n < 10)?;
            return (numbered || street_next(2)).then_some((base + unit, OrdinalForm::Word, 2));
        }
    }
    None
}

/// A query's tokens after one was rewritten: letters and digits standing
/// alone side by side are one token, as the tokenizer makes them ("E 8 ST"
/// is searched as "e8 st").
fn join_single_letters(tokens: Vec<String>) -> Vec<String> {
    let mut joined: Vec<String> = Vec::with_capacity(tokens.len());
    let mut in_run = false;
    for token in tokens {
        let single = token.chars().count() == 1;
        match joined.last_mut() {
            Some(last) if single && in_run => last.push_str(&token),
            _ => joined.push(token),
        }
        in_run = single;
    }
    joined
}

/// The tokens of a street number in one form.
fn ordinal_tokens(number: u32, form: OrdinalForm) -> Option<Vec<String>> {
    let ending = match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    Some(match form {
        OrdinalForm::Ending => vec![format!("{number}{ending}")],
        OrdinalForm::Padded if number < 10 => vec![format!("0{number}{ending}")],
        OrdinalForm::Padded => return None,
        OrdinalForm::Bare => vec![number.to_string()],
        OrdinalForm::Word => match number {
            1..=19 => vec![ORDINAL_ONES[number as usize - 1].to_string()],
            20..=99 if number.is_multiple_of(10) => {
                vec![ORDINAL_TENS[number as usize / 10 - 2].1.to_string()]
            }
            20..=99 => vec![
                ORDINAL_TENS[number as usize / 10 - 2].0.to_string(),
                ORDINAL_ONES[number as usize % 10 - 1].to_string(),
            ],
            _ => return None,
        },
    })
}

/// A street reading with its first numbered word written every other way.
fn ordinal_variants(sequence: &[String], numbered: bool) -> Vec<Vec<String>> {
    let Some((at, (number, form, taken))) = (0..sequence.len())
        .find_map(|at| ordinal_at(sequence, at, numbered).map(|found| (at, found)))
    else {
        return Vec::new();
    };
    [
        OrdinalForm::Ending,
        OrdinalForm::Bare,
        OrdinalForm::Word,
        OrdinalForm::Padded,
    ]
    .into_iter()
    .filter(|other| *other != form)
    .filter_map(|other| ordinal_tokens(number, other))
    .map(|tokens| {
        let mut variant = sequence[..at].to_vec();
        variant.extend(tokens);
        variant.extend_from_slice(&sequence[at + taken..]);
        join_single_letters(variant)
    })
    .collect()
}

/// The other way of writing a compass word in a street name.
fn compass_other_form(token: &str) -> Option<&'static str> {
    Some(match token {
        "n" => "north",
        "s" => "south",
        "e" => "east",
        "w" => "west",
        "ne" => "northeast",
        "nw" => "northwest",
        "se" => "southeast",
        "sw" => "southwest",
        "north" => "n",
        "south" => "s",
        "east" => "e",
        "west" => "w",
        "northeast" => "ne",
        "northwest" => "nw",
        "southeast" => "se",
        "southwest" => "sw",
        _ => return None,
    })
}

/// Extra score for a division, growing with its size: nothing for a hamlet,
/// the full amount for a city of a few hundred thousand. A hamlet that
/// happens to be called "Target" should not outrank the shops.
fn division_bonus(prominence: f64) -> f64 {
    0.25 * ((prominence - 150.0) / 100.0).clamp(0.0, 1.0)
}

/// How well one of a record's names answers the interpretation's name
/// tokens, or `None` if a token is unaccounted for.
fn name_score(
    interpretation: &Interpretation,
    mode: Mode,
    name: &str,
    brand_tokens: &[String],
    brand_len: usize,
    typing_cover: f64,
) -> Option<(f64, f64)> {
    let name_tokens = tokenize(name);
    let name_sequence = tokenize_query(name);
    let mut in_name = 0usize;
    let mut in_brand = 0usize;
    let mut fuzzy = 0usize;
    let last = interpretation.name.len() - 1;
    for (position, token) in interpretation.name.iter().enumerate() {
        let is_prefix = interpretation.prefix_last && position == last;
        let within = |words: &[String]| {
            words.contains(token)
                || (is_prefix && words.iter().any(|word| word.starts_with(token.as_str())))
        };
        if within(&name_tokens) {
            in_name += 1;
        } else if within(brand_tokens) {
            in_brand += 1;
        } else if matches!(mode, Mode::OneTypo | Mode::Fuzzy)
            && fuzzy == 0
            && token.chars().count() >= 4
        {
            let limit = if token.chars().count() >= 9 { 2 } else { 1 };
            if !name_tokens
                .iter()
                .any(|word| edit_distance_within(token, word, limit).is_some())
            {
                return None;
            }
            fuzzy += 1;
        } else {
            return None;
        }
    }
    let matched = in_name + in_brand + fuzzy;
    let basis = if in_name + fuzzy >= in_brand {
        name_sequence.len()
    } else {
        brand_len
    };
    let mut coverage = (matched as f64 / basis.max(matched).max(1) as f64).min(1.0);
    // Typeahead: a name that begins with what was typed is covered by how
    // many of its letters are there, whether the rest is the end of a word
    // ("eiffel" of "Eiffelton") or further words ("Eiffel Tower").
    if typing_cover > 0.0 && interpretation.prefix_last && in_brand == 0 && fuzzy == 0 {
        let typed = interpretation.sequence.join(" ");
        let whole = name_sequence.join(" ");
        if whole.starts_with(&typed) {
            let share = typed.chars().count() as f64 / whole.chars().count().max(1) as f64;
            coverage = coverage.max(1.0 - typing_cover * (1.0 - share));
        }
    }
    // The query is the whole name, word for word.
    let exact = !interpretation.prefix_last && name_sequence == interpretation.sequence;
    let mut score = 0.55 * coverage + if exact { 0.25 } else { 0.0 };
    if interpretation.prefix_last {
        // Typeahead: what was typed so far is how the name begins.
        let typed = interpretation.sequence.join(" ");
        if name_sequence.join(" ").starts_with(&typed) {
            score += 0.20;
        }
    }
    score -= 0.12 * fuzzy as f64;
    if in_brand > 0 && in_name == 0 {
        score -= 0.05;
    }
    // How much of the word being typed is there so far.
    let completion = if interpretation.prefix_last {
        let typed = &interpretation.name[last];
        name_tokens
            .iter()
            .filter(|word| word.starts_with(typed.as_str()))
            .map(|word| typed.chars().count() as f64 / word.chars().count() as f64)
            .fold(0.0, f64::max)
    } else {
        1.0
    };
    Some((score, completion))
}

#[cfg(test)]
mod fuzzy_tests {
    use super::*;

    #[test]
    fn dictionary_pruning_keeps_every_kind_of_one_edit() {
        for typed in [
            "caféx", "caé", "cxfé", "cxafé", "cfaé", "caéf", "cafe", "caf",
        ] {
            assert!(
                may_have_neighbour(typed, "cafè", "cafê", &[signature_bits("café")]),
                "{typed}"
            );
        }
        assert!(may_have_neighbour(
            "さいとう",
            "さとい",
            "さとる",
            &[signature_bits("さという")]
        ));
        assert!(!may_have_neighbour(
            "deli",
            "cafa",
            "caf終",
            &[signature_bits("café")]
        ));
        assert!(!may_have_neighbour("ca", "cafettle", "cafez", &[]));
    }

    #[test]
    fn pruning_keeps_one_edit_at_every_character_boundary() {
        for term in ["cost", "clocks", "éclair", "さとう屋", "ab𐐨cde"] {
            let bits = [signature_bits(term)];
            let end = format!("{term}\0");
            let chars: Vec<_> = term.chars().collect();
            for i in 0..=chars.len() {
                let retained = |typed: Vec<char>| {
                    let typed: String = typed.into_iter().collect();
                    if typed != term {
                        assert!(
                            may_have_neighbour(&typed, term, &end, &bits),
                            "{typed} -> {term}"
                        );
                    }
                };
                let mut extra = chars.clone();
                extra.insert(i, 'ñ');
                retained(extra);
                if i < chars.len() {
                    let mut missing = chars.clone();
                    missing.remove(i);
                    retained(missing);
                    let mut replaced = chars.clone();
                    replaced[i] = 'ñ';
                    retained(replaced);
                }
                if i + 1 < chars.len() {
                    let mut swapped = chars.clone();
                    swapped.swap(i, i + 1);
                    retained(swapped);
                }
            }
        }
    }

    #[test]
    fn dictionary_pruning_requires_both_range_and_signature() {
        // "coast" and "costs" share "cost" but differ by two edits.
        let bits = [signature_bits("costs")];
        assert!(!may_have_neighbour("coast", "cost", "cosu", &bits));
        assert!(may_have_neighbour(
            "coast",
            "cost",
            "cosu",
            &[signature_bits("cost")]
        ));
        assert!(!may_have_neighbour(
            "coast",
            "coss",
            "cost",
            &[signature_bits("cost")]
        ));
        assert!(!may_have_neighbour("coast", "a", "z", &[]));
        // Keep the read if the range would take too much work to enumerate.
        assert!(may_have_neighbour("coast", "a", "終", &bits));
    }

    #[test]
    fn neighbours_outside_typo_index_lengths_need_no_signature() {
        assert!(may_have_neighbour("boat", "bat", "bau", &[]));
        let token = "é".repeat(24);
        assert!(may_have_neighbour(
            &token,
            &format!("{token}a"),
            &format!("{token}b"),
            &[]
        ));
    }
}

#[cfg(test)]
mod ordinal_tests {
    use super::*;

    fn tokens(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_string).collect()
    }

    fn variants(text: &str, numbered: bool) -> Vec<String> {
        ordinal_variants(&tokens(text), numbered)
            .into_iter()
            .map(|variant| variant.join(" "))
            .collect()
    }

    #[test]
    fn fifth_meets_5th_and_5() {
        assert_eq!(
            variants("fifth ave", true),
            ["5th ave", "5 ave", "05th ave"]
        );
        assert_eq!(
            variants("5th ave", true),
            ["5 ave", "fifth ave", "05th ave"]
        );
        assert_eq!(
            variants("5 ave", true),
            ["5th ave", "fifth ave", "05th ave"]
        );
    }

    #[test]
    fn forty_second_meets_42nd() {
        assert_eq!(
            variants("w forty second st", true),
            ["w 42nd st", "w 42 st"]
        );
        assert_eq!(variants("42nd st", false), ["42 st", "forty second st"]);
        assert_eq!(variants("112th st", false), ["112 st"]);
    }

    #[test]
    fn single_letters_join_as_the_tokenizer_joins_them() {
        assert_eq!(
            variants("e 8th st", true),
            ["e8 st", "e eighth st", "e 08th st"]
        );
    }

    #[test]
    fn words_that_only_look_numbered_are_left_alone() {
        // No house number and no street word after it.
        assert!(variants("second cup", false).is_empty());
        assert!(variants("route 9", false).is_empty());
        assert!(variants("main st", true).is_empty());
        // Too large to be a street's number.
        assert!(variants("1600th st", true).is_empty());
    }
}
