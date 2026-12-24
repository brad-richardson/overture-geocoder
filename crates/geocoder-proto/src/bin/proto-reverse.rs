//! Write the reverse files of a built index: `proto-reverse <index-dir>`.
//! They are made from `records.bin` and `numbers.bin`; nothing else of the
//! index changes.

use std::path::Path;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("usage: proto-reverse <index-dir>");
        std::process::exit(2);
    }
    let started = Instant::now();
    match geocoder_proto::reverse::write_files(Path::new(&args[0]), 16 << 20) {
        Ok((blocks, points)) => eprintln!(
            "[{:7.1}s] {blocks} record blocks, {points} address points",
            started.elapsed().as_secs_f64()
        ),
        Err(message) => {
            eprintln!("error: {message}");
            std::process::exit(1);
        }
    }
}
