use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{Settings, write_atomic};
use crate::errors::HsskError;
pub use crate::events::Language;

pub const RECENT_FILES_LIMIT: usize = 5;
pub const DEFAULT_MODULE_ID: &str = "medical-history";

fn default_module_id() -> String {
    DEFAULT_MODULE_ID.to_string()
}

/// Pipeline execution mode persisted in UI settings.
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

/// Non-secret user interface settings saved to `config_dir()/ui-settings.json` (v2 schema).
/// Never stores passwords, OTPs, tokens, or license secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub language: Language,
    pub last_username: Option<String>,
    pub terms_accepted: bool,
    #[serde(default = "default_module_id")]
    pub last_module_id: String,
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
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: Language::Vi,
            last_username: None,
            terms_accepted: false,
            last_module_id: default_module_id(),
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
        }
    }
}

impl UiSettings {
    /// Load UI settings from `config_dir()/ui-settings.json`.
    /// Malformed `ui-settings.json` is preserved as `ui-settings.corrupt.json` rather than overwritten.
    pub fn load(settings: &Settings) -> Result<Self, HsskError> {
        let path = settings.ui_settings_file()?;
        if !path.exists() {
            return Ok(Self::default());
        }

        match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Self>(&raw) {
                Ok(mut parsed) => {
                    parsed.recent_files.truncate(RECENT_FILES_LIMIT);
                    if parsed.last_module_id.trim().is_empty() {
                        parsed.last_module_id = default_module_id();
                    }
                    Ok(parsed)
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
                    Ok(Self::default())
                }
            },
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    path = %path.display(),
                    "failed to read ui-settings.json; falling back to defaults without overwriting"
                );
                Ok(Self::default())
            }
        }
    }

    /// Persist UI settings atomically (`0o600` on Unix) without writing any secret fields.
    pub fn save(&self, settings: &Settings) -> Result<(), HsskError> {
        let path = settings.ui_settings_file()?;
        let mut to_save = self.clone();
        to_save.recent_files.truncate(RECENT_FILES_LIMIT);
        if to_save.last_module_id.trim().is_empty() {
            to_save.last_module_id = default_module_id();
        }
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
