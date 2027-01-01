//! Fold sorted addresses into address streets and a house-number table:
//! `proto-numbers <addresses.sorted.tsv> <streets-out.tsv> <numbers.bin>
//! [<postcodes-out.tsv> <street-postcodes-out.tsv> [<expected-addresses>]]`.
//!
//! Input columns (from `scripts/proto_export_addresses.py`): country, region,
//! city, postcode, street, number, unit, lon, lat, id, optional postal city;
//! sorted by street group and postal city. Each group produces one
//! `address` record whose id points at its block in `numbers.bin`.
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

use geocoder_proto::format::{quantize_lat, quantize_lon};
use geocoder_proto::numbers::{encode_row, postcode_key, postcode_short_id, BlockWriter};

struct Group {
    key: String,
    country: String,
    city: String,
    // Only US township rows carry this secondary grouping key.
    postal_city: String,
    street: String,
    block: Vec<u8>,
    newer: BlockWriter,
    // Minimum and maximum of each axis before rounding the output coordinates.
    bounds: [u32; 4],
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

fn main() -> std::io::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let extents = args.first().is_some_and(|s| s == "--block-extents");
    if extents {
        args.remove(0);
    }
    if !matches!(args.len(), 3 | 5 | 6) {
        eprintln!(
            "usage: proto-numbers [--block-extents] <addresses.sorted.tsv> <streets-out.tsv> <numbers.bin> \
             [<postcodes-out.tsv> <street-postcodes-out.tsv> [<expected-addresses>]]"
        );
        std::process::exit(2);
    }
    let newer = args.len() >= 5;
    let expected = args
        .get(5)
        .map(|n| n.parse::<u64>())
        .transpose()
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err))?;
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
        // Include two quantization units for rounding both the mean and
        // the stored coordinates to seven decimal places. Exceptionally
        // dispersed blocks (including the date line) get the unknown value.
        let signal = if extents {
            let [w, s, e, n] = group.bounds;
            let x = quantize_lon(group.lon / count);
            let y = quantize_lat(group.lat / count);
            let dx = x.abs_diff(w).max(x.abs_diff(e)) + 2;
            let dy = y.abs_diff(s).max(y.abs_diff(n)) + 2;
            let packed = if dx.max(dy) >= 65535 {
                u32::MAX
            } else {
                dx | (dy << 16)
            };
            let mut signal = format!("b:{packed:x}");
            if !group.postal_city.is_empty() {
                signal.push_str(":p:");
                signal.push_str(&group.postal_city);
            }
            signal
        } else {
            "0".to_owned()
        };
        writeln!(
            streets,
            "{pointer}\t{}\t\taddress\t{}\t\t{}\t{}\t{:.7}\t{:.7}\t{signal}\t\taddress",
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
        if fields.len() != 10 && !(extents && fields.len() == 11) {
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
        let postal_city = fields.get(10).copied().unwrap_or("").trim();
        // In the all-points reverse trial a blank street is unknown. Keep
        // its own coordinates for containment, rather than treating every
        // unnamed address in a locality as a single enormous street.
        if current.as_ref().is_some_and(|group| {
            group.key != key || group.postal_city != postal_city || fields[4].is_empty()
        }) {
            flush(current.take().unwrap(), &mut streets, &mut numbers)?;
        }
        let group = current.get_or_insert_with(|| Group {
            key,
            country: fields[0].to_string(),
            city: fields[2].to_string(),
            postal_city: postal_city.to_owned(),
            street: fields[4].to_string(),
            block: Vec::new(),
            newer: BlockWriter::default(),
            bounds: [u32::MAX, u32::MAX, 0, 0],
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
        if extents {
            let (x, y) = (quantize_lon(lon), quantize_lat(lat));
            let [w, s, e, n] = &mut group.bounds;
            *w = (*w).min(x);
            *s = (*s).min(y);
            *e = (*e).max(x);
            *n = (*n).max(y);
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
    if let Some(expected) = expected {
        if total != expected {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("expected {expected} addresses, encoded {total}"),
            ));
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
                "{}:postcode:{country}:{code}\t{}\t\tpostcode\t{}\t{}\t{country}\t100\t{:.7}\t{:.7}\t0\t\tpostcode\t",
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
