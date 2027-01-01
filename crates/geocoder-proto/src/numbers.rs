//! House numbers: one block per address street, read whole with one range
//! request once the street itself has been found.
//!
//! A block is a run of rows:
//!
//! ```text
//! u8 length, number (lowercase, no spaces)
//! u8 length, unit (as given)
//! i32 longitude * 1e7, i32 latitude * 1e7   (little-endian)
//! 16 bytes of the address's GERS id
//! ```
//!
//! The street's record carries where its block is in place of an id:
//! `n:<offset hex>:<length hex>`. A prototype shortcut: it keeps the pointer
//! out of the record layout while the layout is still moving. From index v9
//! the id of the road of the same name may follow: `n:<offset>:<length>:<id>`.
//!
//! From index v9 (`"numbers": 2` in `meta.json`) a block begins with the
//! postcodes of its street, each row says which one is its own, and a number
//! the source writes with more than letters and digits ("185-06", "12 bis")
//! keeps that spelling beside the compared one:
//!
//! ```text
//! u16 count of postcodes, then each: u8 length, postcode
//! rows:
//!   u8 length (bit 7: the number as written follows), number as compared
//!   [u8 length, number as written]
//!   u8 length, unit
//!   u8 postcode (0: none, else its place in the list; u16 when the list
//!      has 255 or more)
//!   i32 longitude * 1e7, i32 latitude * 1e7, 16 bytes of id
//! ```

/// A house number as it is compared: lowercase letters and digits only, so
/// "12-A", "12 a" and "12A" are the same number.
pub fn normalize_number(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone, Default)]
pub struct NumberRow {
    pub number: String,
    /// The number as the source writes it, where that is more than the
    /// compared form in capitals. Empty otherwise.
    pub written: String,
    pub unit: String,
    /// Empty when the source gives none (or the index is older than v9).
    pub postcode: String,
    pub lon: f64,
    pub lat: f64,
    pub id: String,
}

impl NumberRow {
    /// Number without a unit, preserving the source spelling.
    pub fn house_label(&self) -> String {
        if self.written.is_empty() {
            self.number.to_uppercase()
        } else {
            self.written.clone()
        }
    }

    /// Display text. The structured fields keep these components separate.
    pub fn label(&self) -> String {
        let number = self.house_label();
        if number.is_empty() {
            self.unit.clone()
        } else if self.unit.is_empty() {
            number
        } else {
            format!("{number} {}", self.unit)
        }
    }
}

pub fn encode_row(out: &mut Vec<u8>, number: &str, unit: &str, lon: f64, lat: f64, id: &str) {
    let number = normalize_number(number);
    let number = &number.as_bytes()[..floor_boundary(&number, 255)];
    let unit = &unit.as_bytes()[..floor_boundary(unit, 255)];
    out.push(number.len() as u8);
    out.extend_from_slice(number);
    out.push(unit.len() as u8);
    out.extend_from_slice(unit);
    out.extend_from_slice(&((lon * 1e7).round() as i32).to_le_bytes());
    out.extend_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
    out.extend_from_slice(&id_bytes(id));
}

fn floor_boundary(text: &str, limit: usize) -> usize {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn id_bytes(id: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    let mut digits = id.bytes().filter_map(|byte| (byte as char).to_digit(16));
    for slot in &mut out {
        match (digits.next(), digits.next()) {
            (Some(high), Some(low)) => *slot = (high * 16 + low) as u8,
            _ => return [0u8; 16],
        }
    }
    out
}

fn id_text(bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// One street's rows, to be written as a block of the newer form.
#[derive(Default)]
pub struct BlockWriter {
    postcodes: Vec<String>,
    /// (number as given, unit, place of its postcode + 1, lon, lat, id)
    rows: Vec<(String, String, usize, f64, f64, String)>,
}

impl BlockWriter {
    pub fn push(&mut self, number: &str, unit: &str, postcode: &str, lon: f64, lat: f64, id: &str) {
        let postcode = postcode.trim();
        let place = if postcode.is_empty() || postcode.len() > 255 {
            0
        } else {
            match self.postcodes.iter().position(|known| known == postcode) {
                Some(at) => at + 1,
                None => {
                    self.postcodes.push(postcode.to_string());
                    self.postcodes.len()
                }
            }
        };
        self.rows.push((
            number.to_string(),
            unit.to_string(),
            place,
            lon,
            lat,
            id.to_string(),
        ));
    }

    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    pub fn postcodes(&self) -> &[String] {
        &self.postcodes
    }

    pub fn finish(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let count = self.postcodes.len().min(usize::from(u16::MAX));
        out.extend_from_slice(&(count as u16).to_le_bytes());
        for postcode in &self.postcodes[..count] {
            out.push(postcode.len() as u8);
            out.extend_from_slice(postcode.as_bytes());
        }
        for (given, unit, place, lon, lat, id) in &self.rows {
            let number = normalize_number(given);
            let number = &number.as_bytes()[..floor_boundary(&number, 127)];
            let given = given.trim();
            // Kept as written only where that says more than the compared
            // form in capitals.
            let written = (given.len() <= 255
                && given.to_uppercase().as_bytes() != number.to_ascii_uppercase().as_slice()
                && given.to_uppercase() != String::from_utf8_lossy(number).to_uppercase())
            .then_some(given);
            out.push(number.len() as u8 | if written.is_some() { 0x80 } else { 0 });
            out.extend_from_slice(number);
            if let Some(written) = written {
                out.push(written.len() as u8);
                out.extend_from_slice(written.as_bytes());
            }
            let unit = &unit.as_bytes()[..floor_boundary(unit, 255)];
            out.push(unit.len() as u8);
            out.extend_from_slice(unit);
            let place = if *place > count { 0 } else { *place };
            if count < 255 {
                out.push(place as u8);
            } else {
                out.extend_from_slice(&(place as u16).to_le_bytes());
            }
            out.extend_from_slice(&((lon * 1e7).round() as i32).to_le_bytes());
            out.extend_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
            out.extend_from_slice(&id_bytes(id));
        }
        out
    }
}

/// A block of the newer form (index v9 on).
pub fn decode_block_v2(raw: &[u8]) -> Vec<NumberRow> {
    checked_decode_block_v2(raw).unwrap_or_default()
}

/// Reject incomplete blocks instead of accepting the prefix before a bad row.
pub fn checked_decode_block_v2(raw: &[u8]) -> Result<Vec<NumberRow>, String> {
    let mut rows = Vec::new();
    let text = |raw: &[u8], at: &mut usize, mask: u8| -> Option<(String, bool)> {
        let first = *raw.get(*at)?;
        let length = usize::from(first & mask);
        let value = raw.get(*at + 1..*at + 1 + length)?;
        *at += 1 + length;
        Some((
            std::str::from_utf8(value).ok()?.to_owned(),
            first & !mask != 0,
        ))
    };
    let Some(count) = raw.get(..2) else {
        return Err("truncated postcode table".into());
    };
    let count = usize::from(u16::from_le_bytes([count[0], count[1]]));
    let mut at = 2;
    let mut postcodes = Vec::with_capacity(count);
    for _ in 0..count {
        let Some((postcode, _)) = text(raw, &mut at, 0xff) else {
            return Err("truncated postcode table".into());
        };
        postcodes.push(postcode);
    }
    while at < raw.len() {
        let Some((number, has_written)) = text(raw, &mut at, 0x7f) else {
            return Err("truncated number row".into());
        };
        let written = if has_written {
            match text(raw, &mut at, 0xff) {
                Some((written, _)) => written,
                None => return Err("truncated written number".into()),
            }
        } else {
            String::new()
        };
        let Some((unit, _)) = text(raw, &mut at, 0xff) else {
            return Err("truncated number row".into());
        };
        let place = if count < 255 {
            let Some(place) = raw.get(at) else {
                return Err("missing postcode slot".into());
            };
            at += 1;
            usize::from(*place)
        } else {
            let Some(place) = raw.get(at..at + 2) else {
                return Err("truncated number row".into());
            };
            at += 2;
            usize::from(u16::from_le_bytes([place[0], place[1]]))
        };
        let Some(tail) = raw.get(at..at + 24) else {
            return Err("truncated number row".into());
        };
        if place > count {
            return Err("invalid postcode slot".into());
        }
        at += 24;
        rows.push(NumberRow {
            number,
            written,
            unit,
            postcode: place
                .checked_sub(1)
                .and_then(|place| postcodes.get(place))
                .cloned()
                .unwrap_or_default(),
            lon: f64::from(i32::from_le_bytes(tail[0..4].try_into().unwrap())) / 1e7,
            lat: f64::from(i32::from_le_bytes(tail[4..8].try_into().unwrap())) / 1e7,
            id: id_text(&tail[8..24]),
        });
    }
    if rows.is_empty() {
        return Err("empty number block".into());
    }
    Ok(rows)
}

pub fn decode_block(raw: &[u8]) -> Vec<NumberRow> {
    let mut rows = Vec::new();
    let mut at = 0usize;
    let text = |raw: &[u8], at: &mut usize| -> Option<String> {
        let length = *raw.get(*at)? as usize;
        let value = raw.get(*at + 1..*at + 1 + length)?;
        *at += 1 + length;
        Some(String::from_utf8_lossy(value).into_owned())
    };
    while at < raw.len() {
        let Some(number) = text(raw, &mut at) else {
            break;
        };
        let Some(unit) = text(raw, &mut at) else {
            break;
        };
        let Some(tail) = raw.get(at..at + 24) else {
            break;
        };
        at += 24;
        rows.push(NumberRow {
            number,
            unit,
            lon: f64::from(i32::from_le_bytes(tail[0..4].try_into().unwrap())) / 1e7,
            lat: f64::from(i32::from_le_bytes(tail[4..8].try_into().unwrap())) / 1e7,
            id: id_text(&tail[8..24]),
            ..NumberRow::default()
        });
    }
    rows
}

/// The id of the road of the same name, where a street record's pointer
/// carries one (`n:<offset>:<length>:<id>`).
pub fn pointer_road(id: &str) -> Option<&str> {
    let mut parts = id.strip_prefix("n:")?.splitn(3, ':');
    parts.next()?;
    parts.next()?;
    parts.next().filter(|road| !road.is_empty())
}

/// The short id (eight hex digits) of a postcode's place entry, from its
/// country and the postcode in capitals without spaces.
pub fn postcode_short_id(country: &str, postcode: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in country
        .bytes()
        .chain(*b":")
        .chain(postcode_key(postcode).bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{:08x}", (hash >> 32) as u32 ^ hash as u32)
}

/// A postcode as it is compared: capitals, no spaces or hyphens.
pub fn postcode_key(postcode: &str) -> String {
    postcode
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_uppercase)
        .collect()
}

/// `(offset, length)` from a street record's `n:<offset>:<length>` id.
pub fn parse_pointer(id: &str) -> Option<(u64, usize)> {
    let mut parts = id.strip_prefix("n:")?.split(':');
    let offset = u64::from_str_radix(parts.next()?, 16).ok()?;
    let length = usize::from_str_radix(parts.next()?, 16).ok()?;
    Some((offset, length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip() {
        let mut block = Vec::new();
        encode_row(
            &mut block,
            "12-A",
            "Apt 3",
            -71.1,
            42.48,
            "5e18b727-9c04-4004-930a-deccf7185dea",
        );
        encode_row(&mut block, "7", "", 13.3024670, 47.9724118, "not-an-id");
        let rows = decode_block(&block);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].number, "12a");
        assert_eq!(rows[0].unit, "Apt 3");
        assert_eq!(rows[0].id, "5e18b727-9c04-4004-930a-deccf7185dea");
        assert!((rows[1].lat - 47.9724118).abs() < 1e-6);
        assert_eq!(parse_pointer("n:1f:20"), Some((31, 32)));
        assert_eq!(parse_pointer("n:1f:20:abc"), Some((31, 32)));
        assert_eq!(pointer_road("n:1f:20:abc-def"), Some("abc-def"));
        assert_eq!(pointer_road("n:1f:20"), None);
    }

    #[test]
    fn newer_blocks_keep_postcode_and_spelling() {
        let mut block = BlockWriter::default();
        let id = "5e18b727-9c04-4004-930a-deccf7185dea";
        block.push("185-06", "", "11432", -73.78, 40.70, id);
        block.push("12 bis", "A", "", 2.29, 48.85, id);
        block.push("7", "", "11433", -73.78, 40.70, id);
        block.push("12a", "", "11432", -73.78, 40.70, id);
        let rows = decode_block_v2(&block.finish());
        assert_eq!(rows.len(), 4);
        assert_eq!(
            (rows[0].number.as_str(), rows[0].written.as_str()),
            ("18506", "185-06")
        );
        assert_eq!(rows[0].label(), "185-06");
        assert_eq!(rows[0].postcode, "11432");
        assert_eq!(
            (rows[1].label().as_str(), rows[1].postcode.as_str()),
            ("12 bis A", "")
        );
        assert_eq!(
            (rows[2].written.as_str(), rows[2].postcode.as_str()),
            ("", "11433")
        );
        assert_eq!(
            (rows[3].label().as_str(), rows[3].postcode.as_str()),
            ("12A", "11432")
        );
        assert_eq!(rows[3].id, id);
        // A street with more postcodes than a byte counts.
        let mut wide = BlockWriter::default();
        for at in 0..300 {
            wide.push("1", "", &format!("{at:05}"), 0.0, 0.0, id);
        }
        let rows = decode_block_v2(&wide.finish());
        assert_eq!((rows.len(), rows[299].postcode.as_str()), (300, "00299"));
        assert_eq!(postcode_key("k1a 0b1"), "K1A0B1");
        assert_eq!(
            postcode_short_id("NL", "2566 gg"),
            postcode_short_id("NL", "2566GG")
        );
    }
}
