//! Query persisted cross-tool batch run history and resolve on-disk report artifacts.

use std::path::PathBuf;
use std::sync::Arc;

use nexa_platform::config::AppSettings;
use nexa_platform::errors::StorageError;
use nexa_platform::storage::{FAILED_ROWS_FILENAME, RunFilter, RunRecord, SqliteStore, StateStore};

/// Resolved on-disk artifact paths for a single [`RunRecord`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunArtifacts {
    pub run_dir: PathBuf,
    pub results_xlsx: Option<PathBuf>,
    pub failed_rows_xlsx: Option<PathBuf>,
    pub results_csv: Option<PathBuf>,
    pub events_jsonl: Option<PathBuf>,
    pub run_meta_json: Option<PathBuf>,
}

/// Combined [`RunRecord`] and its resolved [`RunArtifacts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunHistoryEntry {
    pub record: RunRecord,
    pub artifacts: RunArtifacts,
}

/// Queries SQLite run history across all tools and resolves artifact files
/// (`results.xlsx`, `failed_rows.xlsx`, `run_dir`).
#[derive(Clone)]
pub struct HistoryService {
    store: Arc<dyn StateStore>,
}

impl HistoryService {
    /// Construct a [`HistoryService`] over an existing [`StateStore`].
    pub fn new(store: Arc<dyn StateStore>) -> Self {
        Self { store }
    }

    /// Open the SQLite WAL store configured by `settings.db_file()`.
    pub fn open(settings: &AppSettings) -> Result<Self, StorageError> {
        let db_path = settings
            .db_file()
            .map_err(|e| StorageError::InvalidState(e.to_string()))?;
        let store = Arc::new(SqliteStore::open(&db_path)?);
        Ok(Self { store })
    }

    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.store
    }

    /// Query run records matching `filter` (newest `started_at` first).
    pub fn list_runs(&self, filter: &RunFilter) -> Result<Vec<RunRecord>, StorageError> {
        self.store.list_runs(filter)
    }

    /// Resolve existing on-disk artifact paths for `run`.
    pub fn resolve_artifacts(&self, run: &RunRecord) -> RunArtifacts {
        let run_dir = PathBuf::from(&run.run_dir);
        RunArtifacts {
            results_xlsx: existing_file(run_dir.join("results.xlsx")),
            failed_rows_xlsx: existing_file(run_dir.join(FAILED_ROWS_FILENAME)),
            results_csv: existing_file(run_dir.join("results.csv")),
            events_jsonl: existing_file(run_dir.join("events.jsonl")),
            run_meta_json: existing_file(run_dir.join("run_meta.json")),
            run_dir,
        }
    }

    /// Query runs matching `filter` and pair each with its resolved on-disk artifacts.
    pub fn list_runs_with_artifacts(
        &self,
        filter: &RunFilter,
    ) -> Result<Vec<RunHistoryEntry>, StorageError> {
        let runs = self.list_runs(filter)?;
        Ok(runs
            .into_iter()
            .map(|record| {
                let artifacts = self.resolve_artifacts(&record);
                RunHistoryEntry { record, artifacts }
            })
            .collect())
    }
}

fn existing_file(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}
