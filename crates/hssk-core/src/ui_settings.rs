use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{Settings, write_atomic};
use crate::errors::HsskError;

pub const RECENT_FILES_LIMIT: usize = 5;

/// Supported UI languages (Vietnamese primary default, English toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    Vi,
    En,
}

impl Language {
    pub fn toggled(self) -> Self {
        match self {
            Self::Vi => Self::En,
            Self::En => Self::Vi,
        }
    }

    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "en" => Self::En,
            _ => Self::Vi,
        }
    }
}

/// Persisted main window geometry (logical coordinates/pixels).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowGeometry {
    pub width: f32,
    pub height: f32,
    pub x: Option<f32>,
    pub y: Option<f32>,
}

impl Default for WindowGeometry {
    fn default() -> Self {
        Self {
            width: 1160.0,
            height: 760.0,
            x: None,
            y: None,
        }
    }
}

/// Non-secret user interface settings saved to `config_dir()/ui-settings.json`.
/// Never stores passwords, OTPs, tokens, or Polar license data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub language: Language,
    pub last_username: Option<String>,
    pub terms_accepted: bool,
    pub delay: f64,
    pub limit: u32,
    pub dry_run: bool,
    pub check_updates: bool,
    pub auto_purge: bool,
    pub recent_files: Vec<String>,
    pub window: WindowGeometry,
    pub splitter_ratio: f32,
    pub migrated_from_qsettings: bool,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: Language::Vi,
            last_username: None,
            terms_accepted: false,
            delay: 1.0,
            limit: 0,
            dry_run: true,
            check_updates: true,
            auto_purge: false,
            recent_files: Vec::new(),
            window: WindowGeometry::default(),
            splitter_ratio: 0.38,
            migrated_from_qsettings: false,
        }
    }
}

impl UiSettings {
    /// Load UI settings from `config_dir()/ui-settings.json`.
    /// When the file does not exist yet, attempts one-time migration from legacy PySide6 QSettings.
    pub fn load(settings: &Settings) -> Result<Self, HsskError> {
        let path = settings.ui_settings_file()?;
        if path.exists() {
            match fs::read_to_string(&path) {
                Ok(raw) => match serde_json::from_str::<Self>(&raw) {
                    Ok(mut parsed) => {
                        parsed.recent_files.truncate(RECENT_FILES_LIMIT);
                        return Ok(parsed);
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            path = %path.display(),
                            "failed to parse ui-settings.json; falling back to defaults"
                        );
                    }
                },
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        path = %path.display(),
                        "failed to read ui-settings.json; falling back to defaults"
                    );
                }
            }
        }

        let mut migrated = Self::default();
        migrate_from_legacy_qsettings(&mut migrated);
        migrated.migrated_from_qsettings = true;
        Ok(migrated)
    }

    /// Persist UI settings atomically (`0o600` on Unix) without writing any secret fields.
    pub fn save(&self, settings: &Settings) -> Result<(), HsskError> {
        let path = settings.ui_settings_file()?;
        let mut to_save = self.clone();
        to_save.recent_files.truncate(RECENT_FILES_LIMIT);
        let bytes = serde_json::to_vec_pretty(&to_save)?;
        write_atomic(&path, &bytes, true)?;
        Ok(())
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

#[cfg(target_os = "macos")]
fn migrate_from_legacy_qsettings(out: &mut UiSettings) {
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let plist_path = home.join("Library/Preferences/com.hssk-tools.HSSK Tools.plist");
    if !plist_path.exists() {
        return;
    }
    let Ok(val) = plist::Value::from_file(&plist_path) else {
        return;
    };
    let Some(dict) = val.as_dictionary() else {
        return;
    };

    if let Some(lang) = dict.get("language").and_then(|v| v.as_string()) {
        out.language = Language::from_raw(lang);
    }
    if let Some(v) = dict.get("legal.accepted").and_then(plist_bool) {
        out.terms_accepted = v;
    }
    if let Some(v) = dict.get("delay").and_then(plist_f64) {
        out.delay = v.max(0.0);
    }
    if let Some(v) = dict.get("limit").and_then(plist_u32) {
        out.limit = v;
    }
    if let Some(v) = dict.get("dry_run").and_then(plist_bool) {
        out.dry_run = v;
    }
    if let Some(v) = dict.get("check_updates").and_then(plist_bool) {
        out.check_updates = v;
    }
    if let Some(v) = dict.get("auto_purge").and_then(plist_bool) {
        out.auto_purge = v;
    }
    if let Some(arr) = dict.get("recent_files").and_then(|v| v.as_array()) {
        for item in arr.iter().take(RECENT_FILES_LIMIT) {
            if let Some(s) = item.as_string()
                && !s.trim().is_empty()
            {
                out.recent_files.push(s.to_string());
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn plist_bool(v: &plist::Value) -> Option<bool> {
    if let Some(b) = v.as_boolean() {
        return Some(b);
    }
    v.as_string()
        .map(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
}

#[cfg(target_os = "macos")]
fn plist_f64(v: &plist::Value) -> Option<f64> {
    v.as_real()
        .or_else(|| v.as_signed_integer().map(|i| i as f64))
        .or_else(|| v.as_string().and_then(|s| s.parse::<f64>().ok()))
}

#[cfg(target_os = "macos")]
fn plist_u32(v: &plist::Value) -> Option<u32> {
    v.as_unsigned_integer()
        .and_then(|u| u32::try_from(u).ok())
        .or_else(|| v.as_signed_integer().and_then(|i| u32::try_from(i).ok()))
        .or_else(|| v.as_string().and_then(|s| s.parse::<u32>().ok()))
}

#[cfg(target_os = "windows")]
fn migrate_from_legacy_qsettings(out: &mut UiSettings) {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(key) = hkcu.open_subkey("Software\\hssk-tools\\HSSK Tools") else {
        return;
    };
    if let Ok(lang) = key.get_value::<String, _>("language") {
        out.language = Language::from_raw(&lang);
    }
    if let Ok(raw) = key.get_value::<String, _>("legal.accepted") {
        out.terms_accepted = matches!(raw.trim().to_ascii_lowercase().as_str(), "true" | "1");
    } else if let Ok(v) = key.get_value::<u32, _>("legal.accepted") {
        out.terms_accepted = v != 0;
    }
    if let Ok(raw) = key.get_value::<String, _>("delay")
        && let Ok(v) = raw.parse::<f64>()
    {
        out.delay = v.max(0.0);
    }
    if let Ok(v) = key.get_value::<u32, _>("limit") {
        out.limit = v;
    }
    if let Ok(raw) = key.get_value::<String, _>("dry_run") {
        out.dry_run = matches!(raw.trim().to_ascii_lowercase().as_str(), "true" | "1");
    }
    if let Ok(raw) = key.get_value::<String, _>("check_updates") {
        out.check_updates = matches!(raw.trim().to_ascii_lowercase().as_str(), "true" | "1");
    }
    if let Ok(raw) = key.get_value::<String, _>("auto_purge") {
        out.auto_purge = matches!(raw.trim().to_ascii_lowercase().as_str(), "true" | "1");
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn migrate_from_legacy_qsettings(_out: &mut UiSettings) {}
