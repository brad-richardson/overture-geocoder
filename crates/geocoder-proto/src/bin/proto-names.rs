//! Write the exact-name table for a built index: `proto-names <index-dir>`.

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: proto-names <index-dir>");
        std::process::exit(2);
    }
    match geocoder_proto::accel::write_names(Path::new(&args[0])) {
        Ok(pages) => eprintln!("{pages} pages of names"),
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
