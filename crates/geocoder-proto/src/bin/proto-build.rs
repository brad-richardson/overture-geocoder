//! Build the prototype search index: `proto-build <rows.tsv> <output-dir>`.
//!
//! `--work <dir>`: where the build keeps its work files (default: inside the
//! output directory). `--run-entries <n>`: posting entries per sorted run.
//! `--drop-input`: delete the rows file once the records are written.
//! `--split-search`: omit old prefix lists and build the suggestion pages.
//! `--snappy-records`: compress each 64-row record block independently.
//! `--build-only`: stop after the build proper; `proto-accel` and
//! `proto-tables` then derive the remaining files, which lets that be a
//! separate job that holds only the dictionary and the postings.

use std::path::Path;
use std::time::Instant;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `--v8`: the index as it was before v9 (words as written only, plain
    // tables, older house-number blocks), to compare against.
    let older = args.first().is_some_and(|flag| flag == "--v8");
    if older {
        args.remove(0);
    }
    let mut work: Option<String> = None;
    let mut run_entries: Option<usize> = None;
    let mut drop_input = false;
    let mut build_only = false;
    let mut snappy_records = false;
    let mut split_search = false;
    while args.first().is_some_and(|flag| flag.starts_with("--")) {
        let flag = args.remove(0);
        match flag.as_str() {
            "--split-search" => split_search = true,
            "--snappy-records" => snappy_records = true,
            "--drop-input" => drop_input = true,
            "--build-only" => build_only = true,
            "--work" if !args.is_empty() => work = Some(args.remove(0)),
            "--run-entries" if !args.is_empty() => run_entries = args.remove(0).parse().ok(),
            _ => args.clear(),
        }
    }
    if args.len() != 2 || (split_search && (older || build_only)) {
        eprintln!(
            "usage: proto-build [--v8] [--work <dir>] [--run-entries <n>] [--drop-input] [--build-only] [--snappy-records] [--split-search] <rows.tsv> <output-dir>"
        );
        std::process::exit(2);
    }
    let out = Path::new(&args[1]);
    if let Err(error) = std::fs::create_dir_all(out) {
        eprintln!("error: create output directory: {error}");
        std::process::exit(1);
    }
    let mut options = geocoder_proto::build::BuildOptions::for_output(out);
    if let Some(dir) = work {
        options.work = dir.into();
    }
    if let Some(entries) = run_entries.filter(|entries| *entries > 0) {
        options.run_entries = entries;
    }
    options.drop_input = drop_input;
    options.snappy_records = snappy_records;
    options.split_search = split_search;
    let staging = geocoder_proto::build::LocalFolder(out.to_path_buf());
    geocoder_proto::text::set_one_form(!older);
    let started = Instant::now();
    let mut log = |message: &str| eprintln!("[{:7.1}s] {message}", started.elapsed().as_secs_f64());
    match geocoder_proto::build::build_with(Path::new(&args[0]), &staging, &options, &mut log) {
        Ok(stats) => {
            eprintln!(
                "[{:7.1}s] work files held at most {:.2} GB",
                started.elapsed().as_secs_f64(),
                stats.work_peak_bytes as f64 / 1e9
            );
            if build_only {
                return;
            }
            if let Err(message) = geocoder_proto::accel::write(Path::new(&args[1])) {
                eprintln!("error: {message}");
                std::process::exit(1);
            }
            // The tables a Worker holds, in their compact form, and what
            // else an index says of itself from v9 on.
            if !older {
                if let Err(message) = geocoder_proto::accel::compact_tables(Path::new(&args[1]))
                    .and_then(|_| geocoder_proto::accel::mark_v9(Path::new(&args[1])))
                {
                    eprintln!("error: {message}");
                    std::process::exit(1);
                }
            }
            if split_search {
                match geocoder_proto::suggest::build::write(out) {
                    Ok(n) => log(&format!("suggestions ready: {n} entries")),
                    Err(message) => {
                        eprintln!("error: incomplete split index: {message}");
                        std::process::exit(1);
                    }
                }
            }
            eprintln!(
                "[{:7.1}s] done: {} records, {} terms, {} postings, {} cells; postings {:.2} GB, records {:.2} GB, dictionary {:.2} GB; {} fuzzy rows, {} locality rows",
                started.elapsed().as_secs_f64(),
                stats.records,
                stats.terms,
                stats.postings,
                stats.cells,
                stats.postings_bytes as f64 / 1e9,
                stats.records_bytes as f64 / 1e9,
                stats.dict_bytes as f64 / 1e9,
                stats.fuzzy_rows,
                stats.locality_rows,
            );
        }
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
