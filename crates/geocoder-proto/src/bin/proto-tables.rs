//! Rewrite a built index's in-memory tables in their compact form:
//! `proto-tables <index-dir>`. `proto-build` does this itself from index v9
//! on. The directory may be links to an older index's files: the two tables
//! are written as new files and the linked ones are left alone.

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: proto-tables <index-dir>");
        std::process::exit(2);
    }
    match geocoder_proto::accel::compact_tables(Path::new(&args[0])) {
        Ok((before, after)) => eprintln!(
            "cell index and record offsets: {:.1} MB -> {:.1} MB",
            before as f64 / 1e6,
            after as f64 / 1e6
        ),
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
