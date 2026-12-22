//! Build the prototype search index: `proto-build <places.tsv> <output-dir>`.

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
    if args.len() != 2 {
        eprintln!("usage: proto-build [--v8] <places.tsv> <output-dir>");
        std::process::exit(2);
    }
    geocoder_proto::text::set_one_form(!older);
    let started = Instant::now();
    let mut log = |message: &str| eprintln!("[{:7.1}s] {message}", started.elapsed().as_secs_f64());
    match geocoder_proto::build::build(Path::new(&args[0]), Path::new(&args[1]), &mut log) {
        Ok(stats) => {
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
