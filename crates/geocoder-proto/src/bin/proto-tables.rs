//! Rewrite a built index's in-memory tables in their compact form:
//! `proto-tables <index-dir>`. `proto-build` does this itself from index v9
//! on. The directory may be links to an older index's files: the two tables
//! are written as new files and the linked ones are left alone.

use std::path::Path;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // `--mark-v9`: also write into `meta.json` what an index says of itself
    // from v9 on, as `proto-build` does when it runs this step itself.
    let mark = args.first().is_some_and(|flag| flag == "--mark-v9");
    if mark {
        args.remove(0);
    }
    if args.len() != 1 {
        eprintln!("usage: proto-tables [--mark-v9] <index-dir>");
        std::process::exit(2);
    }
    match geocoder_proto::accel::compact_tables(Path::new(&args[0])) {
        Ok((before, after)) => {
            eprintln!(
                "cell index and record offsets: {:.1} MB -> {:.1} MB",
                before as f64 / 1e6,
                after as f64 / 1e6
            );
            if mark {
                if let Err(message) = geocoder_proto::accel::mark_v9(Path::new(&args[0])) {
                    eprintln!("error: {message}");
                    std::process::exit(1);
                }
            }
        }
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
