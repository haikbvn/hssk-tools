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

/// Pipeline execution mode persisted in UI settings (matching `src/hssk_gui/settings.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RunMode {
    #[default]
    Create,
    Update,
    Delete,
}

impl RunMode {
    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "create" => Some(Self::Create),
            "update" => Some(Self::Update),
            "delete" => Some(Self::Delete),
            _ => None,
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
    pub mode: RunMode,
    pub last_file: Option<String>,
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
            mode: RunMode::Create,
            last_file: None,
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
    /// Malformed `ui-settings.json` is preserved as `ui-settings.corrupt.json` rather than overwritten.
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
                        let backup = path.with_extension("corrupt.json");
                        tracing::warn!(
                            error = %err,
                            path = %path.display(),
                            backup = %backup.display(),
                            "failed to parse ui-settings.json; backing up corrupt file and falling back to defaults"
                        );
                        if let Err(rename_err) = fs::rename(&path, &backup) {
                            tracing::warn!(
                                error = %rename_err,
                                path = %path.display(),
                                "failed to rename corrupt ui-settings.json"
                            );
                        }
                        return Ok(Self::default());
                    }
                },
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        path = %path.display(),
                        "failed to read ui-settings.json; falling back to defaults without overwriting"
                    );
                    return Ok(Self::default());
                }
            }
        }

        let mut migrated = Self::default();
        if migrate_from_legacy_qsettings(&mut migrated) {
            migrated.migrated_from_qsettings = true;
        }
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

/// Platform-agnostic legacy QSettings value representation for shared migration logic and testing.
#[derive(Debug, Clone, PartialEq)]
pub enum LegacyVal {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    StringArray(Vec<String>),
}

impl LegacyVal {
    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Int(i) => Some(*i != 0),
            Self::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Some(true),
                "false" | "0" | "no" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) => Some(*f),
            Self::Int(i) => Some(*i as f64),
            Self::String(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Int(i) => u32::try_from(*i).ok(),
            Self::String(s) => s.trim().parse::<u32>().ok(),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Tracks precedence between primary QSettings keys and deprecated fallbacks across unordered dicts.
#[derive(Debug, Default)]
pub struct LegacyMigrationState {
    terms_explicit: bool,
    mode_explicit: bool,
}

/// Apply one legacy QSettings key/value pair into [`UiSettings`].
/// Shared by macOS plist migration, Windows registry migration, and contract tests.
pub fn apply_legacy_kv(
    out: &mut UiSettings,
    state: &mut LegacyMigrationState,
    key: &str,
    val: &LegacyVal,
) {
    match key {
        "language" => {
            if let Some(s) = val.as_str() {
                out.language = Language::from_raw(s);
            }
        }
        "terms_accepted" => {
            if let Some(b) = val.as_bool() {
                out.terms_accepted = b;
                state.terms_explicit = true;
            }
        }
        "legal.accepted" => {
            if !state.terms_explicit
                && let Some(b) = val.as_bool()
            {
                out.terms_accepted = b;
            }
        }
        "delay" => {
            if let Some(v) = val.as_f64()
                && v.is_finite()
            {
                out.delay = v.clamp(0.0, 60.0);
            }
        }
        "limit" => {
            if let Some(v) = val.as_u32() {
                out.limit = v;
            }
        }
        "dry_run" => {
            if let Some(b) = val.as_bool() {
                out.dry_run = b;
            }
        }
        "check_updates" => {
            if let Some(b) = val.as_bool() {
                out.check_updates = b;
            }
        }
        "auto_purge" => {
            if let Some(b) = val.as_bool() {
                out.auto_purge = b;
            }
        }
        "mode" => {
            if let Some(s) = val.as_str()
                && let Some(m) = RunMode::from_raw(s)
            {
                out.mode = m;
                state.mode_explicit = true;
            }
        }
        "update_mode" => {
            if !state.mode_explicit
                && let Some(b) = val.as_bool()
            {
                out.mode = if b { RunMode::Update } else { RunMode::Create };
            }
        }
        "last_file" => {
            if let Some(s) = val.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    out.last_file = Some(trimmed.to_string());
                }
            }
        }
        "recent_files" => {
            let items: Vec<String> = match val {
                LegacyVal::String(raw) => {
                    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
                }
                LegacyVal::StringArray(arr) => arr.clone(),
                _ => Vec::new(),
            };
            let mut deduped = Vec::new();
            for item in items {
                let trimmed = item.trim();
                if !trimmed.is_empty() && !deduped.iter().any(|existing| existing == trimmed) {
                    deduped.push(trimmed.to_string());
                    if deduped.len() >= RECENT_FILES_LIMIT {
                        break;
                    }
                }
            }
            if !deduped.is_empty() {
                out.recent_files = deduped;
            }
        }
        _ => {}
    }
}

#[cfg(target_os = "macos")]
fn migrate_from_legacy_qsettings(out: &mut UiSettings) -> bool {
    let Some(home) = dirs::home_dir() else {
        return false;
    };
    let primary = home.join("Library/Preferences/com.hssk-tools.hssk-gui.plist");
    let fallback = home.join("Library/Preferences/com.hssk-tools.HSSK Tools.plist");
    let plist_path = if primary.exists() {
        primary
    } else if fallback.exists() {
        fallback
    } else {
        return false;
    };

    let Ok(val) = plist::Value::from_file(&plist_path) else {
        return false;
    };
    let Some(dict) = val.as_dictionary() else {
        return false;
    };

    let mut state = LegacyMigrationState::default();
    for (key, raw_val) in dict {
        if let Some(legacy_val) = plist_to_legacy_val(raw_val) {
            apply_legacy_kv(out, &mut state, key, &legacy_val);
        }
    }
    true
}

#[cfg(target_os = "macos")]
fn plist_to_legacy_val(v: &plist::Value) -> Option<LegacyVal> {
    if let Some(b) = v.as_boolean() {
        return Some(LegacyVal::Bool(b));
    }
    if let Some(i) = v.as_signed_integer() {
        return Some(LegacyVal::Int(i));
    }
    if let Some(u) = v.as_unsigned_integer() {
        return i64::try_from(u).ok().map(LegacyVal::Int);
    }
    if let Some(f) = v.as_real() {
        return Some(LegacyVal::Float(f));
    }
    if let Some(s) = v.as_string() {
        return Some(LegacyVal::String(s.to_string()));
    }
    if let Some(arr) = v.as_array() {
        let strings: Vec<String> = arr
            .iter()
            .filter_map(|item| item.as_string().map(ToOwned::to_owned))
            .collect();
        return Some(LegacyVal::StringArray(strings));
    }
    None
}

#[cfg(target_os = "windows")]
fn migrate_from_legacy_qsettings(out: &mut UiSettings) -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = match hkcu.open_subkey("Software\\hssk-tools\\hssk-gui") {
        Ok(k) => k,
        Err(_) => match hkcu.open_subkey("Software\\hssk-tools\\HSSK Tools") {
            Ok(k) => k,
            Err(_) => return false,
        },
    };

    let mut state = LegacyMigrationState::default();
    for name in [
        "language",
        "terms_accepted",
        "legal.accepted",
        "delay",
        "limit",
        "dry_run",
        "check_updates",
        "auto_purge",
        "mode",
        "update_mode",
        "last_file",
        "recent_files",
    ] {
        if let Ok(s) = key.get_value::<String, _>(name) {
            apply_legacy_kv(out, &mut state, name, &LegacyVal::String(s));
        } else if let Ok(v) = key.get_value::<u32, _>(name) {
            apply_legacy_kv(out, &mut state, name, &LegacyVal::Int(i64::from(v)));
        } else if let Ok(arr) = key.get_value::<Vec<String>, _>(name) {
            apply_legacy_kv(out, &mut state, name, &LegacyVal::StringArray(arr));
        }
    }
    true
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn migrate_from_legacy_qsettings(_out: &mut UiSettings) -> bool {
    false
}
