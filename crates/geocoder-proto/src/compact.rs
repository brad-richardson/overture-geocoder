//! The tables a Worker holds in memory, in the form that takes least of it.
//!
//! A Worker has 128 MB. The tables of index v8 took 81 MB of it: record
//! offsets as 8 bytes each (19 MB), the cell index as 8 bytes a cell
//! (11 MB), the dictionary's index as one string per block. Here an
//! ascending run of numbers is kept as its steps, two bytes each, with a
//! full value every 64, and the dictionary's index is kept as the bytes of
//! its file. What is on disk is what is held: loading is a copy.

/// How many values share one full value.
const EVERY: usize = 64;
/// A step this large or larger is kept in `big`.
const ESCAPE: u16 = u16::MAX;
const MAGIC: &[u8; 4] = b"STP1";

/// An ascending run of numbers: `anchors[k]` is value `k * EVERY`, `steps[i]`
/// is value `i + 1` less value `i` (or `ESCAPE`, with the step in `big`).
#[derive(Default)]
pub struct Steps {
    count: usize,
    anchors: Vec<u64>,
    steps: Vec<u16>,
    /// (index of the step, the step), ascending by index.
    big: Vec<(u32, u32)>,
}

impl Steps {
    /// From ascending values. A step of 4 GiB or more cannot be kept.
    pub fn from_values(values: impl IntoIterator<Item = u64>) -> Result<Self, String> {
        let mut out = Self::default();
        let mut previous = 0u64;
        for (at, value) in values.into_iter().enumerate() {
            if at % EVERY == 0 {
                out.anchors.push(value);
            }
            if at > 0 {
                let step = value
                    .checked_sub(previous)
                    .ok_or("values are not ascending")?;
                if step >= u64::from(ESCAPE) {
                    let step = u32::try_from(step).map_err(|_| "a step is too large")?;
                    out.big.push(((at - 1) as u32, step));
                    out.steps.push(ESCAPE);
                } else {
                    out.steps.push(step as u16);
                }
            }
            previous = value;
            out.count = at + 1;
        }
        out.anchors.shrink_to_fit();
        out.steps.shrink_to_fit();
        out.big.shrink_to_fit();
        Ok(out)
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    fn step(&self, at: usize) -> u64 {
        match self.steps[at] {
            ESCAPE => {
                let found = self
                    .big
                    .binary_search_by_key(&(at as u32), |(index, _)| *index)
                    .expect("an escaped step is listed");
                u64::from(self.big[found].1)
            }
            step => u64::from(step),
        }
    }

    /// Value `at`.
    pub fn get(&self, at: usize) -> u64 {
        let anchor = at / EVERY;
        let mut value = self.anchors[anchor];
        for step in anchor * EVERY..at {
            value += self.step(step);
        }
        value
    }

    /// Where `wanted` is, or where it would go: as `binary_search` on the
    /// values.
    pub fn find(&self, wanted: u64) -> Result<usize, usize> {
        // The last full value not above it, then along the steps.
        let Some(anchor) = self
            .anchors
            .partition_point(|value| *value <= wanted)
            .checked_sub(1)
        else {
            return Err(0);
        };
        let mut at = anchor * EVERY;
        let mut value = self.anchors[anchor];
        loop {
            if value == wanted {
                return Ok(at);
            }
            if value > wanted {
                return Err(at);
            }
            if at + 1 == self.count {
                return Err(self.count);
            }
            value += self.step(at);
            at += 1;
        }
    }

    /// Bytes held in memory (and, but for the header, on disk).
    pub fn bytes(&self) -> usize {
        self.anchors.len() * 8 + self.steps.len() * 2 + self.big.len() * 8
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.bytes());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.count as u32).to_le_bytes());
        out.extend_from_slice(&(self.big.len() as u32).to_le_bytes());
        for anchor in &self.anchors {
            out.extend_from_slice(&anchor.to_le_bytes());
        }
        for step in &self.steps {
            out.extend_from_slice(&step.to_le_bytes());
        }
        for (index, step) in &self.big {
            out.extend_from_slice(&index.to_le_bytes());
            out.extend_from_slice(&step.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(raw: &[u8]) -> Result<Self, String> {
        if raw.len() < 12 || &raw[..4] != MAGIC {
            return Err("not a table of steps".to_string());
        }
        let word = |at: usize| u32::from_le_bytes(raw[at..at + 4].try_into().unwrap()) as usize;
        let (count, big) = (word(4), word(8));
        let anchors = count.div_ceil(EVERY);
        let steps = count.saturating_sub(1);
        if raw.len() != 12 + anchors * 8 + steps * 2 + big * 8 {
            return Err("a table of steps of the wrong length".to_string());
        }
        let (anchor_bytes, rest) = raw[12..].split_at(anchors * 8);
        let (step_bytes, big_bytes) = rest.split_at(steps * 2);
        Ok(Self {
            count,
            anchors: anchor_bytes
                .chunks_exact(8)
                .map(|row| u64::from_le_bytes(row.try_into().unwrap()))
                .collect(),
            steps: step_bytes
                .chunks_exact(2)
                .map(|row| u16::from_le_bytes(row.try_into().unwrap()))
                .collect(),
            big: big_bytes
                .chunks_exact(8)
                .map(|row| {
                    (
                        u32::from_le_bytes(row[..4].try_into().unwrap()),
                        u32::from_le_bytes(row[4..].try_into().unwrap()),
                    )
                })
                .collect(),
        })
    }

    /// Whether these bytes are a table of steps (not the older plain rows).
    pub fn is_steps(raw: &[u8]) -> bool {
        raw.len() >= 4 && &raw[..4] == MAGIC
    }
}

const CELLS_MAGIC: &[u8; 4] = b"CEL1";

/// The cell index as two tables of steps in one file: the cell codes, then
/// the first record of each cell.
pub fn join_cells(codes: &Steps, docs: &Steps) -> Vec<u8> {
    let codes = codes.to_bytes();
    let mut out = Vec::new();
    out.extend_from_slice(CELLS_MAGIC);
    out.extend_from_slice(&(codes.len() as u32).to_le_bytes());
    out.extend_from_slice(&codes);
    out.extend_from_slice(&docs.to_bytes());
    out
}

/// The two parts of such a file; `None` for the older plain rows.
pub fn split_cells(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    if raw.len() < 8 || &raw[..4] != CELLS_MAGIC {
        return None;
    }
    let codes = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
    (raw.len() >= 8 + codes).then(|| raw[8..].split_at(codes))
}

/// The dictionary's index (first term of each block and where the block
/// starts), kept as the bytes of its file with the place of each row.
#[derive(Default)]
pub struct DictIndex {
    raw: Vec<u8>,
    rows: Vec<u32>,
}

impl DictIndex {
    /// From the file: rows of offset (8 bytes), term length (2), term.
    pub fn from_bytes(raw: Vec<u8>) -> Result<Self, String> {
        let mut rows = Vec::new();
        let mut at = 0;
        while at < raw.len() {
            if at + 10 > raw.len() {
                return Err("dictionary index is cut short".to_string());
            }
            let length = u16::from_le_bytes(raw[at + 8..at + 10].try_into().unwrap()) as usize;
            if at + 10 + length > raw.len() {
                return Err("dictionary index is cut short".to_string());
            }
            std::str::from_utf8(&raw[at + 10..at + 10 + length])
                .map_err(|_| "dictionary index is not UTF-8")?;
            rows.push(u32::try_from(at).map_err(|_| "dictionary index is too large")?);
            at += 10 + length;
        }
        rows.shrink_to_fit();
        Ok(Self { raw, rows })
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The first term of block `at`.
    pub fn term(&self, at: usize) -> &str {
        let row = self.rows[at] as usize;
        let length = u16::from_le_bytes(self.raw[row + 8..row + 10].try_into().unwrap()) as usize;
        // Checked when the file was read.
        std::str::from_utf8(&self.raw[row + 10..row + 10 + length]).unwrap_or_default()
    }

    /// Where block `at` starts in the dictionary.
    pub fn offset(&self, at: usize) -> u64 {
        let row = self.rows[at] as usize;
        u64::from_le_bytes(self.raw[row..row + 8].try_into().unwrap())
    }

    /// The block that would hold `term`.
    pub fn block_of(&self, term: &str) -> Option<usize> {
        let (mut low, mut high) = (0, self.rows.len());
        while low < high {
            let middle = (low + high) / 2;
            if self.term(middle) <= term {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low.checked_sub(1)
    }

    pub fn bytes(&self) -> usize {
        self.raw.len() + self.rows.len() * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_give_back_their_values() {
        // Small steps, an exact escape value, large ones, runs over an anchor.
        let mut values = vec![7u64];
        for at in 1..1000u64 {
            let step = match at % 97 {
                0 => 65_535,
                1 => 3_000_000_000,
                2 => 65_534,
                _ => at % 13 + 1,
            };
            values.push(values.last().unwrap() + step);
        }
        let steps = Steps::from_values(values.iter().copied()).unwrap();
        let again = Steps::from_bytes(&steps.to_bytes()).unwrap();
        assert_eq!(again.len(), values.len());
        for (at, value) in values.iter().enumerate() {
            assert_eq!(again.get(at), *value);
            assert_eq!(again.find(*value), Ok(at));
            assert_eq!(again.find(*value + 1), values.binary_search(&(*value + 1)));
        }
        assert_eq!(again.find(0), Err(0));
        assert_eq!(again.find(u64::MAX), Err(values.len()));
    }

    #[test]
    fn steps_of_nothing_and_of_one() {
        let none = Steps::from_bytes(&Steps::from_values([]).unwrap().to_bytes()).unwrap();
        assert!(none.is_empty());
        assert_eq!(none.find(5), Err(0));
        let one = Steps::from_bytes(&Steps::from_values([9]).unwrap().to_bytes()).unwrap();
        assert_eq!(
            (one.get(0), one.find(9), one.find(10), one.find(1)),
            (9, Ok(0), Err(1), Err(0))
        );
        assert!(Steps::from_values([5, 4]).is_err());
    }

    #[test]
    fn dictionary_index_finds_blocks() {
        let mut raw = Vec::new();
        for (offset, term) in [(0u64, "apple"), (100, "mango"), (250, "été")] {
            raw.extend_from_slice(&offset.to_le_bytes());
            raw.extend_from_slice(&(term.len() as u16).to_le_bytes());
            raw.extend_from_slice(term.as_bytes());
        }
        let index = DictIndex::from_bytes(raw).unwrap();
        assert_eq!(index.len(), 3);
        assert_eq!((index.term(2), index.offset(2)), ("été", 250));
        assert_eq!(index.block_of("aardvark"), None);
        assert_eq!(index.block_of("apple"), Some(0));
        assert_eq!(index.block_of("banana"), Some(0));
        assert_eq!(index.block_of("mango"), Some(1));
        assert_eq!(index.block_of("zebra"), Some(1));
        assert_eq!(index.block_of("été"), Some(2));
    }
}
