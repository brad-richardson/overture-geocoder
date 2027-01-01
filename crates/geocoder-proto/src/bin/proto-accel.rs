//! Derive the round-trip-saving files for a built index:
//! `proto-accel <index-dir>`. `proto-build` runs this itself; use it on an
//! index built before these files existed.

use std::path::Path;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `--lists-only`: leave the pointers to `proto-pointers`; the records
    // are then not read.
    let lists_only = args.first().is_some_and(|flag| flag == "--lists-only");
    if lists_only {
        args.remove(0);
    }
    if args.len() != 1 {
        eprintln!("usage: proto-accel [--lists-only] <index-dir>");
        std::process::exit(2);
    }
    let written = if lists_only {
        geocoder_proto::accel::write_lists(Path::new(&args[0]))
    } else {
        geocoder_proto::accel::write(Path::new(&args[0]))
    };
    match written {
        Ok(stats) => eprintln!(
            "{} terms, {} with their list inline ({:.2} GB dictionary); {} skip tables ({:.1} MB); {} common words; bloom {:.1} MB",
            stats.terms,
            stats.inline_terms,
            stats.inline_dict_bytes as f64 / 1e9,
            stats.skip_lists,
            stats.skip_bytes as f64 / 1e6,
            stats.common_terms,
            stats.bloom_bytes as f64 / 1e6,
        ),
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
