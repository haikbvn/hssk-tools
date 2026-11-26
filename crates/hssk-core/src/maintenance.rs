//! Retention housekeeping for run-report folders (patient PII at rest).
//!
//! Mirrors `src/hssk/maintenance.py`: never deletes automatically by default; only targets
//! `run-*` directories directly under `base` whose mtime is older than `retention_days`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SECONDS_PER_DAY: f64 = 86_400.0;

fn now_unix_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Return `run-*` subdirectories under `base` last modified more than `retention_days` ago.
///
/// `now_unix` is injectable for deterministic tests. `retention_days == 0` disables retention
/// and returns an empty `Vec`.
pub fn find_old_runs(base: &Path, retention_days: u64, now_unix: Option<f64>) -> Vec<PathBuf> {
    if retention_days == 0 || !base.is_dir() {
        return Vec::new();
    }

    let now = now_unix.unwrap_or_else(now_unix_f64);
    let cutoff = now - (retention_days as f64) * SECONDS_PER_DAY;

    let Ok(entries) = fs::read_dir(base) else {
        return Vec::new();
    };

    let mut old = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("run-") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let mtime = modified
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        if mtime < cutoff {
            old.push(path);
        }
    }

    old.sort();
    old
}

/// Recursively remove each directory in `paths`, ignoring per-directory I/O errors.
/// Returns the count of directories successfully removed.
pub fn purge_runs(paths: &[PathBuf]) -> usize {
    let mut removed = 0usize;
    for path in paths {
        if fs::remove_dir_all(path).is_ok() {
            removed += 1;
        }
    }
    removed
}
