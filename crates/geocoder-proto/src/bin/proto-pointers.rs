//! Write the house-number pointer file for a built index:
//! `proto-pointers <index-dir>`. `proto-build` and `proto-accel` do this
//! themselves; use it on an index built before the file existed.

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: proto-pointers <index-dir>");
        std::process::exit(2);
    }
    match geocoder_proto::accel::write_pointers(Path::new(&args[0])) {
        Ok(rows) => eprintln!("{rows} address streets with house numbers"),
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
