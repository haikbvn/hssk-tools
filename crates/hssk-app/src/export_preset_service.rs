//! CRUD wrapper over SQLite `export_presets` via [`StateStore`].

use std::sync::Arc;

use chrono::Local;

use hssk_platform::config::Settings;
use hssk_platform::errors::StorageError;
use hssk_platform::storage::{ExportPreset, SqliteStore, StateStore};

/// Manages saved column-selection presets for export modules.
#[derive(Clone)]
pub struct ExportPresetService {
    store: Arc<dyn StateStore>,
}

impl ExportPresetService {
    /// Construct an [`ExportPresetService`] over an existing [`StateStore`].
    pub fn new(store: Arc<dyn StateStore>) -> Self {
        Self { store }
    }

    /// Open the SQLite WAL store configured by `settings.db_file()`.
    pub fn open(settings: &Settings) -> Result<Self, StorageError> {
        let db_path = settings
            .db_file()
            .map_err(|e| StorageError::InvalidState(e.to_string()))?;
        let store = Arc::new(SqliteStore::open(&db_path)?);
        Ok(Self { store })
    }

    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.store
    }

    /// List all presets belonging to `module_id`.
    pub fn list(&self, module_id: &str) -> Result<Vec<ExportPreset>, StorageError> {
        self.store.list_presets(module_id)
    }

    /// Find a single preset by `(module_id, id)`.
    pub fn get(&self, module_id: &str, id: &str) -> Result<Option<ExportPreset>, StorageError> {
        Ok(self
            .store
            .list_presets(module_id)?
            .into_iter()
            .find(|p| p.id == id))
    }

    /// Validate and upsert a preset record.
    pub fn save(&self, preset: &ExportPreset) -> Result<(), StorageError> {
        if preset.id.trim().is_empty() {
            return Err(StorageError::InvalidState(
                "export preset id must not be empty".to_string(),
            ));
        }
        if preset.module_id.trim().is_empty() {
            return Err(StorageError::InvalidState(
                "export preset module_id must not be empty".to_string(),
            ));
        }
        if preset.name.trim().is_empty() {
            return Err(StorageError::InvalidState(
                "export preset name must not be empty".to_string(),
            ));
        }
        let _: Vec<String> = serde_json::from_str(&preset.fields_json)?;
        self.store.save_preset(preset)
    }

    /// Convenience helper to serialize `fields`, stamp `updated_at`, and save the preset.
    pub fn save_fields(
        &self,
        id: impl Into<String>,
        module_id: impl Into<String>,
        name: impl Into<String>,
        fields: &[String],
    ) -> Result<ExportPreset, StorageError> {
        let fields_json = serde_json::to_string(fields)?;
        let preset = ExportPreset {
            id: id.into(),
            module_id: module_id.into(),
            name: name.into(),
            fields_json,
            updated_at: Local::now().to_rfc3339(),
        };
        self.save(&preset)?;
        Ok(preset)
    }

    /// Deserialize the `fields_json` array from an [`ExportPreset`].
    pub fn parse_fields(preset: &ExportPreset) -> Result<Vec<String>, StorageError> {
        Ok(serde_json::from_str(&preset.fields_json)?)
    }

    /// Delete a preset by its primary `id`.
    pub fn delete(&self, id: &str) -> Result<(), StorageError> {
        self.store.delete_preset(id)
    }
}
