//! Build a redacted support bundle zip.
//!
//! Includes `snapshot.json`, double-redacted logs (`logs/*.log*`), tool YAML config files
//! (`config/...`), and — only when opted in — the newest run's `events.jsonl`.
//! Never reads or includes `secrets/`, `nexa.db`, `nexa.db-wal`, `nexa.db-shm`, `payloads/`,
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

use crate::config::AppSettings;
use crate::errors::NexaError;
use crate::http::HttpThrottleConfig;
use crate::logging::{REDACTED, redact_secrets};

const MAX_YAML_DEPTH: usize = 8;

#[derive(Serialize)]
struct HttpThrottleSnapshot {
    request_delay: f64,
    jitter: f64,
    max_retries: u32,
    backoff_base: f64,
    backoff_cap: f64,
    circuit_breaker_threshold: usize,
    connect_timeout: f64,
    read_timeout: f64,
}

impl From<&HttpThrottleConfig> for HttpThrottleSnapshot {
    fn from(h: &HttpThrottleConfig) -> Self {
        Self {
            request_delay: h.request_delay,
            jitter: h.jitter,
            max_retries: h.max_retries,
            backoff_base: h.backoff_base,
            backoff_cap: h.backoff_cap,
            circuit_breaker_threshold: h.circuit_breaker_threshold,
            connect_timeout: h.connect_timeout,
            read_timeout: h.read_timeout,
        }
    }
}

#[derive(Serialize)]
struct SettingsSnapshot {
    output_retention_days: u64,
    default_http: HttpThrottleSnapshot,
    data_dir: Option<String>,
    config_dir: Option<String>,
    secrets_dir: Option<String>,
}

impl From<&AppSettings> for SettingsSnapshot {
    fn from(s: &AppSettings) -> Self {
        Self {
            output_retention_days: s.output_retention_days,
            default_http: HttpThrottleSnapshot::from(&s.default_http),
            data_dir: s.data_dir().ok().map(|p| p.display().to_string()),
            config_dir: s.config_dir().ok().map(|p| p.display().to_string()),
            secrets_dir: s.secrets_dir().ok().map(|p| p.display().to_string()),
        }
    }
}

fn build_snapshot(settings: &AppSettings, extra_snapshot: Option<Value>) -> Value {
    let mut snap = json!({
        "generated_at": Utc::now().to_rfc3339(),
        "platform": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        "versions": {
            "nexa": crate::crate_version(),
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

fn collect_run_dirs(base: &Path, out: &mut Vec<(f64, PathBuf)>) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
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
            if let Ok(Ok(d)) = fs::symlink_metadata(&path)
                .and_then(|m| m.modified())
                .map(|t| t.duration_since(UNIX_EPOCH))
            {
                out.push((d.as_secs_f64(), path));
            }
        } else if let Ok(sub_entries) = fs::read_dir(&path) {
            for sub in sub_entries.flatten() {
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
                if sub_name.starts_with("run-")
                    && let Ok(Ok(d)) = fs::symlink_metadata(&sub_path)
                        .and_then(|m| m.modified())
                        .map(|t| t.duration_since(UNIX_EPOCH))
                {
                    out.push((d.as_secs_f64(), sub_path));
                }
            }
        }
    }
}

fn latest_events_jsonl(settings: &AppSettings) -> Option<PathBuf> {
    let base = settings.output_dir().ok()?;
    let mut runs: Vec<(f64, PathBuf)> = Vec::new();
    collect_run_dirs(&base, &mut runs);

    runs.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (_, run_dir) in runs.into_iter().rev() {
        let candidate = run_dir.join("events.jsonl");
        if fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_file()) {
            return Some(candidate);
        }
    }
    None
}

fn has_yaml_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "yaml" | "yml"))
}

fn collect_yaml_tree(dir: &Path, zip_prefix: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    if depth >= MAX_YAML_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if ft.is_file() && has_yaml_extension(&p) {
            out.push((format!("{zip_prefix}/{name}"), p));
        } else if ft.is_dir() {
            collect_yaml_tree(&p, &format!("{zip_prefix}/{name}"), depth + 1, out);
        }
    }
}

fn collect_config_yamls(config_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(config_dir) else {
        return out;
    };

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if ft.is_file() && has_yaml_extension(&p) {
            out.push((format!("config/{name}"), p));
        } else if name == "tools" && ft.is_dir() {
            collect_yaml_tree(&p, "config/tools", 0, &mut out);
        }
    }

    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn strip_inline_yaml_comment(raw: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut prev_ws = true;
    for (idx, ch) in raw.char_indices() {
        if escaped {
            escaped = false;
            prev_ws = false;
            continue;
        }
        match ch {
            '\\' if in_double => {
                escaped = true;
                prev_ws = false;
            }
            '\'' if !in_double => {
                in_single = !in_single;
                prev_ws = false;
            }
            '"' if !in_single => {
                in_double = !in_double;
                prev_ws = false;
            }
            '#' if !in_single && !in_double && prev_ws => {
                return raw[..idx].trim_end();
            }
            _ => {
                prev_ws = ch.is_whitespace();
            }
        }
    }
    raw.trim_end()
}

fn find_yaml_colon(segment: &str) -> Option<usize> {
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut iter = segment.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ':' if !in_single && !in_double => {
                let next_is_sep = iter.peek().is_none_or(|(_, n)| n.is_whitespace());
                if next_is_sep {
                    return Some(idx);
                }
            }
            _ => {}
        }
    }
    None
}

fn flow_is_balanced(s: &str, open: char, close: char) -> bool {
    let mut depth: i32 = 0;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            c if !in_single && !in_double && c == open => depth += 1,
            c if !in_single && !in_double && c == close => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
                if depth == 0 && idx + ch.len_utf8() != s.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0 && !in_single && !in_double
}

fn split_flow_items(inner: &str) -> Vec<&str> {
    let mut items = Vec::new();
    let mut start = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for (idx, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' if !in_single && !in_double => brace_depth += 1,
            '}' if !in_single && !in_double => brace_depth = brace_depth.saturating_sub(1),
            '[' if !in_single && !in_double => bracket_depth += 1,
            ']' if !in_single && !in_double => bracket_depth = bracket_depth.saturating_sub(1),
            ',' if !in_single && !in_double && brace_depth == 0 && bracket_depth == 0 => {
                items.push(inner[start..idx].trim());
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        items.push(tail);
    }
    items
}

fn redact_yaml_flow_or_scalar(raw_val: &str) -> String {
    let val = strip_inline_yaml_comment(raw_val).trim();
    if val.starts_with('{') && val.ends_with('}') && flow_is_balanced(val, '{', '}') {
        let inner = val[1..val.len() - 1].trim();
        if inner.is_empty() {
            return "{}".to_string();
        }
        let parts: Vec<String> = split_flow_items(inner)
            .into_iter()
            .map(|entry| {
                if let Some(colon) = find_yaml_colon(entry) {
                    let key = entry[..colon].trim();
                    let v = entry[colon + 1..].trim();
                    format!("{key}: {}", redact_yaml_flow_or_scalar(v))
                } else {
                    format!("\"{REDACTED}\"")
                }
            })
            .collect();
        return format!("{{ {} }}", parts.join(", "));
    }
    if val.starts_with('[') && val.ends_with(']') && flow_is_balanced(val, '[', ']') {
        let inner = val[1..val.len() - 1].trim();
        if inner.is_empty() {
            return "[]".to_string();
        }
        let parts: Vec<String> = split_flow_items(inner)
            .into_iter()
            .map(redact_yaml_flow_or_scalar)
            .collect();
        return format!("[{}]", parts.join(", "));
    }
    format!("\"{REDACTED}\"")
}

/// Sanitize a YAML mapping config for inclusion in a support bundle.
///
/// Replaces any scalar values under a top-level `defaults:` block with `"«redacted»"` while
/// preserving keys/structure and diagnostic sections (`columns:`, `search:`, `computed:`), then
/// runs [`redact_secrets`] across the full YAML text. Never fails.
pub fn sanitize_support_yaml(raw: &str) -> String {
    let trailing_newline = raw.ends_with('\n');
    let mut kept_lines: Vec<String> = Vec::new();
    let mut in_defaults = false;
    let mut skip_indent: Option<usize> = None;

    for raw_line in raw.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();

        if !in_defaults {
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if indent == 0
                && !trimmed.is_empty()
                && !trimmed.starts_with('#')
                && let Some(colon) = find_yaml_colon(line)
            {
                let key = line[..colon].trim().trim_matches(|c| c == '"' || c == '\'');
                if key == "defaults" {
                    let after = strip_inline_yaml_comment(&line[colon + 1..]).trim();
                    if after.is_empty() {
                        in_defaults = true;
                        skip_indent = None;
                        kept_lines.push(line.to_string());
                    } else {
                        kept_lines.push(format!(
                            "{} {}",
                            &line[..=colon],
                            redact_yaml_flow_or_scalar(after)
                        ));
                        // If `defaults:` had a multiline value starting on this line (e.g. `|` or
                        // unclosed flow map), skip indented continuation lines.
                        in_defaults = true;
                        skip_indent = Some(0);
                    }
                    continue;
                }
            }
            kept_lines.push(line.to_string());
            continue;
        }

        // Currently inside top-level `defaults:` block.
        if trimmed.is_empty() {
            if skip_indent.is_none() {
                kept_lines.push(line.to_string());
            }
            continue;
        }

        let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
        if let Some(sk) = skip_indent {
            if indent > sk {
                // Skip continuation line (including `#` lines inside block scalars).
                continue;
            }
            skip_indent = None;
        }

        if trimmed.starts_with('#') {
            kept_lines.push(line.to_string());
            continue;
        }

        if indent == 0 {
            // Exited `defaults:` block into another top-level key or document marker.
            in_defaults = false;
            kept_lines.push(line.to_string());
            continue;
        }

        let indent_str = &line[..indent];
        let body = &line[indent..];

        // Sequence item line (`- ...`)
        if let Some(after_dash) = body.strip_prefix('-')
            && (after_dash.is_empty() || after_dash.starts_with([' ', '\t']))
        {
            let rest = after_dash.trim_start_matches([' ', '\t']);
            let rest_col = indent + 1 + (after_dash.len() - rest.len());
            if rest.is_empty() || rest.starts_with('#') {
                kept_lines.push(line.to_string());
            } else if let Some(colon) = find_yaml_colon(rest) {
                let val = strip_inline_yaml_comment(&rest[colon + 1..]).trim();
                let prefix = &line[..rest_col + colon + 1];
                if val.is_empty() {
                    kept_lines.push(prefix.to_string());
                } else {
                    kept_lines.push(format!("{prefix} {}", redact_yaml_flow_or_scalar(val)));
                    skip_indent = Some(rest_col);
                }
            } else {
                kept_lines.push(format!(
                    "{indent_str}- {}",
                    redact_yaml_flow_or_scalar(rest)
                ));
                skip_indent = Some(indent);
            }
            continue;
        }

        // Mapping entry line (`key: value`)
        if let Some(colon) = find_yaml_colon(body) {
            let val = strip_inline_yaml_comment(&body[colon + 1..]).trim();
            let prefix = &line[..indent + colon + 1];
            if val.is_empty() {
                kept_lines.push(prefix.to_string());
            } else {
                kept_lines.push(format!("{prefix} {}", redact_yaml_flow_or_scalar(val)));
                skip_indent = Some(indent);
            }
            continue;
        }

        // Unrecognized indented continuation line inside `defaults:`: omit to avoid leaking
        // multiline scalar fragments.
    }

    let mut joined = kept_lines.join("\n");
    if trailing_newline {
        joined.push('\n');
    }
    redact_secrets(&joined)
}

fn zip_err(err: zip::result::ZipError) -> NexaError {
    NexaError::Io(std::io::Error::other(err.to_string()))
}

/// Write a redacted diagnostic support zip to `dest_zip` and return the path.
///
/// Explicitly excludes `secrets/` and SQLite database files (`nexa.db`, `nexa.db-wal`,
/// `nexa.db-shm`) which may contain tokens or sensitive identifiers.
pub fn build_support_bundle(
    settings: &AppSettings,
    dest_zip: &Path,
    include_events: bool,
    extra_snapshot: Option<Value>,
) -> Result<PathBuf, NexaError> {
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
                let ft = entry.file_type().ok()?;
                if ft.is_symlink() || !ft.is_file() {
                    return None;
                }
                let p = entry.path();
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

    // 3. Sanitized YAML mapping configs under config_dir (never secrets/ or nexa.db*)
    if let Ok(cfg_dir) = settings.config_dir()
        && cfg_dir.is_dir()
    {
        for (zip_name, path) in collect_config_yamls(&cfg_dir) {
            if let Ok(bytes) = fs::read(&path) {
                let text = String::from_utf8_lossy(&bytes);
                let sanitized = sanitize_support_yaml(&text);
                zf.start_file(zip_name, options).map_err(zip_err)?;
                zf.write_all(sanitized.as_bytes())?;
            }
        }
    }

    // 4. Optional newest events.jsonl (only when explicitly opted in, always redacted)
    if include_events
        && let Some(events_path) = latest_events_jsonl(settings)
        && let Ok(bytes) = fs::read(&events_path)
    {
        let text = String::from_utf8_lossy(&bytes);
        let redacted = redact_secrets(&text);
        zf.start_file("events.jsonl", options).map_err(zip_err)?;
        zf.write_all(redacted.as_bytes())?;
    }

    zf.finish().map_err(zip_err)?;
    Ok(dest_zip.to_path_buf())
}
