//! Embedded state storage contracts (`StateStore`) and SQLite WAL implementation.

pub mod sqlite;

use serde::{Deserialize, Serialize};

use crate::errors::StorageError;
pub use sqlite::SqliteStore;

/// Write-ahead deduplication state for a `(module_id, dedup_key)` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LedgerState {
    Pending,
    Done,
}

impl LedgerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
        }
    }

    pub fn from_db_str(raw: &str) -> Result<Self, StorageError> {
        match raw {
            "pending" => Ok(Self::Pending),
            "done" => Ok(Self::Done),
            other => Err(StorageError::InvalidState(format!(
                "unexpected ledger state '{other}'"
            ))),
        }
    }
}

/// Persisted batch execution metadata stored in the `runs` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub module_id: String,
    pub kind: String,
    pub dry_run: bool,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: i64,
    pub total_rows: i64,
    pub ok_count: i64,
    pub failed_count: i64,
    pub skipped_count: i64,
    pub aborted: bool,
    pub abort_reason: String,
    pub run_dir: String,
    pub has_results_xlsx: bool,
    pub has_failed_rows_xlsx: bool,
}

/// Query filter for [`StateStore::list_runs`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunFilter {
    pub module_id: Option<String>,
    pub kind: Option<String>,
    pub dry_run: Option<bool>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Saved column selection preset for export modules (`export_presets` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportPreset {
    pub id: String,
    pub module_id: String,
    pub name: String,
    pub fields_json: String,
    pub updated_at: String,
}

/// Cached reference catalog payload stored in the `catalog_cache` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedCatalog {
    pub catalog_key: String,
    pub items_json: String,
    pub fetched_at: String,
}

/// Abstract thread-safe state backend for ledger, run history, and export presets.
///
/// Secrets (`token`, `profile`) must NEVER be stored through this trait.
pub trait StateStore: Send + Sync {
    // -- Ledger ops --
    fn get_state(
        &self,
        module_id: &str,
        dedup_key: &str,
    ) -> Result<Option<LedgerState>, StorageError>;
    fn has_pending(&self, module_id: &str) -> Result<bool, StorageError>;
    fn mark_pending(
        &self,
        module_id: &str,
        dedup_key: &str,
        now_secs: f64,
    ) -> Result<(), StorageError>;
    fn mark_done(
        &self,
        module_id: &str,
        dedup_key: &str,
        patient_id: Option<&str>,
        record_id: Option<&str>,
        now_secs: f64,
    ) -> Result<(), StorageError>;
    fn lookup_record_id(
        &self,
        module_id: &str,
        dedup_key: &str,
    ) -> Result<Option<String>, StorageError>;
    fn lookup_unique_record_id_by_prefix(
        &self,
        module_id: &str,
        dedup_key_prefix: &str,
    ) -> Result<Option<String>, StorageError>;
    fn reset_module(&self, module_id: &str) -> Result<(), StorageError>;

    // -- History ops --
    fn record_run(&self, run: &RunRecord) -> Result<(), StorageError>;
    fn list_runs(&self, filter: &RunFilter) -> Result<Vec<RunRecord>, StorageError>;

    // -- Export preset ops --
    fn list_presets(&self, module_id: &str) -> Result<Vec<ExportPreset>, StorageError>;
    fn save_preset(&self, preset: &ExportPreset) -> Result<(), StorageError>;
    fn delete_preset(&self, id: &str) -> Result<(), StorageError>;

    // -- Catalog cache ops --
    fn get_catalog(&self, catalog_key: &str) -> Result<Option<CachedCatalog>, StorageError>;
    fn upsert_catalog(
        &self,
        catalog_key: &str,
        items_json: &str,
        fetched_at: &str,
    ) -> Result<(), StorageError>;
    fn list_catalogs(&self) -> Result<Vec<CachedCatalog>, StorageError>;
}
