//! GitHub release check and fail-closed SHA-256 asset downloader for assisted updates.
//!
//! Isolated from [`crate::api::client::ThrottledApiClient`] (anonymous GitHub-only HTTP client,
//! strict host + HTTPS + SHA-256 verification).

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
use reqwest::{Client, Url, redirect};
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::config::AppSettings;
use crate::errors::NexaError;
use crate::http::HeaderProfile;

macro_rules! github_repo {
    () => {
        "haikbvn/hssk-tools"
    };
}

pub const GITHUB_REPO: &str = github_repo!();
pub const LATEST_RELEASE_URL: &str = concat!(
    "https://api.github.com/repos/",
    github_repo!(),
    "/releases/latest"
);
pub const RELEASES_PAGE_URL: &str = concat!("https://github.com/", github_repo!(), "/releases");

const ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];
const MAX_REDIRECTS: usize = 5;
pub const MAX_UPDATE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_RELEASE_NOTES_BYTES: usize = 4096;

/// Downloadable release asset metadata parsed from GitHub Releases JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

/// Release metadata returned by GitHub's `releases/latest` endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub html_url: String,
    pub assets: Vec<Asset>,
    pub body: Option<String>,
    pub published_at: Option<String>,
}

/// Typed errors produced by [`download_asset`].
#[derive(Debug, Error)]
pub enum UpdateDownloadError {
    #[error("release asset has no sha256 digest — refusing unverifiable download")]
    MissingDigest,

    #[error("refusing download from unexpected URL: {0}")]
    DisallowedUrl(String),

    #[error("refusing redirect to disallowed target: {0}")]
    DisallowedRedirect(String),

    #[error("too many redirects while downloading update")]
    TooManyRedirects,

    #[error("update download cancelled")]
    Cancelled,

    #[error("size mismatch: expected {expected}, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },

    #[error("checksum mismatch")]
    ChecksumMismatch,

    #[error("HTTP error downloading update: {0}")]
    Http(String),

    #[error("I/O error downloading update: {0}")]
    Io(#[from] std::io::Error),
}

/// Parse a release tag or version string using `semver` after stripping leading `v`/`V`
/// and normalizing 1- or 2-component numeric tags (e.g. `1.4` -> `1.4.0`).
pub fn parse_version(tag: &str) -> Option<Version> {
    let trimmed = tag.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        return None;
    }
    if let Ok(v) = Version::parse(stripped) {
        return Some(v);
    }
    if !stripped.contains(['-', '+']) {
        let parts: Vec<&str> = stripped.split('.').collect();
        if (1..=2).contains(&parts.len())
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            let padded = match parts.len() {
                1 => format!("{}.0.0", parts[0]),
                2 => format!("{}.{}.0", parts[0], parts[1]),
                _ => unreachable!(),
            };
            return Version::parse(&padded).ok();
        }
    }
    None
}

/// Return `true` when `latest_tag` is strictly newer than `current` under SemVer rules.
pub fn is_newer(latest_tag: &str, current: &str) -> bool {
    let (Some(latest), Some(cur)) = (parse_version(latest_tag), parse_version(current)) else {
        return false;
    };
    latest > cur
}

fn parse_digest(val: Option<&Value>) -> Option<String> {
    let s = val?.as_str()?;
    let hex = s.strip_prefix("sha256:")?;
    if hex.is_empty() {
        None
    } else {
        Some(hex.to_string())
    }
}

fn extract_assets(raw: Option<&Value>) -> Vec<Asset> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut assets = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(name) = obj
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(url) = obj
            .get("browser_download_url")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(size) = obj.get("size").and_then(Value::as_u64) else {
            continue;
        };
        let sha256 = parse_digest(obj.get("digest"));
        assets.push(Asset {
            name: name.to_string(),
            url: url.to_string(),
            size,
            sha256,
        });
    }
    assets
}

fn parse_trimmed_non_empty(val: Option<&Value>) -> Option<String> {
    let trimmed = val?.as_str()?.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn truncate_release_notes(raw: &str, max_bytes: usize) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() <= max_bytes {
        return Some(trimmed.to_string());
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = trimmed[..end].trim_end();
    Some(format!("{prefix}…"))
}

/// Parse tag, html_url, assets, optional release notes, and published timestamp
/// from a GitHub Releases API JSON payload.
pub fn extract_release_info(data: &Value) -> Option<ReleaseInfo> {
    let obj = data.as_object()?;
    let tag = obj
        .get("tag_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())?;
    let html_url = obj
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(RELEASES_PAGE_URL);
    let body = obj
        .get("body")
        .and_then(Value::as_str)
        .and_then(|raw| truncate_release_notes(raw, MAX_RELEASE_NOTES_BYTES));
    let published_at = parse_trimmed_non_empty(obj.get("published_at"));
    Some(ReleaseInfo {
        tag: tag.to_string(),
        html_url: html_url.to_string(),
        assets: extract_assets(obj.get("assets")),
        body,
        published_at,
    })
}

/// Extract `(tag, html_url)` from a GitHub Releases API JSON payload.
pub fn extract_release(data: &Value) -> Option<(String, String)> {
    extract_release_info(data).map(|info| (info.tag, info.html_url))
}

/// Select the release asset matching `os` (`windows` | `macos`) and `arch` (`x86_64` | `aarch64`).
pub fn select_asset<'a>(assets: &'a [Asset], os: &str, arch: &str) -> Option<&'a Asset> {
    match os {
        "windows" | "win32" => assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(".exe")),
        "macos" | "darwin" => {
            let suffix = if arch == "x86_64" {
                "-intel.dmg"
            } else if arch == "aarch64" || arch == "arm64" {
                "-apple-silicon.dmg"
            } else {
                return None;
            };
            assets
                .iter()
                .find(|a| a.name.to_ascii_lowercase().ends_with(suffix))
        }
        _ => None,
    }
}

/// Query GitHub Releases for the latest release metadata (`None` on any error; never panics).
pub async fn fetch_release_info(client_override_url: Option<&str>) -> Option<ReleaseInfo> {
    let url = client_override_url.unwrap_or(LATEST_RELEASE_URL);
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    let ua = HeaderProfile::native_user_agent();
    if let Ok(ua_val) = HeaderValue::from_str(&ua) {
        headers.insert(USER_AGENT, ua_val);
    }

    let mut builder = Client::builder()
        .default_headers(headers)
        .timeout(Duration::from_secs(5));
    if crate::http::is_loopback_base_url(url) {
        builder = builder.no_proxy();
    }
    let client = builder.build().ok()?;
    let resp = client.get(url).send().await.ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    extract_release_info(&body)
}

/// Directory storing downloaded installer packages (`data_dir()/updates`).
pub fn updates_dir(settings: &AppSettings) -> Result<PathBuf, NexaError> {
    let dir = settings.data_dir()?.join("updates");
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Remove every regular file in `data_dir()/updates` except `keep` (best effort).
pub fn clear_updates_dir(settings: &AppSettings, keep: Option<&Path>) {
    let Ok(dir) = updates_dir(settings) else {
        return;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && keep != Some(p.as_path()) {
            let _ = fs::remove_file(&p);
        }
    }
}

fn is_allowed_github_https(url: &Url) -> bool {
    url.scheme().eq_ignore_ascii_case("https")
        && url
            .host_str()
            .is_some_and(|h| ALLOWED_HOSTS.contains(&h.to_ascii_lowercase().as_str()))
}

fn is_loopback_http(url: &Url) -> bool {
    url.scheme().eq_ignore_ascii_case("http")
        && matches!(
            url.host_str(),
            Some("127.0.0.1") | Some("localhost") | Some("::1") | Some("[::1]")
        )
}

fn is_safe_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['/', '\\'])
        && Path::new(name).file_name() == Some(OsStr::new(name))
        && name != "."
        && name != ".."
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Stream `asset` into `dest_dir` (or `data_dir()/updates`), verify exact byte count and SHA-256
/// digest, and atomically move into place. Fail-closed on missing digest, disallowed URLs,
/// disallowed redirect hosts, size mismatch, or checksum mismatch.
pub async fn download_asset<F>(
    asset: &Asset,
    settings: &AppSettings,
    dest_dir: Option<&Path>,
    mut on_progress: F,
    cancel: CancellationToken,
) -> Result<PathBuf, UpdateDownloadError>
where
    F: FnMut(u64, u64),
{
    let expected_sha = asset
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(UpdateDownloadError::MissingDigest)?
        .to_ascii_lowercase();

    if !is_safe_filename(&asset.name) {
        return Err(UpdateDownloadError::DisallowedUrl(format!(
            "unsafe asset filename: {}",
            asset.name
        )));
    }

    let parsed_url = Url::parse(&asset.url)
        .map_err(|_| UpdateDownloadError::DisallowedUrl(asset.url.clone()))?;
    let initial_loopback = is_loopback_http(&parsed_url);
    if !is_allowed_github_https(&parsed_url) && !initial_loopback {
        return Err(UpdateDownloadError::DisallowedUrl(asset.url.clone()));
    }

    if asset.size == 0 || asset.size > MAX_UPDATE_BYTES {
        return Err(UpdateDownloadError::SizeMismatch {
            expected: asset.size,
            actual: 0,
        });
    }

    let dest = match dest_dir {
        Some(d) => {
            fs::create_dir_all(d)?;
            d.to_path_buf()
        }
        None => updates_dir(settings)
            .map_err(|e| UpdateDownloadError::Io(std::io::Error::other(e.to_string())))?,
    };
    let final_path = dest.join(&asset.name);
    let tmp_path = dest.join(format!("{}.part", asset.name));

    let redirect_policy = redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() > MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        let target = attempt.url();
        let ok = is_allowed_github_https(target) || (initial_loopback && is_loopback_http(target));
        if ok { attempt.follow() } else { attempt.stop() }
    });

    let mut builder = Client::builder()
        .redirect(redirect_policy)
        .connect_timeout(Duration::from_secs_f64(
            settings.default_http.connect_timeout.max(1.0),
        ))
        .read_timeout(Duration::from_secs_f64(
            settings.default_http.read_timeout.max(30.0),
        ));
    if initial_loopback {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|e| UpdateDownloadError::Http(e.to_string()))?;

    let ua = HeaderProfile::native_user_agent();
    let mut resp = client
        .get(parsed_url)
        .header(USER_AGENT, ua)
        .send()
        .await
        .map_err(|e| {
            if e.is_redirect() {
                UpdateDownloadError::TooManyRedirects
            } else {
                UpdateDownloadError::Http(e.to_string())
            }
        })?;

    if resp.status().is_redirection() {
        let loc = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("<missing>")
            .to_string();
        return Err(UpdateDownloadError::DisallowedRedirect(loc));
    }
    if !resp.status().is_success() {
        return Err(UpdateDownloadError::Http(format!(
            "HTTP {}",
            resp.status().as_u16()
        )));
    }

    let stream_res: Result<(u64, String), UpdateDownloadError> = async {
        let mut out_file = File::create(&tmp_path)?;
        let mut hasher = Sha256::new();
        let mut done: u64 = 0;

        loop {
            if cancel.is_cancelled() {
                return Err(UpdateDownloadError::Cancelled);
            }
            let next_chunk = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err(UpdateDownloadError::Cancelled),
                res = resp.chunk() => res.map_err(|e| UpdateDownloadError::Http(e.to_string()))?,
            };
            let Some(chunk) = next_chunk else {
                break;
            };
            if cancel.is_cancelled() {
                return Err(UpdateDownloadError::Cancelled);
            }
            let next_done = done.saturating_add(chunk.len() as u64);
            if next_done > asset.size {
                return Err(UpdateDownloadError::SizeMismatch {
                    expected: asset.size,
                    actual: next_done,
                });
            }
            out_file.write_all(&chunk)?;
            hasher.update(&chunk);
            done = next_done;
            on_progress(done, asset.size);
        }

        out_file.flush()?;
        out_file.sync_all()?;
        let actual_sha = encode_hex_lower(&hasher.finalize());
        Ok((done, actual_sha))
    }
    .await;

    let (actual_size, actual_sha) = match stream_res {
        Ok(pair) => pair,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    if actual_size != asset.size {
        let _ = fs::remove_file(&tmp_path);
        return Err(UpdateDownloadError::SizeMismatch {
            expected: asset.size,
            actual: actual_size,
        });
    }
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&tmp_path);
        return Err(UpdateDownloadError::ChecksumMismatch);
    }

    fs::rename(&tmp_path, &final_path)?;
    if dest_dir.is_none() {
        clear_updates_dir(settings, Some(&final_path));
    }
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_release_info_handles_optional_body_and_published_at() {
        let minimal = json!({
            "tag_name": "v2.1.0",
            "assets": []
        });
        let info = extract_release_info(&minimal).expect("minimal release parses");
        assert_eq!(info.tag, "v2.1.0");
        assert_eq!(info.html_url, RELEASES_PAGE_URL);
        assert_eq!(info.body, None);
        assert_eq!(info.published_at, None);

        let blank_fields = json!({
            "tag_name": "v2.1.0",
            "body": "   \n\t  ",
            "published_at": "   ",
            "assets": []
        });
        let info_blank = extract_release_info(&blank_fields).expect("blank optional fields parse");
        assert_eq!(info_blank.body, None);
        assert_eq!(info_blank.published_at, None);

        let full = json!({
            "tag_name": "v2.1.1",
            "html_url": "https://github.com/haikbvn/hssk-tools/releases/tag/v2.1.1",
            "body": "  - Improved updater\n- Bug fixes  ",
            "published_at": " 2026-12-07T08:00:00Z ",
            "assets": []
        });
        let info_full = extract_release_info(&full).expect("full release parses");
        assert_eq!(
            info_full.body.as_deref(),
            Some("- Improved updater\n- Bug fixes")
        );
        assert_eq!(
            info_full.published_at.as_deref(),
            Some("2026-12-07T08:00:00Z")
        );
    }

    #[test]
    fn truncate_release_notes_respects_utf8_char_boundary() {
        // 'ệ' is 3 bytes in UTF-8; 2000 repetitions = 6000 bytes (> 4096).
        let long_vi = "ệ".repeat(2000);
        let truncated = truncate_release_notes(&long_vi, MAX_RELEASE_NOTES_BYTES)
            .expect("truncated notes present");
        assert!(truncated.ends_with('…'));
        let without_ellipsis = truncated.strip_suffix('…').unwrap();
        assert!(without_ellipsis.len() <= MAX_RELEASE_NOTES_BYTES);
        assert_eq!(without_ellipsis.len() % 3, 0);
        assert_eq!(without_ellipsis.len(), (MAX_RELEASE_NOTES_BYTES / 3) * 3);
    }
}
