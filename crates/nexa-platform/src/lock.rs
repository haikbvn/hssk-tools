//! Cross-platform advisory file locks for single-instance GUI and per-tool batch execution.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

use crate::config::AppSettings;
use crate::errors::NexaError;

/// Advisory file lock enforcing single-instance execution of `nexa-gui`.
pub struct SingleInstanceLock {
    file: File,
}

impl SingleInstanceLock {
    /// Attempt to acquire an exclusive non-blocking lock on `path`.
    /// Returns `Ok(None)` if another instance already holds the lock.
    pub fn try_acquire(path: &Path) -> io::Result<Option<Self>> {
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
        match fs4::FileExt::try_lock(&file) {
            Ok(()) => Ok(Some(Self { file })),
            Err(fs4::TryLockError::WouldBlock) => Ok(None),
            Err(fs4::TryLockError::Error(err)) => Err(err),
        }
    }
}

impl Drop for SingleInstanceLock {
    fn drop(&mut self) {
        let _ = fs4::FileExt::unlock(&self.file);
    }
}

/// Advisory exclusive non-blocking lock guarding concurrent batch/management runs across CLI & GUI.
#[derive(Debug)]
pub struct RunLock {
    file: File,
}

impl RunLock {
    /// Attempt to acquire an exclusive non-blocking lock on `path`.
    /// Returns [`NexaError::AlreadyRunning`] if another process or handle holds the lock.
    pub fn acquire(path: &Path) -> Result<Self, NexaError> {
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
            Err(TryLockError::WouldBlock) => Err(NexaError::AlreadyRunning),
            Err(TryLockError::Error(err)) => Err(err.into()),
        }
    }

    /// Acquire the global run lock (`AppSettings::run_lock_file()`).
    pub fn acquire_for_settings(settings: &AppSettings) -> Result<Self, NexaError> {
        let path = settings.run_lock_file()?;
        Self::acquire(&path)
    }

    /// Acquire a per-tool run lock (`AppSettings::tool_run_lock_file(tool_id)`).
    pub fn acquire_for_tool(settings: &AppSettings, tool_id: &str) -> Result<Self, NexaError> {
        let path = settings.tool_run_lock_file(tool_id)?;
        Self::acquire(&path)
    }
}

impl Drop for RunLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
