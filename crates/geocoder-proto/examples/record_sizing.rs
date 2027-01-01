//! Stream an existing index through the trial encoder, without creating a
//! second index. Includes the frame headers and the last partial block.
use geocoder_proto::{format::RECORD_BLOCK, records};
use std::path::Path;

fn main() -> Result<(), String> {
    let dir = std::env::args()
        .nth(1)
        .ok_or("usage: record_sizing INDEX")?;
    let mut scan = records::Scan::open(Path::new(&dir))?;
    let mut block = Vec::new();
    let mut packed = Vec::new();
    let (mut raw, mut compressed, mut n) = (0u64, 0u64, 0usize);
    loop {
        let mut rows = 0;
        block.clear();
        while rows < RECORD_BLOCK {
            let Some((_, line)) = scan.next_line()? else {
                break;
            };
            block.extend_from_slice(line);
            block.push(b'\n');
            rows += 1;
        }
        if rows == 0 {
            break;
        }
        n += rows;
        raw += block.len() as u64;
        packed.clear();
        compressed += records::write_block(&mut packed, &block, true)?;
        let decoded = snap::raw::Decoder::new()
            .decompress_vec(&packed[8..])
            .map_err(|e| e.to_string())?;
        if decoded != block {
            return Err(format!("mismatch at row {n}"));
        }
    }
    println!("rows={n} raw_bytes={raw} compressed_bytes={compressed}");
    Ok(())
}
