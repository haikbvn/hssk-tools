use std::collections::BTreeMap;
use std::fs;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{AppSettings, write_atomic};
use crate::errors::NexaError;
pub use crate::events::Language;

pub const DEFAULT_UI_ZOOM: f32 = 1.0;
pub const MIN_UI_ZOOM: f32 = 0.85;
pub const MAX_UI_ZOOM: f32 = 1.35;
pub const UI_ZOOM_STEPS: &[f32] = &[0.85, 0.90, 1.00, 1.10, 1.25, 1.35];

fn default_ui_zoom() -> f32 {
    DEFAULT_UI_ZOOM
}

/// Clamp `val` into [`MIN_UI_ZOOM`, `MAX_UI_ZOOM`], falling back to [`DEFAULT_UI_ZOOM`] for non-finite inputs.
pub fn clamp_ui_zoom(val: f32) -> f32 {
    if !val.is_finite() {
        DEFAULT_UI_ZOOM
    } else {
        val.clamp(MIN_UI_ZOOM, MAX_UI_ZOOM)
    }
}

/// Return the next discrete zoom step above `current + 0.005`, or [`MAX_UI_ZOOM`].
pub fn step_ui_zoom_in(current: f32) -> f32 {
    let c = clamp_ui_zoom(current);
    UI_ZOOM_STEPS
        .iter()
        .copied()
        .find(|&step| step > c + 0.005)
        .unwrap_or(MAX_UI_ZOOM)
}

/// Return the previous discrete zoom step below `current - 0.005`, or [`MIN_UI_ZOOM`].
pub fn step_ui_zoom_out(current: f32) -> f32 {
    let c = clamp_ui_zoom(current);
    UI_ZOOM_STEPS
        .iter()
        .copied()
        .rev()
        .find(|&step| step < c - 0.005)
        .unwrap_or(MIN_UI_ZOOM)
}

/// Compute rounded `(base_font_px, mono_font_px)` for the given `zoom` scale.
pub fn ui_zoom_font_sizes(zoom: f32) -> (f32, f32) {
    let z = clamp_ui_zoom(zoom);
    ((16.0 * z).round(), (13.0 * z).round())
}

/// Appearance theme preference persisted in UI settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Pipeline execution mode persisted by batch tools.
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

/// Global batch execution defaults shared across batch-capable tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BatchUiDefaults {
    pub delay: f64,
    pub limit: u32,
    pub dry_run: bool,
}

impl Default for BatchUiDefaults {
    fn default() -> Self {
        Self {
            delay: 1.0,
            limit: 0,
            dry_run: true,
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
/// Never stores passwords, OTPs, tokens, or license secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    pub language: Language,
    pub terms_accepted: bool,
    pub last_tool_id: Option<String>,
    pub last_workflow_id: Option<String>,
    pub batch_defaults: BatchUiDefaults,
    pub check_updates: bool,
    pub auto_purge: bool,
    pub window: WindowGeometry,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default = "default_ui_zoom")]
    pub ui_zoom: f32,
    #[serde(default)]
    pub tool_settings: BTreeMap<String, Value>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            language: Language::Vi,
            terms_accepted: false,
            last_tool_id: None,
            last_workflow_id: None,
            batch_defaults: BatchUiDefaults::default(),
            check_updates: true,
            auto_purge: false,
            window: WindowGeometry::default(),
            theme: ThemePreference::System,
            sidebar_collapsed: false,
            ui_zoom: DEFAULT_UI_ZOOM,
            tool_settings: BTreeMap::new(),
        }
    }
}

impl UiSettings {
    /// Load UI settings from `config_dir()/ui-settings.json`.
    /// Malformed `ui-settings.json` is preserved as `ui-settings.corrupt.json` rather than overwritten.
    pub fn load(settings: &AppSettings) -> Result<Self, NexaError> {
        let path = settings.ui_settings_file()?;
        if !path.exists() {
            return Ok(Self::default());
        }

        match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Self>(&raw) {
                Ok(mut parsed) => {
                    parsed.ui_zoom = clamp_ui_zoom(parsed.ui_zoom);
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
    pub fn save(&self, settings: &AppSettings) -> Result<(), NexaError> {
        let path = settings.ui_settings_file()?;
        let mut to_save = self.clone();
        to_save.ui_zoom = clamp_ui_zoom(to_save.ui_zoom);
        let bytes = serde_json::to_vec_pretty(&to_save)?;
        write_atomic(&path, &bytes, true)?;
        Ok(())
    }

    /// Deserialize per-tool UI settings from `tool_settings[tool_id]`, falling back to `T::default()`.
    pub fn get_tool_settings<T: DeserializeOwned + Default>(&self, tool_id: &str) -> T {
        let Some(raw) = self.tool_settings.get(tool_id) else {
            return T::default();
        };
        match serde_json::from_value::<T>(raw.clone()) {
            Ok(parsed) => parsed,
            Err(err) => {
                tracing::warn!(
                    tool_id = %tool_id,
                    error = %err,
                    "failed to deserialize tool_settings entry; using defaults"
                );
                T::default()
            }
        }
    }

    /// Serialize per-tool UI settings into `tool_settings[tool_id]`.
    pub fn set_tool_settings<T: Serialize>(
        &mut self,
        tool_id: &str,
        value: &T,
    ) -> Result<(), NexaError> {
        let json_val = serde_json::to_value(value)?;
        self.tool_settings.insert(tool_id.to_string(), json_val);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_zoom_clamping_and_non_finite_fallback() {
        assert_eq!(UiSettings::default().ui_zoom, DEFAULT_UI_ZOOM);
        assert_eq!(clamp_ui_zoom(0.5), MIN_UI_ZOOM);
        assert_eq!(clamp_ui_zoom(2.0), MAX_UI_ZOOM);
        assert_eq!(clamp_ui_zoom(1.10), 1.10);
        assert_eq!(clamp_ui_zoom(f32::NAN), DEFAULT_UI_ZOOM);
        assert_eq!(clamp_ui_zoom(f32::INFINITY), DEFAULT_UI_ZOOM);
        assert_eq!(clamp_ui_zoom(f32::NEG_INFINITY), DEFAULT_UI_ZOOM);
    }

    #[test]
    fn ui_zoom_step_in_and_out_respect_boundaries() {
        assert_eq!(step_ui_zoom_in(0.85), 0.90);
        assert_eq!(step_ui_zoom_in(0.90), 1.00);
        assert_eq!(step_ui_zoom_in(1.00), 1.10);
        assert_eq!(step_ui_zoom_in(1.10), 1.25);
        assert_eq!(step_ui_zoom_in(1.25), 1.35);
        assert_eq!(step_ui_zoom_in(1.35), MAX_UI_ZOOM);
        assert_eq!(step_ui_zoom_in(1.002), 1.10);

        assert_eq!(step_ui_zoom_out(1.35), 1.25);
        assert_eq!(step_ui_zoom_out(1.25), 1.10);
        assert_eq!(step_ui_zoom_out(1.10), 1.00);
        assert_eq!(step_ui_zoom_out(1.00), 0.90);
        assert_eq!(step_ui_zoom_out(0.90), 0.85);
        assert_eq!(step_ui_zoom_out(0.85), MIN_UI_ZOOM);
        assert_eq!(step_ui_zoom_out(0.998), 0.90);
    }

    #[test]
    fn ui_zoom_font_sizes_scale_and_round() {
        assert_eq!(ui_zoom_font_sizes(1.0), (16.0, 13.0));
        assert_eq!(ui_zoom_font_sizes(0.85), (14.0, 11.0));
        assert_eq!(ui_zoom_font_sizes(1.35), (22.0, 18.0));
        assert_eq!(ui_zoom_font_sizes(f32::NAN), (16.0, 13.0));
    }

    #[test]
    fn ui_settings_deserializes_without_ui_zoom_and_clamps_on_load_and_save() {
        let minimal_json = r#"{"language":"vi","terms_accepted":true}"#;
        let parsed: UiSettings = serde_json::from_str(minimal_json).expect("deserialize minimal");
        assert_eq!(parsed.ui_zoom, DEFAULT_UI_ZOOM);

        let dir = tempfile::tempdir().expect("tempdir");
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let path = settings.ui_settings_file().unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"ui_zoom": 5.0}"#).unwrap();

        let loaded = UiSettings::load(&settings).unwrap();
        assert_eq!(loaded.ui_zoom, MAX_UI_ZOOM);

        let mut to_save = loaded;
        to_save.ui_zoom = 0.2;
        to_save.save(&settings).unwrap();
        let reloaded = UiSettings::load(&settings).unwrap();
        assert_eq!(reloaded.ui_zoom, MIN_UI_ZOOM);
    }
}
