//! Independently framed Snappy records for the optional local build trial.
//! Offsets always count physical bytes. Reverse lookups can read consecutive
//! blocks in a single range. Plain TSV indexes need no conversion.
use crate::search::Storage;

const MAGIC: &[u8; 4] = b"\0SZ1";
const MAX_BLOCK: usize = 8 << 20;
pub const CODEC: &str = "snappy-block-v1";

pub fn compressed(meta: &serde_json::Value) -> Result<bool, String> {
    if !meta.is_object()
        || meta
            .get("schema")
            .is_some_and(|s| s != "geocoder-proto-index-v1" && s != crate::format::SPLIT_SCHEMA)
    {
        return Err("unsupported index schema".into());
    }
    if let Some(codec) = meta.get("records_codec") {
        if codec != CODEC {
            return Err(format!("unsupported record codec: {codec}"));
        }
    }
    Ok(meta.get("records_codec").is_some())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_block(
    writer: &mut impl std::io::Write,
    block: &[u8],
    packed: bool,
) -> Result<u64, String> {
    if !packed {
        writer.write_all(block).map_err(|e| e.to_string())?;
        return Ok(block.len() as u64);
    }
    if block.is_empty() || block.len() > MAX_BLOCK {
        return Err(format!("unsupported record block size {}", block.len()));
    }
    let bytes = snap::raw::Encoder::new()
        .compress_vec(block)
        .map_err(|e| e.to_string())?;
    writer
        .write_all(MAGIC)
        .and_then(|_| writer.write_all(&(bytes.len() as u32).to_le_bytes()))
        .and_then(|_| writer.write_all(&bytes))
        .map_err(|e| e.to_string())?;
    Ok(8 + bytes.len() as u64)
}

fn unpack(input: &[u8], out: &mut Vec<u8>) -> Result<usize, String> {
    if input.len() < 8 || !input.starts_with(MAGIC) {
        return Err("invalid record frame".into());
    }
    let n = u32::from_le_bytes(input[4..8].try_into().unwrap()) as usize;
    let data = input[8..].get(..n).ok_or("truncated record frame")?;
    let len = snap::raw::decompress_len(data).map_err(|e| e.to_string())?;
    if !(1..=MAX_BLOCK).contains(&len) {
        return Err("invalid record block length".into());
    }
    let start = out.len();
    let end = start.checked_add(len).ok_or("record length overflow")?;
    if end > 16 << 20 {
        return Err("combined record read exceeds 16 MiB".into());
    }
    out.resize(end, 0);
    snap::raw::Decoder::new()
        .decompress(data, &mut out[start..])
        .map_err(|e| e.to_string())?;
    if out.last() != Some(&b'\n') {
        return Err("unterminated record".into());
    }
    Ok(8 + n)
}

pub async fn read<S: Storage>(
    storage: &S,
    file: &str,
    offset: u64,
    length: usize,
    packed: bool,
) -> Result<Vec<u8>, String> {
    let bytes = storage.read(file, offset, length).await?;
    if matches!(
        file,
        "reverse-blocks.bin" | "reverse-points.bin" | "numbers.bin"
    ) && bytes.len() != length
    {
        return Err(format!("short read of {file}"));
    }
    if file != "records.bin" {
        return Ok(bytes);
    }
    if bytes.len() != length {
        return Err("short record read".into());
    }
    if packed != (bytes.first() == Some(&0)) {
        return Err("record codec mismatch".into());
    }
    if !packed {
        return Ok(bytes);
    }
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        pos += unpack(&bytes[pos..], &mut out)?;
    }
    Ok(out)
}

/// Native sequential reader for side tables. Only block boundaries have
/// meaningful byte offsets for compressed records.
#[cfg(not(target_arch = "wasm32"))]
pub struct Scan {
    file: memmap2::Mmap,
    packed: bool,
    offset: usize,
    frame_start: usize,
    block: Vec<u8>,
    pos: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Scan {
    pub fn open(dir: &std::path::Path) -> Result<Self, String> {
        let handle = std::fs::File::open(dir.join("records.bin")).map_err(|e| e.to_string())?;
        // Safety: builders finish writing the immutable records before scanning.
        let file = unsafe { memmap2::Mmap::map(&handle) }.map_err(|e| e.to_string())?;
        let meta = std::fs::read(dir.join("meta.json")).map_err(|e| e.to_string())?;
        let packed = compressed(&serde_json::from_slice(&meta).map_err(|e| e.to_string())?)?;
        if packed != (file.first() == Some(&0)) {
            return Err("record codec mismatch".into());
        }
        Ok(Self {
            file,
            packed,
            offset: 0,
            frame_start: 0,
            block: Vec::new(),
            pos: 0,
        })
    }

    pub fn file_len(&self) -> u64 {
        self.file.len() as u64
    }

    pub fn next_line(&mut self) -> Result<Option<(u64, &[u8])>, String> {
        if self.packed && self.pos == self.block.len() {
            if self.offset == self.file.len() {
                return Ok(None);
            }
            self.frame_start = self.offset;
            self.block.clear();
            self.offset += unpack(&self.file[self.offset..], &mut self.block)?;
            self.pos = 0;
        }
        let (bytes, start) = if self.packed {
            (&self.block[..], self.frame_start)
        } else {
            (&self.file[..], self.pos)
        };
        let rest = &bytes[self.pos..];
        if rest.is_empty() {
            return Ok(None);
        }
        let end = rest
            .iter()
            .position(|b| *b == b'\n')
            .ok_or("unterminated record")?;
        self.pos += end + 1;
        Ok(Some((start as u64, &rest[..end])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_reject_truncation_and_unknown_codec() {
        let mut buf = Vec::new();
        write_block(&mut buf, b"abc\n", true).unwrap();
        for n in 0..buf.len() {
            assert!(unpack(&buf[..n], &mut Vec::new()).is_err());
        }
        assert!(compressed(&serde_json::json!({"records_codec": "unknown"})).is_err());
    }
}
