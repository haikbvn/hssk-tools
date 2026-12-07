//! Embedded state storage contracts (`StateStore`) and SQLite WAL implementation.

pub mod sqlite;

use serde::{Deserialize, Serialize};

use crate::errors::StorageError;
pub use sqlite::SqliteStore;

pub const FAILED_ROWS_FILENAME: &str = "failed_rows.xlsx";

pub const PENDING_ERR_IN_FLIGHT: &str = "in_flight";
pub const PENDING_ERR_UNCERTAIN_TRANSPORT: &str = "uncertain_transport";
pub const PENDING_ERR_UNCERTAIN_5XX: &str = "uncertain_5xx";
pub const PENDING_ERR_UNCERTAIN_NON_JSON: &str = "uncertain_non_json";
pub const PENDING_ERR_HTTP_4XX: &str = "http_4xx";
pub const PENDING_ERR_API_ERROR: &str = "api_error";
pub const PENDING_ERR_AUTH_EXPIRED: &str = "auth_expired";
pub const PENDING_ERR_RATE_LIMITED: &str = "rate_limited";
pub const PENDING_ERR_CANCELLED: &str = "cancelled";

/// Build a canonical SQLite namespace for `(tool_id, workflow_id)`.
pub fn ledger_namespace(tool_id: &str, workflow_id: &str) -> String {
    if workflow_id.is_empty() {
        tool_id.to_string()
    } else {
        format!("{tool_id}:{workflow_id}")
    }
}

/// Write-ahead deduplication state for a `(namespace, dedup_key)` entry.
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

/// A pending entry and its latest attempt metadata. The key is local operator data.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingLedgerEntry {
    pub namespace: String,
    pub dedup_key: String,
    pub entity_id: Option<String>,
    pub record_id: Option<String>,
    pub updated_at: f64,
    pub last_run_id: Option<String>,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingMutationOutcome {
    Applied,
    NotPending,
}

/// Persisted batch execution metadata stored in the `runs` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub tool_id: String,
    pub workflow_id: String,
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
    pub tool_id: Option<String>,
    pub workflow_id: Option<String>,
    pub kind: Option<String>,
    pub dry_run: Option<bool>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

/// Saved column selection preset for export workflows (`export_presets` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportPreset {
    pub id: String,
    pub namespace: String,
    pub name: String,
    pub fields_json: String,
    pub updated_at: String,
}

/// Cached reference catalog payload stored in the `catalog_cache` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedCatalog {
    pub namespace: String,
    pub catalog_key: String,
    pub items_json: String,
    pub fetched_at: String,
}

/// Non-secret per-tool key/value state stored in the `tool_kv` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolKvEntry {
    pub tool_id: String,
    pub key: String,
    pub value_json: String,
    pub updated_at: String,
}

/// Cross-surface tool curation preferences stored in the `tool_preferences` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPreference {
    pub tool_id: String,
    pub enabled: bool,
    pub pinned: bool,
    pub sort_order: Option<i64>,
    pub updated_at: String,
}

/// Abstract thread-safe state backend for ledger, run history, presets, catalogs, KV, and tool preferences.
///
/// Secrets (`token`, `profile`, credentials) must NEVER be stored through this trait.
pub trait StateStore: Send + Sync {
    // -- Ledger ops --
    fn get_state(
        &self,
        namespace: &str,
        dedup_key: &str,
    ) -> Result<Option<LedgerState>, StorageError>;
    fn has_pending(&self, namespace: &str) -> Result<bool, StorageError>;
    fn mark_pending(
        &self,
        namespace: &str,
        dedup_key: &str,
        now_secs: f64,
    ) -> Result<(), StorageError> {
        self.mark_pending_with_meta(
            namespace,
            dedup_key,
            None,
            Some(PENDING_ERR_IN_FLIGHT),
            now_secs,
        )
    }
    fn mark_pending_with_meta(
        &self,
        namespace: &str,
        dedup_key: &str,
        last_run_id: Option<&str>,
        last_error_code: Option<&str>,
        now_secs: f64,
    ) -> Result<(), StorageError>;
    fn record_pending_outcome(
        &self,
        namespace: &str,
        dedup_key: &str,
        last_run_id: Option<&str>,
        last_error_code: &str,
        now_secs: f64,
    ) -> Result<(), StorageError>;
    fn list_pending(&self, namespace: &str) -> Result<Vec<PendingLedgerEntry>, StorageError>;
    fn count_pending(&self, namespace: &str) -> Result<usize, StorageError>;
    fn resolve_pending_done(
        &self,
        namespace: &str,
        dedup_key: &str,
        entity_id: Option<&str>,
        record_id: Option<&str>,
        now_secs: f64,
    ) -> Result<PendingMutationOutcome, StorageError>;
    fn clear_pending_entry(
        &self,
        namespace: &str,
        dedup_key: &str,
    ) -> Result<PendingMutationOutcome, StorageError>;
    fn mark_done(
        &self,
        namespace: &str,
        dedup_key: &str,
        entity_id: Option<&str>,
        record_id: Option<&str>,
        now_secs: f64,
    ) -> Result<(), StorageError>;
    fn lookup_record_id(
        &self,
        namespace: &str,
        dedup_key: &str,
    ) -> Result<Option<String>, StorageError>;
    fn lookup_unique_record_id_by_prefix(
        &self,
        namespace: &str,
        dedup_key_prefix: &str,
    ) -> Result<Option<String>, StorageError>;
    fn reset_namespace(&self, namespace: &str) -> Result<(), StorageError>;

    // -- History ops --
    fn record_run(&self, run: &RunRecord) -> Result<(), StorageError>;
    fn list_runs(&self, filter: &RunFilter) -> Result<Vec<RunRecord>, StorageError>;

    // -- Export preset ops --
    fn list_presets(&self, namespace: &str) -> Result<Vec<ExportPreset>, StorageError>;
    fn save_preset(&self, preset: &ExportPreset) -> Result<(), StorageError>;
    fn delete_preset(&self, id: &str) -> Result<(), StorageError>;

    // -- Catalog cache ops --
    fn get_catalog(
        &self,
        namespace: &str,
        catalog_key: &str,
    ) -> Result<Option<CachedCatalog>, StorageError>;
    fn upsert_catalog(
        &self,
        namespace: &str,
        catalog_key: &str,
        items_json: &str,
        fetched_at: &str,
    ) -> Result<(), StorageError>;
    fn list_catalogs(&self, namespace: &str) -> Result<Vec<CachedCatalog>, StorageError>;
    fn count_catalogs_for_tool(&self, tool_id: &str) -> Result<usize, StorageError>;
    fn delete_catalogs_for_tool(&self, tool_id: &str) -> Result<usize, StorageError>;

    // -- Per-tool KV ops --
    fn get_kv(&self, tool_id: &str, key: &str) -> Result<Option<ToolKvEntry>, StorageError>;
    fn set_kv(
        &self,
        tool_id: &str,
        key: &str,
        value_json: &str,
        updated_at: &str,
    ) -> Result<(), StorageError>;
    fn delete_kv(&self, tool_id: &str, key: &str) -> Result<(), StorageError>;
    fn list_kv(&self, tool_id: &str) -> Result<Vec<ToolKvEntry>, StorageError>;
    fn count_tool_kv(&self, tool_id: &str) -> Result<usize, StorageError>;
    fn clear_tool_kv(&self, tool_id: &str) -> Result<usize, StorageError>;

    // -- Tool preferences ops --
    fn get_tool_preference(&self, tool_id: &str) -> Result<Option<ToolPreference>, StorageError>;
    fn list_tool_preferences(&self) -> Result<Vec<ToolPreference>, StorageError>;
    fn upsert_tool_preference(&self, pref: &ToolPreference) -> Result<(), StorageError>;
    fn upsert_tool_preferences_batch(&self, prefs: &[ToolPreference]) -> Result<(), StorageError>;
    fn delete_tool_preference(&self, tool_id: &str) -> Result<(), StorageError>;
}
