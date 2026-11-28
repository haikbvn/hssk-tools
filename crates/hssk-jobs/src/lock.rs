//! Cross-platform advisory file lock guarding a single active batch across GUI and CLI.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::Path;

use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;

/// Advisory exclusive non-blocking lock on `Settings::run_lock_file()`.
///
/// Held for the full duration of a batch across CLI and GUI so two processes cannot both pass
/// ledger checks before either marks a row `pending` or `done`.
#[derive(Debug)]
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
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(TryLockError::WouldBlock) => Err(HsskError::AlreadyRunning),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    /// Attempt to acquire the run lock configured by `settings.run_lock_file()`.
    pub fn acquire_for_settings(settings: &Settings) -> Result<Self, HsskError> {
        let path = settings.run_lock_file()?;
        Self::acquire(&path)
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
