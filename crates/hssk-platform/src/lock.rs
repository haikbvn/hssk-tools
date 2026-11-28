use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

use fs4::TryLockError;

/// Advisory file lock enforcing single-instance execution of `hssk-gui`.
pub struct SingleInstanceLock {
    file: File,
}

impl SingleInstanceLock {
    /// Attempt to acquire an exclusive non-blocking lock on `path`.
    /// Returns `Ok(None)` if another instance already holds the lock.
    pub fn try_acquire(path: &Path) -> io::Result<Option<Self>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => Ok(Some(Self { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err),
        }
    }
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        let _ = fs4::FileExt::unlock(&self.file);
    }
}
