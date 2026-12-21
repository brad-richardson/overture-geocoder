//! The index read from local files.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use crate::search::Storage;

pub struct FsStorage {
    dir: PathBuf,
}

impl FsStorage {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }
}

impl Storage for FsStorage {
    async fn read(&self, file: &str, offset: u64, length: usize) -> Result<Vec<u8>, String> {
        let handle = File::open(self.dir.join(file)).map_err(|error| error.to_string())?;
        let mut buffer = vec![0u8; length];
        handle
            .read_exact_at(&mut buffer, offset)
            .map_err(|error| error.to_string())?;
        Ok(buffer)
    }

    async fn read_all(&self, file: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.dir.join(file)).map_err(|error| format!("read {file}: {error}"))
    }

    async fn size(&self, file: &str) -> Result<Option<u64>, String> {
        match std::fs::metadata(self.dir.join(file)) {
            Ok(meta) => Ok(Some(meta.len())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }
}
