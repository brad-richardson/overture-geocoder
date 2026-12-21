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
//! out of the record layout while the layout is still moving.

/// A house number as it is compared: lowercase letters and digits only, so
/// "12-A", "12 a" and "12A" are the same number.
pub fn normalize_number(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Clone)]
pub struct NumberRow {
    pub number: String,
    pub unit: String,
    pub lon: f64,
    pub lat: f64,
    pub id: String,
}

impl NumberRow {
    /// The number as shown in a result.
    pub fn label(&self) -> String {
        if self.unit.is_empty() {
            self.number.to_uppercase()
        } else {
            format!("{} {}", self.number.to_uppercase(), self.unit)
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
        });
    }
    rows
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
    }
}
