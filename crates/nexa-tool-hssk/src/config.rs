//! HSSK portal configuration (`NEXA_HSSK_*` env vars) and tool-scoped UI settings.

use std::env;
use std::path::Path;

use serde::{Deserialize, Serialize};

use nexa_platform::config::AppSettings;
use nexa_platform::http::{HeaderProfile, HttpThrottleConfig};
use nexa_platform::ui_settings::RunMode;

pub const HSSK_PROVIDER_ID: &str = "hssk";
pub const DEFAULT_BASE_URL: &str = "https://api.hososuckhoe.com.vn";
pub const DEFAULT_LOGIN_URL: &str = "https://hososuckhoe.com.vn";
pub const DEFAULT_TOKEN_EXP_SKEW: i64 = 120;
pub const DEFAULT_MODULE_ID: &str = "health-checkup";
pub const RECENT_FILES_LIMIT: usize = 5;

fn default_module_id() -> String {
    DEFAULT_MODULE_ID.to_string()
}

fn env_non_empty(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn env_parse<T: std::str::FromStr>(key: &str) -> Option<T> {
    env_non_empty(key)?.parse::<T>().ok()
}

/// Runtime endpoint, header-profile, and HTTP throttling configuration for `hososuckhoe.com.vn`.
#[derive(Debug, Clone, PartialEq)]
pub struct HsskConfig {
    pub base_url: String,
    pub login_url: String,
    pub token_exp_skew: i64,
    pub auth_header_profile: HeaderProfile,
    pub http: HttpThrottleConfig,
}

impl Default for HsskConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.to_string(),
            login_url: DEFAULT_LOGIN_URL.to_string(),
            token_exp_skew: DEFAULT_TOKEN_EXP_SKEW,
            auth_header_profile: HeaderProfile::Native,
            http: HttpThrottleConfig::default(),
        }
    }
}

impl HsskConfig {
    /// Load HSSK configuration from `NEXA_HSSK_*` environment variables, inheriting HTTP
    /// throttling defaults from `app_settings.default_http`.
    pub fn from_env(app_settings: &AppSettings) -> Self {
        let mut cfg = Self {
            http: HttpThrottleConfig::from_env_with_prefix("NEXA_HSSK", &app_settings.default_http),
            ..Self::default()
        };

        if let Some(v) = env_non_empty("NEXA_HSSK_BASE_URL") {
            cfg.base_url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = env_non_empty("NEXA_HSSK_LOGIN_URL") {
            cfg.login_url = v.trim_end_matches('/').to_string();
        }
        if let Some(v) = env_parse::<i64>("NEXA_HSSK_TOKEN_EXP_SKEW") {
            cfg.token_exp_skew = v;
        }
        if let Some(v) = env_non_empty("NEXA_HSSK_AUTH_HEADER_PROFILE") {
            cfg.auth_header_profile = HeaderProfile::from_env_str(&v);
        }

        cfg
    }
}

/// Non-secret HSSK workspace UI settings persisted under `UiSettings.tool_settings["hssk"]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HsskUiSettings {
    pub last_username: Option<String>,
    #[serde(default = "default_module_id")]
    pub last_module_id: String,
    pub mode: RunMode,
    pub last_file: Option<String>,
    pub recent_files: Vec<String>,
    pub splitter_ratio: f32,
    #[serde(default)]
    pub results_split_view: bool,
}

impl Default for HsskUiSettings {
    fn default() -> Self {
        Self {
            last_username: None,
            last_module_id: default_module_id(),
            mode: RunMode::Create,
            last_file: None,
            recent_files: Vec::new(),
            splitter_ratio: 0.38,
            results_split_view: false,
        }
    }
}

impl HsskUiSettings {
    /// Normalize bounds (cap recent files, ensure non-empty `last_module_id`).
    pub fn normalized(mut self) -> Self {
        self.recent_files.truncate(RECENT_FILES_LIMIT);
        if self.last_module_id.trim().is_empty() {
            self.last_module_id = default_module_id();
        }
        self
    }

    /// Record a recently opened workbook path at the front (deduped, capped at 5).
    pub fn push_recent_file(&mut self, path: impl AsRef<Path>) {
        let s = path.as_ref().to_string_lossy().into_owned();
        if s.trim().is_empty() {
            return;
        }
        self.recent_files.retain(|existing| existing != &s);
        self.recent_files.insert(0, s);
        self.recent_files.truncate(RECENT_FILES_LIMIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_platform::ui_settings::UiSettings;

    #[test]
    fn hssk_ui_settings_round_trips_inside_ui_settings_tool_settings() {
        let mut ui = UiSettings::default();
        let mut hssk = HsskUiSettings {
            last_username: Some("tyt_27084_admin".to_string()),
            mode: RunMode::Delete,
            splitter_ratio: 0.45,
            results_split_view: true,
            ..HsskUiSettings::default()
        };
        for i in 0..7 {
            hssk.push_recent_file(format!("/tmp/file_{i}.xlsx"));
        }
        assert_eq!(hssk.recent_files.len(), RECENT_FILES_LIMIT);
        assert_eq!(hssk.recent_files[0], "/tmp/file_6.xlsx");

        ui.set_tool_settings(HSSK_PROVIDER_ID, &hssk).unwrap();
        let restored: HsskUiSettings = ui.get_tool_settings(HSSK_PROVIDER_ID);
        assert_eq!(restored, hssk);
    }
}
