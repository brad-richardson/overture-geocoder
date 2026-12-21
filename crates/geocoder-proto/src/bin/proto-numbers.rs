//! Fold sorted addresses into address streets and a house-number table:
//! `proto-numbers <addresses.sorted.tsv> <streets-out.tsv> <numbers.bin>`.
//!
//! Input columns (from `scripts/proto_export_addresses.py`): country, region,
//! city, postcode, street, number, unit, lon, lat, id; sorted so that one
//! street's rows are adjacent. Output: one prototype record per street (kind
//! `address`), whose id points at its block in `numbers.bin`.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::time::Instant;

use geocoder_proto::numbers::encode_row;

struct Group {
    key: String,
    country: String,
    city: String,
    street: String,
    block: Vec<u8>,
    rows: u64,
    lon: f64,
    lat: f64,
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        eprintln!("usage: proto-numbers <addresses.sorted.tsv> <streets-out.tsv> <numbers.bin>");
        std::process::exit(2);
    }
    let started = Instant::now();
    let input = BufReader::with_capacity(1 << 22, File::open(&args[0])?);
    let mut streets = BufWriter::with_capacity(1 << 22, File::create(&args[1])?);
    let mut numbers = BufWriter::with_capacity(1 << 22, File::create(&args[2])?);
    let mut offset = 0u64;
    let (mut total, mut groups, mut largest) = (0u64, 0u64, 0usize);
    let mut current: Option<Group> = None;
    let mut flush = |group: Group,
                     streets: &mut BufWriter<File>,
                     numbers: &mut BufWriter<File>|
     -> std::io::Result<()> {
        let count = group.rows as f64;
        // Below every road class, so a street found as a road ranks first
        // when no number was asked for.
        let prominence = 100 + (10.0 * count.log10()).min(15.0) as u32;
        writeln!(
            streets,
            "n:{:x}:{:x}\t{}\t\taddress\t{}\t\t{}\t{}\t{:.7}\t{:.7}\t0\t\taddress",
            offset,
            group.block.len(),
            group.street,
            group.city,
            group.country,
            prominence,
            group.lat / count,
            group.lon / count,
        )?;
        numbers.write_all(&group.block)?;
        offset += group.block.len() as u64;
        groups += 1;
        largest = largest.max(group.block.len());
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
            rows: 0,
            lon: 0.0,
            lat: 0.0,
        });
        encode_row(&mut group.block, fields[5], fields[6], lon, lat, fields[9]);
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
    eprintln!(
        "[{:6.1}s] done: {total} addresses in {groups} streets; numbers {:.2} GB; largest block {largest} bytes",
        started.elapsed().as_secs_f64(),
        offset as f64 / 1e9
    );
    Ok(())
}
