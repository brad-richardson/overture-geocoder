//! On-disk constants and the fixed-width posting entry.

/// Dedicated suggestions, address extents and layer-aware deletion keys.
/// Older readers reject this schema instead of silently misreading a block ID.
pub const SPLIT_SCHEMA: &str = "geocoder-proto-split-v1";
/// Address postings retain the full primary locality hash. The country
/// byte (used only on divisions) can prefilter a second locality.
pub const POSTAL_ALIASES: &str = "postal-city-v1";

pub fn postal_tag(hash: u16) -> u8 {
    (hash as u8).max(1)
}

pub fn postal_city<'a>(fields: &[&'a str; ROW_FIELDS]) -> Option<&'a str> {
    if fields[FIELD_KIND] == "address" {
        fields[10].strip_prefix("p:").filter(|s| !s.is_empty())
    } else {
        None
    }
}

/// 31-bit term IDs in 128-term blocks leave eight bits free.
pub const FUZZY_BLOCK_MASK: u32 = 0x00ff_ffff;

/// Bytes per posting entry.
pub const ENTRY_BYTES: usize = 28;
/// Entries per skip-table chunk. A geographic window read is whole chunks.
pub const CHUNK_ENTRIES: usize = 2048;
/// Lists longer than this carry a "top by prominence" list.
pub const TOP_MIN_DF: usize = 4096;
/// Entries in the top list.
pub const TOP_ENTRIES: usize = 256;
/// Terms per dictionary block.
pub const DICT_BLOCK_TERMS: usize = 128;
/// Records per record block.
pub const RECORD_BLOCK: usize = 64;
/// Bits per axis of the geographic cell (4096 x 4096 over the globe: about
/// 9.8 km of longitude at the equator by 4.9 km of latitude).
pub const CELL_BITS: u32 = 12;
/// Bits per axis of a quantized coordinate.
pub const COORD_BITS: u32 = 24;

pub const FLAG_NAME_TOKENS_MASK: u8 = 0x0f;
/// The term occurs in the brand but not in the name.
pub const FLAG_BRAND_ONLY: u8 = 0x10;
/// The record is an administrative division (country, region, city, ...),
/// not a place. Its "locality" is checked on the record, not by hash.
pub const FLAG_DIVISION: u8 = 0x20;
/// The record is an address street: it is only a result together with one of
/// its house numbers.
pub const FLAG_ADDRESS: u8 = 0x40;
/// The record is a road street.
pub const FLAG_STREET: u8 = 0x80;
/// Divisions at or above this prominence (about 10,000 people) go ahead of
/// every place in a term's top list.
pub const DIVISION_TOP_PROMINENCE: u8 = 200;
/// Fields per input row. Rows with the first 11 only are places.
pub const ROW_FIELDS: usize = 14;
pub const FIELD_ALT_NAMES: usize = 11;
/// "poi" (or empty), "division", "street", "building" or "address".
pub const FIELD_KIND: usize = 12;
/// For a division: the bounding box of its area, "xmin,ymin,xmax,ymax".
/// For anything else: the short ids of the divisions that contain it.
pub const FIELD_EXTRA: usize = 13;
/// Characters of a division's id kept as its short id.
pub const SHORT_ID_CHARS: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
pub struct Entry {
    pub doc: u32,
    /// Bloom signature of the record's name and brand tokens.
    pub name_sig: u64,
    /// Bloom signature of the 2- and 3-character prefixes of its name words.
    /// In split indexes, address entries use this space for the quantized
    /// half-width and half-height of a conservative house envelope.
    pub prefix_sig: u32,
    pub locality: u16,
    pub lat_q: u32,
    pub lon_q: u32,
    pub prominence: u8,
    pub signals: u8,
    pub flags: u8,
    /// Country code hash, or a postal city tag on address postings in
    /// indexes with POSTAL_ALIASES (zero when absent).
    pub country: u8,
}

impl Entry {
    pub fn encode(&self, out: &mut [u8]) {
        out[0..4].copy_from_slice(&self.doc.to_le_bytes());
        out[4..12].copy_from_slice(&self.name_sig.to_le_bytes());
        out[12..16].copy_from_slice(&self.prefix_sig.to_le_bytes());
        out[16..18].copy_from_slice(&self.locality.to_le_bytes());
        out[18..21].copy_from_slice(&self.lat_q.to_le_bytes()[..3]);
        out[21..24].copy_from_slice(&self.lon_q.to_le_bytes()[..3]);
        out[24] = self.prominence;
        out[25] = self.signals;
        out[26] = self.flags;
        out[27] = self.country;
    }

    pub fn decode(bytes: &[u8]) -> Self {
        let three = |slice: &[u8]| {
            u32::from(slice[0]) | u32::from(slice[1]) << 8 | u32::from(slice[2]) << 16
        };
        Self {
            doc: u32::from_le_bytes(bytes[0..4].try_into().unwrap()),
            name_sig: u64::from_le_bytes(bytes[4..12].try_into().unwrap()),
            prefix_sig: u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
            locality: u16::from_le_bytes(bytes[16..18].try_into().unwrap()),
            lat_q: three(&bytes[18..21]),
            lon_q: three(&bytes[21..24]),
            prominence: bytes[24],
            signals: bytes[25],
            flags: bytes[26],
            country: bytes[27],
        }
    }

    pub fn lat(&self) -> f64 {
        f64::from(self.lat_q) / COORD_MAX * 180.0 - 90.0
    }

    pub fn lon(&self) -> f64 {
        f64::from(self.lon_q) / COORD_MAX * 360.0 - 180.0
    }
}

const COORD_MAX: f64 = ((1u32 << COORD_BITS) - 1) as f64;

pub fn quantize_lat(lat: f64) -> u32 {
    (((lat.clamp(-90.0, 90.0) + 90.0) / 180.0) * COORD_MAX).round() as u32
}

pub fn quantize_lon(lon: f64) -> u32 {
    (((lon.clamp(-180.0, 180.0) + 180.0) / 360.0) * COORD_MAX).round() as u32
}

/// Interleave the low 24 bits of `x` (even bit positions) and `y` (odd).
pub fn interleave(x: u32, y: u32) -> u64 {
    fn spread(value: u32) -> u64 {
        let mut out = 0u64;
        for bit in 0..24 {
            out |= (u64::from(value >> bit) & 1) << (2 * bit);
        }
        out
    }
    spread(x) | (spread(y) << 1)
}

/// Morton code of a location at full coordinate precision (48 bits).
pub fn morton(lat: f64, lon: f64) -> u64 {
    interleave(quantize_lon(lon), quantize_lat(lat))
}

/// Geographic cell code (the top `2 * CELL_BITS` bits of the Morton code).
pub fn cell_of_morton(code: u64) -> u32 {
    (code >> (2 * (COORD_BITS - CELL_BITS))) as u32
}

/// Cell code from cell coordinates.
pub fn cell_code(x: u32, y: u32) -> u32 {
    interleave(x, y) as u32
}

/// Cell coordinates of a location.
pub fn cell_xy(lat: f64, lon: f64) -> (u32, u32) {
    let shift = COORD_BITS - CELL_BITS;
    (quantize_lon(lon) >> shift, quantize_lat(lat) >> shift)
}

/// A word pair gets its own list only when both words are on more records
/// than this: that is exactly when no single word is a cheap list to drive
/// from. The query side uses the same threshold.
pub const PAIR_MIN_DF: usize = 4096;
/// Rows per page of the fuzzy (deletion-key) and locality directories.
pub const DIRECTORY_PAGE_ROWS: usize = 256;
/// Bytes per fuzzy row: key hash, list length, list offset.
pub const FUZZY_ROW_BYTES: usize = 20;
/// The wider row of later indexes: the same, then the number of the
/// dictionary block that holds the term (u32) and the term's name signature
/// (u64). `meta.json` says which width an index has (`fuzzy_row_bytes`).
pub const FUZZY_WIDE_ROW_BYTES: usize = 32;
/// Bytes per locality row: key hash, quantized centre, record count.
pub const LOCALITY_ROW_BYTES: usize = 20;
/// Bytes per area row: one name of one division, with all that is needed to
/// use the division as somewhere to look, so that naming a place in a query
/// costs a page read and no record reads.
///
/// ```text
///  0  u64  hash of the name's tokens
///  8  u8   sort rank, 255 - prominence (so the best-known namesake is first)
///  9  u8   AREA_* kind bits
/// 10  u16  hash of its region code's suffix
/// 12  u8   hash of its country code
/// 13  u8   prominence
/// 16  u32  short id (first 8 hex digits of its id)
/// 20  f32  latitude, f32 longitude of its centre
/// 28  f32  xmin, ymin, xmax, ymax of its area (if AREA_HAS_EXTENT)
/// 44  u32  record number
/// ```
pub const AREA_ROW_BYTES: usize = 48;
pub const AREA_REGION: u8 = 0x01;
pub const AREA_COUNTRY: u8 = 0x02;
pub const AREA_HAS_EXTENT: u8 = 0x04;
/// The name is the division's with a generic word removed ("Township").
pub const AREA_LOOSE_NAME: u8 = 0x08;
/// Bits per axis of the coarse cell a locality's records are clustered by
/// (256 x 256 over the globe), so namesake towns stay separate.
pub const LOCALITY_CLUSTER_BITS: u32 = 8;
/// Clusters kept per locality name, largest first.
pub const LOCALITY_CLUSTERS: usize = 6;

/// Where a term's regions sit inside `postings.bin`, from its count alone.
#[derive(Clone, Copy, Debug)]
pub struct TermLayout {
    pub df: usize,
    pub offset: u64,
}

impl TermLayout {
    pub fn top_entries(&self) -> usize {
        if self.df > TOP_MIN_DF {
            TOP_ENTRIES
        } else {
            0
        }
    }
    pub fn chunks(&self) -> usize {
        if self.df > CHUNK_ENTRIES {
            self.df.div_ceil(CHUNK_ENTRIES)
        } else {
            0
        }
    }
    pub fn top_offset(&self) -> u64 {
        self.offset
    }
    pub fn skip_offset(&self) -> u64 {
        self.offset + (self.top_entries() * ENTRY_BYTES) as u64
    }
    pub fn entries_offset(&self) -> u64 {
        self.skip_offset() + (self.chunks() * 4) as u64
    }
    pub fn total_bytes(&self) -> u64 {
        (self.top_entries() * ENTRY_BYTES + self.chunks() * 4 + self.df * ENTRY_BYTES) as u64
    }
}

/// Fields of one TSV row: id, name, brand, category, locality, region,
/// country, prominence, lat, lon, signals.
pub fn split_row(line: &str) -> Option<[&str; ROW_FIELDS]> {
    let mut fields = [""; ROW_FIELDS];
    let mut count = 0;
    for part in line.split('\t') {
        if count == ROW_FIELDS {
            return None;
        }
        fields[count] = part;
        count += 1;
    }
    (count >= 11).then_some(fields)
}

/// Every name a record answers to: its primary name, then its alternates.
pub fn names_of<'a>(fields: &[&'a str; ROW_FIELDS]) -> impl Iterator<Item = &'a str> {
    std::iter::once(fields[1]).chain(
        fields[FIELD_ALT_NAMES]
            .split('|')
            .filter(|name| !name.is_empty()),
    )
}

pub fn is_division(fields: &[&str; ROW_FIELDS]) -> bool {
    fields[FIELD_KIND] == "division"
}

/// Generic words a division's name may carry that a query usually leaves
/// out: "Town of Arbor Vitae", "DeWitt Charter Township".
pub const AREA_NAME_PREFIXES: [&[&str]; 5] = [
    &["city", "of"],
    &["town", "of"],
    &["village", "of"],
    &["township", "of"],
    &["borough", "of"],
];
