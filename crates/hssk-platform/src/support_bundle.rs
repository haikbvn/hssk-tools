//! Build a redacted support bundle zip.
//!
//! Includes `snapshot.json`, double-redacted logs (`logs/*.log*`), module mapping YAML files
//! (`config/...`), and — only when opted in — the newest run's `events.jsonl`.
//! Never reads or includes `secrets/`, `hssk.db`, `hssk.db-wal`, `hssk.db-shm`, `payloads/`,
//! or `search_response_*.json`.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::Utc;
use serde::Serialize;
use serde_json::{Value, json};
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::config::Settings;
use crate::errors::HsskError;
use crate::logging::redact_secrets;

#[derive(Serialize)]
struct SettingsSnapshot {
    base_url: String,
    login_url: String,
    request_delay: f64,
    jitter: f64,
    max_retries: u32,
    backoff_base: f64,
    backoff_cap: f64,
    circuit_breaker_threshold: usize,
    connect_timeout: f64,
    read_timeout: f64,
    token_exp_skew: i64,
    output_retention_days: u64,
    auth_header_profile: &'static str,
    data_dir: Option<String>,
    config_dir: Option<String>,
    secrets_dir: Option<String>,
}

impl From<&Settings> for SettingsSnapshot {
    fn from(s: &Settings) -> Self {
        Self {
            base_url: s.base_url.clone(),
            login_url: s.login_url.clone(),
            request_delay: s.request_delay,
            jitter: s.jitter,
            max_retries: s.max_retries,
            backoff_base: s.backoff_base,
            backoff_cap: s.backoff_cap,
            circuit_breaker_threshold: s.circuit_breaker_threshold,
            connect_timeout: s.connect_timeout,
            read_timeout: s.read_timeout,
            token_exp_skew: s.token_exp_skew,
            output_retention_days: s.output_retention_days,
            auth_header_profile: s.auth_header_profile.as_str(),
            data_dir: s.data_dir().ok().map(|p| p.display().to_string()),
            config_dir: s.config_dir().ok().map(|p| p.display().to_string()),
            secrets_dir: s.secrets_dir().ok().map(|p| p.display().to_string()),
        }
    }
}

fn build_snapshot(settings: &Settings, extra_snapshot: Option<Value>) -> Value {
    let mut snap = json!({
        "generated_at": Utc::now().to_rfc3339(),
        "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        "versions": {
            "hssk-tools": crate::crate_version(),
        },
        "settings": SettingsSnapshot::from(settings),
    });
    if let Some(ui) = extra_snapshot
        && let Some(obj) = snap.as_object_mut()
    {
        obj.insert("ui".to_string(), ui);
    }
    snap
}

fn latest_events_jsonl(settings: &Settings) -> Option<PathBuf> {
    let base = settings.output_dir().ok()?;
    let entries = fs::read_dir(&base).ok()?;
    let mut runs: Vec<(f64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            let name = path.file_name()?.to_str()?;
            if !name.starts_with("run-") {
                return None;
            }
            let mtime = entry
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs_f64();
            Some((mtime, path))
        })
        .collect();

    runs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, run_dir) in runs.into_iter().rev() {
        let candidate = run_dir.join("events.jsonl");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn is_yaml_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "yaml" | "yml"))
}

fn collect_config_yamls(config_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(config_dir) else {
        return out;
    };

    for entry in entries.flatten() {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_yaml_file(&p) {
            out.push((format!("config/{name}"), p));
        } else if name == "modules" && p.is_dir() {
            let Ok(mod_dirs) = fs::read_dir(&p) else {
                continue;
            };
            for mod_entry in mod_dirs.flatten() {
                let mod_path = mod_entry.path();
                if !mod_path.is_dir() {
                    continue;
                }
                let Some(mod_id) = mod_path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Ok(mod_files) = fs::read_dir(&mod_path) else {
                    continue;
                };
                for mf in mod_files.flatten() {
                    let mp = mf.path();
                    if is_yaml_file(&mp)
                        && let Some(fname) = mp.file_name().and_then(|n| n.to_str())
                    {
                        out.push((format!("config/modules/{mod_id}/{fname}"), mp));
                    }
                }
            }
        }
    }

    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn zip_err(err: zip::result::ZipError) -> HsskError {
    HsskError::Io(std::io::Error::other(err.to_string()))
}

/// Write a redacted diagnostic support zip to `dest_zip` and return the path.
///
/// Explicitly excludes `secrets/` and SQLite database files (`hssk.db`, `hssk.db-wal`,
/// `hssk.db-shm`) which may contain tokens or patient identifiers.
pub fn build_support_bundle(
    settings: &Settings,
    dest_zip: &Path,
    include_events: bool,
    extra_snapshot: Option<Value>,
) -> Result<PathBuf, HsskError> {
    if let Some(parent) = dest_zip.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let file = File::create(dest_zip)?;
    let mut zf = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // 1. Redacted snapshot.json
    let snapshot_text = serde_json::to_string_pretty(&build_snapshot(settings, extra_snapshot))?;
    let redacted_snapshot = redact_secrets(&snapshot_text);
    zf.start_file("snapshot.json", options).map_err(zip_err)?;
    zf.write_all(redacted_snapshot.as_bytes())?;

    // 2. Double-redacted logs (`data_dir()/logs/*.log*`)
    if let Ok(logs_dir) = settings.logs_dir()
        && logs_dir.is_dir()
        && let Ok(entries) = fs::read_dir(&logs_dir)
    {
        let mut log_files: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let p = entry.path();
                if !p.is_file() {
                    return None;
                }
                let name = p.file_name()?.to_str()?;
                name.contains(".log").then_some(p)
            })
            .collect();
        log_files.sort();
        for log_path in log_files {
            let Ok(raw_bytes) = fs::read(&log_path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&raw_bytes);
            let redacted = redact_secrets(&text);
            if let Some(name) = log_path.file_name().and_then(|n| n.to_str()) {
                zf.start_file(format!("logs/{name}"), options)
                    .map_err(zip_err)?;
                zf.write_all(redacted.as_bytes())?;
            }
        }
    }

    // 3. YAML mapping configs under config_dir (never secrets/ or hssk.db*)
    if let Ok(cfg_dir) = settings.config_dir()
        && cfg_dir.is_dir()
    {
        for (zip_name, path) in collect_config_yamls(&cfg_dir) {
            if let Ok(bytes) = fs::read(&path) {
                zf.start_file(zip_name, options).map_err(zip_err)?;
                zf.write_all(&bytes)?;
            }
        }
    }

    // 4. Optional newest events.jsonl (only when explicitly opted in)
    if include_events
        && let Some(events_path) = latest_events_jsonl(settings)
        && let Ok(bytes) = fs::read(&events_path)
    {
        zf.start_file("events.jsonl", options).map_err(zip_err)?;
        zf.write_all(&bytes)?;
    }

    zf.finish().map_err(zip_err)?;
    Ok(dest_zip.to_path_buf())
}
