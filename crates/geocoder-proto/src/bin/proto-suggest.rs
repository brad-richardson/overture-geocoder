//! Write the optional suggestion pages for a built index: `proto-suggest <index-dir>`.

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: proto-suggest <index-dir>");
        std::process::exit(2);
    }
    match geocoder_proto::suggest::build::write(Path::new(&args[0])) {
        Ok(rows) => eprintln!("{rows} suggestion keys and records"),
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
