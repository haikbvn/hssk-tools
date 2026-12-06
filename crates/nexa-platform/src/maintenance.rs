//! Retention housekeeping for run-report folders (sensitive data at rest).
//!
//! Never deletes automatically by default; targets `run-*` directories both directly under
//! `base` (`<output_dir>/run-*`) and one level below per tool (`<output_dir>/<tool_id>/run-*`)
//! whose mtime is older than `retention_days`.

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

fn check_run_dir(path: &Path, cutoff: f64, old: &mut Vec<PathBuf>) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    let Ok(modified) = meta.modified() else {
        return;
    };
    let mtime = modified
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    if mtime < cutoff {
        old.push(path.to_path_buf());
    }
}

/// Return `run-*` subdirectories under `<base>/run-*` and `<base>/<tool_id>/run-*` last
/// modified more than `retention_days` ago.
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
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() || !ft.is_dir() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with("run-") {
            check_run_dir(&path, cutoff, &mut old);
        } else if let Ok(tool_entries) = fs::read_dir(&path) {
            for sub in tool_entries.flatten() {
                let Ok(sub_ft) = sub.file_type() else {
                    continue;
                };
                if sub_ft.is_symlink() || !sub_ft.is_dir() {
                    continue;
                }
                let sub_path = sub.path();
                let Some(sub_name) = sub_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if sub_name.starts_with("run-") {
                    check_run_dir(&sub_path, cutoff, &mut old);
                }
            }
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
