use std::fs;
use std::io;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use reqwest::Client;
use reqwest::header::HeaderMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::config::{Settings, write_atomic};
use crate::errors::AuthError;
use crate::http::build_http_client;

static FACILITY_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"_(\d+)_").expect("valid facility id regex"));

fn deserialize_null_or_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

/// Non-secret authenticated facility profile cached alongside the token.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProfileData {
    #[serde(default, deserialize_with = "deserialize_null_or_string")]
    pub display_name: String,
    #[serde(default, deserialize_with = "deserialize_null_or_string")]
    pub username: String,
    #[serde(default)]
    pub healthfacilities_id: Option<String>,
    #[serde(default)]
    pub role_type: Option<String>,
    #[serde(default)]
    pub doctor_id: Option<String>,
    #[serde(default)]
    pub province_id: Option<String>,
    #[serde(default)]
    pub district_id: Option<String>,
    #[serde(default)]
    pub ward_id: Option<String>,
    #[serde(default)]
    pub village_id: Option<String>,
    #[serde(default)]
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

    /// Format the `PER_DATA` header value (`"{p}-{d}-{w}-{v}"`) when at least one
    /// administrative unit ID is present, substituting `"0"` for missing slots.
    pub fn per_data_header(&self) -> Option<String> {
        fn norm(opt: &Option<String>) -> Option<&str> {
            opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
        }
        let p = norm(&self.province_id);
        let d = norm(&self.district_id);
        let w = norm(&self.ward_id);
        let v = norm(&self.village_id);
        if p.is_none() && d.is_none() && w.is_none() && v.is_none() {
            return None;
        }
        Some(format!(
            "{}-{}-{}-{}",
            p.unwrap_or("0"),
            d.unwrap_or("0"),
            w.unwrap_or("0"),
            v.unwrap_or("0"),
        ))
    }
}

fn json_non_empty_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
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

    let field = |key: &str| data.get(key).and_then(json_non_empty_string);
    let healthfacilities_id = field("healthfacilitiesId")
        .filter(|s| s != "0")
        .or_else(|| extract_facility_id(&username));
    let role_type = field("roleType");
    let doctor_id = field("doctorId");
    let province_id = field("provinceId");
    let district_id = field("districtId");
    let ward_id = field("wardId");
    let village_id = field("villageId");
    let captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);

    Some(ProfileData {
        display_name,
        username,
        healthfacilities_id,
        role_type,
        doctor_id,
        province_id,
        district_id,
        ward_id,
        village_id,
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
            owned_client = build_http_client(None, settings.connect_timeout.max(1.0), 10.0)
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
