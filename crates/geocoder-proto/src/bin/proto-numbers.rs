//! Fold sorted addresses into address streets and a house-number table:
//! `proto-numbers <addresses.sorted.tsv> <streets-out.tsv> <numbers.bin>
//! [<postcodes-out.tsv> <street-postcodes-out.tsv>]`.
//!
//! Input columns (from `scripts/proto_export_addresses.py`): country, region,
//! city, postcode, street, number, unit, lon, lat, id; sorted so that one
//! street's rows are adjacent. Output: one prototype record per street (kind
//! `address`), whose id points at its block in `numbers.bin`.
//!
//! With the two further outputs (index v9): the blocks are of the newer
//! form, which keeps each row's postcode and its number as written; one
//! place row per postcode (kind `postcode`, at the middle of its
//! addresses); and, per street, its postcodes, for `proto-join` to put on
//! the street's record as search words.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::time::Instant;

use geocoder_proto::numbers::{encode_row, postcode_key, postcode_short_id, BlockWriter};

struct Group {
    key: String,
    country: String,
    city: String,
    street: String,
    block: Vec<u8>,
    newer: BlockWriter,
    rows: u64,
    lon: f64,
    lat: f64,
}

/// What is kept of one postcode's addresses.
struct Postcode {
    written: String,
    rows: u64,
    lon: f64,
    lat: f64,
    /// The town most of its addresses name (a running majority).
    city: String,
    region: String,
    lead: i64,
}

/// A postcode written the other usual way: "1234 AB" for "1234AB",
/// "K1A 0B1" for "K1A0B1", and the joined form of one written apart.
fn other_spelling(written: &str) -> Option<String> {
    let key = postcode_key(written);
    let bytes = key.as_bytes();
    let digits = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_digit);
    let letters = |range: std::ops::Range<usize>| bytes[range].iter().all(u8::is_ascii_alphabetic);
    if key != written {
        return Some(key);
    }
    if key.len() == 6 && digits(0..4) && letters(4..6) {
        return Some(format!("{} {}", &key[..4], &key[4..]));
    }
    if key.len() == 6
        && letters(0..1)
        && digits(1..2)
        && letters(2..3)
        && digits(3..4)
        && letters(4..5)
        && digits(5..6)
    {
        return Some(format!("{} {}", &key[..3], &key[3..]));
    }
    None
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 && args.len() != 5 {
        eprintln!(
            "usage: proto-numbers <addresses.sorted.tsv> <streets-out.tsv> <numbers.bin> \
             [<postcodes-out.tsv> <street-postcodes-out.tsv>]"
        );
        std::process::exit(2);
    }
    let newer = args.len() == 5;
    let started = Instant::now();
    let input = BufReader::with_capacity(1 << 22, File::open(&args[0])?);
    let mut streets = BufWriter::with_capacity(1 << 22, File::create(&args[1])?);
    let mut numbers = BufWriter::with_capacity(1 << 22, File::create(&args[2])?);
    let mut street_postcodes = match args.get(4) {
        Some(path) => Some(BufWriter::with_capacity(1 << 22, File::create(path)?)),
        None => None,
    };
    let mut postcodes: HashMap<(String, String), Postcode> = HashMap::new();
    let mut offset = 0u64;
    let (mut total, mut groups, mut largest) = (0u64, 0u64, 0usize);
    let mut current: Option<Group> = None;
    let mut flush = |group: Group,
                     streets: &mut BufWriter<File>,
                     numbers: &mut BufWriter<File>|
     -> std::io::Result<()> {
        let count = group.rows as f64;
        let block = if newer {
            group.newer.finish()
        } else {
            group.block
        };
        // Below every road class, so a street found as a road ranks first
        // when no number was asked for.
        let prominence = 100 + (10.0 * count.log10()).min(15.0) as u32;
        let pointer = format!("n:{:x}:{:x}", offset, block.len());
        writeln!(
            streets,
            "{pointer}\t{}\t\taddress\t{}\t\t{}\t{}\t{:.7}\t{:.7}\t0\t\taddress",
            group.street,
            group.city,
            group.country,
            prominence,
            group.lat / count,
            group.lon / count,
        )?;
        if let Some(out) = street_postcodes.as_mut() {
            if !group.newer.postcodes().is_empty() {
                let mut codes: Vec<String> = group
                    .newer
                    .postcodes()
                    .iter()
                    .map(|postcode| postcode_key(postcode))
                    .filter(|code| !code.is_empty())
                    .collect();
                codes.sort_unstable();
                codes.dedup();
                writeln!(out, "{pointer}\t{}", codes.join(" "))?;
            }
        }
        numbers.write_all(&block)?;
        offset += block.len() as u64;
        groups += 1;
        largest = largest.max(block.len());
        Ok(())
    };
    for line in input.lines() {
        let line = line?;
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 10 {
            continue;
        }
        let (Ok(lon), Ok(lat)) = (fields[7].parse::<f64>(), fields[8].parse::<f64>()) else {
            continue;
        };
        let place = if fields[2].is_empty() {
            fields[3]
        } else {
            fields[2]
        };
        let key = format!(
            "{}\t{}\t{}\t{}",
            fields[0],
            fields[1].to_lowercase(),
            place.to_lowercase(),
            fields[4].to_lowercase()
        );
        if current.as_ref().is_some_and(|group| group.key != key) {
            flush(current.take().unwrap(), &mut streets, &mut numbers)?;
        }
        let group = current.get_or_insert_with(|| Group {
            key,
            country: fields[0].to_string(),
            city: fields[2].to_string(),
            street: fields[4].to_string(),
            block: Vec::new(),
            newer: BlockWriter::default(),
            rows: 0,
            lon: 0.0,
            lat: 0.0,
        });
        if newer {
            group
                .newer
                .push(fields[5], fields[6], fields[3], lon, lat, fields[9]);
            let code = postcode_key(fields[3]);
            if !code.is_empty() && fields[3].len() <= 255 {
                let entry = postcodes
                    .entry((fields[0].to_string(), code))
                    .or_insert_with(|| Postcode {
                        written: fields[3].trim().to_string(),
                        rows: 0,
                        lon: 0.0,
                        lat: 0.0,
                        city: String::new(),
                        region: String::new(),
                        lead: 0,
                    });
                entry.rows += 1;
                entry.lon += lon;
                entry.lat += lat;
                if entry.lead == 0 {
                    entry.city = fields[2].to_string();
                    entry.region = fields[1].to_string();
                    entry.lead = 1;
                } else if entry.city == fields[2] {
                    entry.lead += 1;
                } else {
                    entry.lead -= 1;
                }
            }
        } else {
            encode_row(&mut group.block, fields[5], fields[6], lon, lat, fields[9]);
        }
        group.rows += 1;
        group.lon += lon;
        group.lat += lat;
        total += 1;
        if total % 50_000_000 == 0 {
            eprintln!(
                "[{:6.1}s] {total} addresses",
                started.elapsed().as_secs_f64()
            );
        }
    }
    if let Some(group) = current.take() {
        flush(group, &mut streets, &mut numbers)?;
    }
    streets.flush()?;
    numbers.flush()?;
    if let Some(out) = street_postcodes.as_mut() {
        out.flush()?;
    }
    if let Some(path) = args.get(3) {
        let mut out = BufWriter::with_capacity(1 << 22, File::create(path)?);
        let mut rows: Vec<(&(String, String), &Postcode)> = postcodes.iter().collect();
        rows.sort_by(|left, right| left.0.cmp(right.0));
        for ((country, code), postcode) in rows {
            let count = postcode.rows as f64;
            // A region the source gives as a code ("NY") is the record's
            // region code; a region's name is only context.
            let coded = postcode.region.len() <= 3
                && !postcode.region.is_empty()
                && postcode
                    .region
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric());
            writeln!(
                out,
                "{}:postcode:{country}:{code}\t{}\t\tpostcode\t{}\t{}\t{country}\t100\t{:.7}\t{:.7}\t0\t{}\tpostcode\t",
                postcode_short_id(country, code),
                postcode.written,
                postcode.city,
                if coded {
                    format!("{country}-{}", postcode.region.to_uppercase())
                } else {
                    String::new()
                },
                postcode.lat / count,
                postcode.lon / count,
                other_spelling(&postcode.written).unwrap_or_default(),
            )?;
        }
        out.flush()?;
    }
    eprintln!(
        "[{:6.1}s] done: {total} addresses in {groups} streets, {} postcodes; numbers {:.2} GB; largest block {largest} bytes",
        started.elapsed().as_secs_f64(),
        postcodes.len(),
        offset as f64 / 1e9
    );
    Ok(())
}
