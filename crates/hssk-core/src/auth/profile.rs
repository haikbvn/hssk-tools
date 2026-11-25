use std::fs;
use std::io;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use reqwest::header::HeaderMap;
use reqwest::{Client, redirect};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::config::{Settings, write_atomic};
use crate::errors::AuthError;

static FACILITY_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"_(\d+)_").expect("valid facility id regex"));

fn deserialize_null_or_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// Non-secret authenticated facility profile cached alongside the token.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileData {
    #[serde(default, deserialize_with = "deserialize_null_or_string")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_null_or_string")]
    pub username: String,
    #[serde(default)]
    pub healthfacilities_id: Option<String>,
    pub captured_at: f64,
}

impl ProfileData {
    /// Human-readable label for display in CLI/GUI headers.
    pub fn identity_label(&self) -> String {
        let name = self.display_name.trim();
        let fid = self.healthfacilities_id.as_deref().unwrap_or("").trim();
        match (name.is_empty(), fid.is_empty()) {
            (false, false) => format!("{name} (CSYT {fid})"),
            (false, true) => name.to_string(),
            (true, false) => format!("CSYT {fid}"),
            (true, true) => self.username.clone(),
        }
    }
}

/// Extract numeric facility ID from an HSSK username (`<prefix>_<facility_id>_<suffix>`).
pub fn extract_facility_id(username: &str) -> Option<String> {
    FACILITY_ID_RE
        .captures(username)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

/// Parse profile fields from `GET /api/v1/resource/sys-users/?isLogin=true` JSON response.
pub fn parse_profile(payload: &Value) -> Option<ProfileData> {
    let data = payload
        .get("data")
        .and_then(Value::as_object)
        .or_else(|| payload.as_object())?;
    let display_name = data
        .get("fullname")
        .or_else(|| data.get("fullName"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let username = data
        .get("username")
        .or_else(|| data.get("userName"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    if display_name.is_empty() && username.is_empty() {
        return None;
    }

    let healthfacilities_id = extract_facility_id(&username);
    let captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    Some(ProfileData {
        display_name,
        username,
        healthfacilities_id,
        captured_at,
    })
}

/// Fetch the currently authenticated user profile from the HSSK API.
pub async fn fetch_profile(
    settings: &Settings,
    token: &str,
    headers: HeaderMap,
    client_override: Option<&Client>,
) -> Result<Option<ProfileData>, AuthError> {
    let base = settings.base_url.trim_end_matches('/');
    let url = format!("{base}/api/v1/resource/sys-users/?isLogin=true");

    let owned_client;
    let client = match client_override {
        Some(c) => c,
        None => {
            owned_client = Client::builder()
                .redirect(redirect::Policy::none())
                .connect_timeout(Duration::from_secs_f64(settings.connect_timeout.max(1.0)))
                .timeout(Duration::from_secs(10))
                .build()
                .map_err(|e| AuthError::Network {
                    detail: e.to_string(),
                })?;
            &owned_client
        }
    };

    let resp = client
        .get(&url)
        .headers(headers)
        .bearer_auth(token)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                AuthError::Timeout
            } else {
                AuthError::Network {
                    detail: err.to_string(),
                }
            }
        })?;

    let status = resp.status();
    if status.is_redirection() {
        return Err(AuthError::UnexpectedRedirect {
            status: status.as_u16(),
        });
    }
    if !status.is_success() {
        return Err(AuthError::Network {
            detail: format!("HTTP {} loading user profile", status.as_u16()),
        });
    }

    let body: Value = resp
        .json()
        .await
        .map_err(|err| AuthError::MalformedResponse {
            detail: err.to_string(),
        })?;
    Ok(parse_profile(&body))
}

/// Save non-secret profile metadata to `secrets_dir()/profile.json` (`0o600` on Unix).
pub fn save_profile(settings: &Settings, profile: &ProfileData) -> io::Result<()> {
    let path = settings
        .profile_file()
        .map_err(|e| io::Error::other(e.to_string()))?;
    let bytes = serde_json::to_vec_pretty(profile).map_err(io::Error::other)?;
    write_atomic(&path, &bytes, true)
}

/// Load cached facility profile from `secrets_dir()/profile.json`, if valid.
pub fn load_profile(settings: &Settings) -> Option<ProfileData> {
    let path = settings.profile_file().ok()?;
    let raw = fs::read_to_string(&path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Delete any cached `profile.json` (used on logout and before account switch).
pub fn clear_profile(settings: &Settings) -> io::Result<()> {
    let path = settings
        .profile_file()
        .map_err(|e| io::Error::other(e.to_string()))?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}
