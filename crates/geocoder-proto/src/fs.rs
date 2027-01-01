//! The index read from local files.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use crate::search::Storage;

/// A future that is ready the second time it is asked.
struct Yield(bool);

impl std::future::Future for Yield {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if self.0 {
            return std::task::Poll::Ready(());
        }
        self.0 = true;
        context.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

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
        // Give way once, as a read over the network would: reads asked for
        // together are then in flight together, and the count of rounds a
        // query reports means here what it means on a Worker.
        Yield(false).await;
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
