//! Put the rows of index v9 together before `proto-build`:
//! `proto-join <rows.tsv> <streets.tsv> <street-postcodes.tsv> <postcodes.tsv> <out.tsv>`.
//!
//! `rows.tsv` is every stamped row of an index (places, streets, buildings,
//! divisions, address streets), for example the rows index v8 was built
//! from. `streets.tsv`, `street-postcodes.tsv` and `postcodes.tsv` are what
//! `proto-numbers` wrote in its newer form from the same addresses.
//!
//! Every row that is not an address street is passed through. Each address
//! street of `streets.tsv` takes its town, region and containing divisions
//! from the stamped row of the same name, country and place in `rows.tsv`
//! (so nothing is stamped again), and gets:
//!
//! - the id of the nearest road of the same name, after its block pointer
//!   (`n:<offset>:<length>:<id>`), so that a street known only from its
//!   addresses can be returned with a real id;
//! - its postcodes as search words, in the field a place has its brand in,
//!   so that "street, postcode" finds the street by one short list.
//!
//! The postcode rows follow. An address street with no stamped row is left
//! out and counted.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::time::Instant;

use geocoder_proto::format::{split_row, FIELD_EXTRA, FIELD_KIND};
use geocoder_proto::numbers::parse_pointer;
use geocoder_proto::text::{hash64, set_one_form, tokenize_query};

/// How far the road of the same name may be from the middle of the
/// street's addresses.
const REACH_KM: f64 = 5.0;

fn name_key(country: &str, name: &str) -> u64 {
    hash64(&format!("{country}\t{}", tokenize_query(name).join(" ")))
}

/// One address street: its name, country and the middle of its addresses,
/// as `proto-numbers` writes them.
fn street_key(fields: &[&str]) -> u64 {
    hash64(&format!(
        "{}\t{}\t{}\t{}",
        fields[1], fields[6], fields[8], fields[9]
    ))
}

fn km(lat: f64, lon: f64, other_lat: f64, other_lon: f64) -> f64 {
    let x = (lon - other_lon).to_radians() * ((lat + other_lat) / 2.0).to_radians().cos();
    let y = (lat - other_lat).to_radians();
    6371.0 * (x * x + y * y).sqrt()
}

/// A GERS id as 16 bytes, or `None` for anything else.
fn id_bytes(id: &str) -> Option<u128> {
    let hex: String = id.chars().filter(|ch| *ch != '-').collect();
    (hex.len() == 32 && id.len() == 36)
        .then(|| u128::from_str_radix(&hex, 16).ok())
        .flatten()
}

fn id_text(id: u128) -> String {
    let hex = format!("{id:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 5 {
        eprintln!(
            "usage: proto-join <rows.tsv> <streets.tsv> <street-postcodes.tsv> <postcodes.tsv> <out.tsv>"
        );
        std::process::exit(2);
    }
    let started = Instant::now();
    // Names are compared as index v9 compares them: "5th Ave" is "5 AVE".
    set_one_form(true);
    let lines = |path: &str| -> std::io::Result<_> {
        Ok(BufReader::with_capacity(1 << 22, File::open(path)?).lines())
    };
    let mut out = BufWriter::with_capacity(1 << 22, File::create(&args[4])?);

    let mut postcodes_of: HashMap<u64, Box<str>> = HashMap::new();
    for line in lines(&args[2])? {
        let line = line?;
        let Some((pointer, codes)) = line.split_once('\t') else {
            continue;
        };
        if let Some((offset, _)) = parse_pointer(pointer) {
            postcodes_of.insert(offset, codes.into());
        }
    }

    // One pass over the stamped rows: the others go straight out; of the
    // roads, (name key, lat, lon, id) is kept; of the address streets,
    // what the stamper found (town, region, divisions).
    let mut roads: Vec<(u64, f32, f32, u128)> = Vec::new();
    let mut stamps: HashMap<u64, Option<Box<str>>> = HashMap::new();
    let mut passed = 0u64;
    for line in lines(&args[0])? {
        let line = line?;
        let Some(fields) = split_row(&line) else {
            continue;
        };
        if fields[FIELD_KIND] == "address" && parse_pointer(fields[0]).is_some() {
            let stamp = format!("{}\t{}\t{}", fields[4], fields[5], fields[FIELD_EXTRA]);
            // Two stamped rows that cannot be told apart: neither is used.
            stamps
                .entry(street_key(&fields))
                .and_modify(|held| *held = None)
                .or_insert(Some(stamp.into()));
            continue;
        }
        if fields[FIELD_KIND] == "street" {
            if let (Ok(lat), Ok(lon), Some(id)) = (
                fields[8].parse::<f32>(),
                fields[9].parse::<f32>(),
                id_bytes(fields[0]),
            ) {
                roads.push((name_key(fields[6], fields[1]), lat, lon, id));
            }
        }
        writeln!(out, "{line}")?;
        passed += 1;
    }
    roads.sort_unstable_by_key(|road| road.0);
    eprintln!(
        "[{:6.1}s] {passed} rows passed through; {} roads, {} stamped address streets, {} streets with postcodes",
        started.elapsed().as_secs_f64(),
        roads.len(),
        stamps.len(),
        postcodes_of.len()
    );

    let (mut streets, mut linked, mut with_postcodes, mut unstamped) = (0u64, 0u64, 0u64, 0u64);
    for line in lines(&args[1])? {
        let line = line?;
        let Some(fields) = split_row(&line) else {
            continue;
        };
        let Some((offset, _)) = parse_pointer(fields[0]) else {
            continue;
        };
        // Each stamped row answers once.
        let Some(stamp) = stamps.get_mut(&street_key(&fields)).and_then(Option::take) else {
            unstamped += 1;
            continue;
        };
        let mut stamp = stamp.splitn(3, '\t');
        let (city, region, divisions) = (
            stamp.next().unwrap_or(""),
            stamp.next().unwrap_or(""),
            stamp.next().unwrap_or(""),
        );
        streets += 1;
        let key = name_key(fields[6], fields[1]);
        let (lat, lon): (f64, f64) = (
            fields[8].parse().unwrap_or(0.0),
            fields[9].parse().unwrap_or(0.0),
        );
        let from = roads.partition_point(|road| road.0 < key);
        let road = roads[from..]
            .iter()
            .take_while(|road| road.0 == key)
            .map(|road| (km(lat, lon, f64::from(road.1), f64::from(road.2)), road.3))
            .filter(|(distance, _)| *distance <= REACH_KM)
            .min_by(|left, right| left.0.total_cmp(&right.0));
        let mut id = fields[0].to_string();
        if let Some((_, road)) = road {
            linked += 1;
            id.push(':');
            id.push_str(&id_text(road));
        }
        let postcodes = postcodes_of.get(&offset);
        with_postcodes += u64::from(postcodes.is_some());
        writeln!(
            out,
            "{id}\t{}\t{}\t{}\t{city}\t{region}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{divisions}",
            fields[1],
            postcodes.map_or("", |codes| codes),
            fields[3],
            fields[6],
            fields[7],
            fields[8],
            fields[9],
            fields[10],
            fields[11],
            fields[12],
        )?;
    }
    let mut postcodes = 0u64;
    for line in lines(&args[3])? {
        writeln!(out, "{}", line?)?;
        postcodes += 1;
    }
    out.flush()?;
    eprintln!(
        "[{:6.1}s] done: {streets} address streets, {linked} with the road of the same name, \
         {with_postcodes} with postcodes, {unstamped} left out for want of a stamped row; \
         {postcodes} postcode rows",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
