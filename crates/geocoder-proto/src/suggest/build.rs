//! Build from immutable V2 records. The complete postings and ranking are
//! independent of the cutoffs here. No extra geographic partitioning.
use super::{key, MAX_RAW, VERSION};
use crate::format::{names_of, split_row, FIELD_ALT_NAMES, FIELD_EXTRA, FIELD_KIND};
use crate::records::Scan;
use std::collections::{BTreeSet, HashSet};
use std::io::{self, BufWriter, Write};
use std::path::Path;

const PAGE: usize = 256;
const MAX_ROW: usize = MAX_RAW / PAGE;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    name: String,
    priority: i32,
    layer: usize,
    record: String,
}

fn collect(line: &str, rows: &mut Vec<Row>) {
    let Some(mut f) = split_row(line) else { return };
    let prominence = f[7].parse::<u8>().unwrap_or_default();
    let (layer, bonus) = match f[FIELD_KIND] {
        "division" => (
            0,
            match f[3] {
                "country" => 35,
                "locality" => 24,
                _ => 12,
            },
        ),
        "street" if prominence >= 150 => (1, 0),
        "poi" | "" if prominence >= 140 => (2, 0),
        _ => return,
    };
    if layer == 0 {
        f[4] = "";
        // Keep the primary name of every small settlement. All alternate
        // languages would compete for the same limited build and page space.
        if prominence < 200 && !matches!(f[3], "country" | "dependency" | "region") {
            f[FIELD_ALT_NAMES] = "";
        }
    } else {
        f[FIELD_EXTRA] = "";
    }
    if layer == 2 {
        f[FIELD_KIND] = "poi";
    }
    let original = f;
    f[FIELD_ALT_NAMES] = "";
    let record = f.join("\t");
    for (i, value) in names_of(&original).enumerate() {
        let name = key(value);
        if name.is_empty() || name.len() + record.len() + 16 > MAX_ROW {
            continue;
        }
        let primary = i == 0 || original[FIELD_ALT_NAMES].split('|').next() == Some(value);
        let priority = i32::from(prominence) + bonus - if primary { 0 } else { 50 };
        rows.push(Row {
            name,
            priority,
            layer,
            record: record.clone(),
        });
    }
}

fn pack<'a>(rows: impl IntoIterator<Item = &'a Row>, out: &mut impl Write) -> io::Result<usize> {
    let mut raw = Vec::new();
    for r in rows {
        writeln!(raw, "{}\t{}\t{}", r.name, r.priority, r.record)?;
    }
    let bytes = snap::raw::Encoder::new().compress_vec(&raw)?;
    out.write_all(&bytes)?;
    Ok(bytes.len())
}

fn pages(rows: &mut Vec<Row>, idx: &mut impl Write, bin: &mut impl Write) -> io::Result<()> {
    rows.sort_unstable();
    rows.dedup();
    if rows.is_empty() {
        return Err(io::Error::other("no eligible suggestions"));
    }
    let mut boundaries = BTreeSet::new();
    for (i, page) in rows.chunks(PAGE).enumerate() {
        let last = &page.last().unwrap().name;
        writeln!(idx, "L\t{}\t{}", pack(page, bin)?, last)?;
        if let Some(next) = rows.get((i + 1) * PAGE) {
            for (at, ch) in last.char_indices() {
                let prefix = &last[..at + ch.len_utf8()];
                if !next.name.starts_with(prefix) {
                    break;
                }
                boundaries.insert(prefix);
            }
        }
    }
    // A short, common prefix can cover many leaves. Keep separate quotas
    // so a layer filter can still find a road among prominent divisions.
    for prefix in boundaries {
        let start = rows.partition_point(|r| r.name.as_str() < prefix);
        let mut choices: Vec<_> = rows[start..]
            .iter()
            .take_while(|r| r.name.starts_with(prefix))
            .collect();
        choices.sort_unstable_by_key(|r| (std::cmp::Reverse(r.priority), r.name.len(), *r));
        // Keep the whole summary below PAGE rows. Candidates already
        // include their result record, so no follow-up reads are needed.
        let mut remaining = [64, 96, 64];
        let mut seen = HashSet::new();
        let best = choices.into_iter().filter(|r| {
            let left = &mut remaining[r.layer];
            if *left == 0 || !seen.insert(r.record.as_str()) {
                return false;
            }
            *left -= 1;
            true
        });
        writeln!(idx, "S\t{}\t{}", pack(best, bin)?, prefix)?;
    }
    Ok(())
}

/// Run in a fresh, unpublished index directory. Mark the index tiered only
/// after both files have been written successfully.
pub fn write(dir: &Path) -> Result<usize, String> {
    let mut scan = Scan::open(dir)?;
    let mut rows = Vec::new();
    let started = std::time::Instant::now();
    let mut doc = 0usize;
    while let Some((_, raw)) = scan.next_line()? {
        doc += 1;
        if doc > 0 && doc % 10_000_000 == 0 {
            eprintln!(
                "SUGGEST scanned={doc} eligible={} elapsed_s={}",
                rows.len(),
                started.elapsed().as_secs()
            );
        }
        collect(
            std::str::from_utf8(raw).map_err(|e| e.to_string())?,
            &mut rows,
        );
    }
    drop(scan);
    eprintln!(
        "SUGGEST sorting={} elapsed_s={}",
        rows.len(),
        started.elapsed().as_secs()
    );
    let mut save = || -> io::Result<()> {
        let mut idx = BufWriter::new(std::fs::File::create(dir.join("suggest.idx"))?);
        let mut bin = BufWriter::new(std::fs::File::create(dir.join("suggest.bin"))?);
        pages(&mut rows, &mut idx, &mut bin)?;
        idx.flush()?;
        bin.flush()?;
        let path = dir.join("meta.json");
        let mut meta: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        meta["suggestions"] = serde_json::json!(VERSION);
        std::fs::write(path, serde_json::to_vec_pretty(&meta)?)
    };
    save().map_err(|e| e.to_string())?;
    Ok(rows.len())
}
