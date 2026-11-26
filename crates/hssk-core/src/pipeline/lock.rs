//! Cross-platform advisory file lock guarding a single active batch (`src/hssk/pipeline/lock.py`).

use std::fs::{self, File, OpenOptions};
use std::path::Path;

use fs4::TryLockError;

use crate::errors::HsskError;

/// Advisory exclusive non-blocking lock on `data_dir()/hssk.lock`.
///
/// Held for the full duration of a batch across CLI and GUI so two processes cannot both pass
/// `Ledger::done()` before either marks a row pending/done.
pub struct RunLock {
    file: File,
}

impl RunLock {
    /// Attempt to acquire an exclusive non-blocking lock on `path`.
    /// Returns [`HsskError::AlreadyRunning`] if another process or handle holds the lock.
    pub fn acquire(path: &Path) -> Result<Self, HsskError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .create(true)
            .append(true)
            .open(path)?;
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => Ok(Self { file }),
            Err(TryLockError::WouldBlock) => Err(HsskError::AlreadyRunning),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = fs4::FileExt::unlock(&self.file);
    }
}
