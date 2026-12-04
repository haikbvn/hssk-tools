use std::fs;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::errors::StorageError;
use crate::storage::{CachedCatalog, ExportPreset, LedgerState, RunFilter, RunRecord, StateStore};

const SCHEMA_VERSION_V1: i64 = 1;
const SCHEMA_VERSION_V2: i64 = 2;

const PRAGMA_INIT_SQL: &str = "
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
";

const SCHEMA_V2_DDL: &str = "
CREATE TABLE IF NOT EXISTS ledger_entries (
    module_id   TEXT NOT NULL,
    dedup_key   TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('pending', 'done')),
    patient_id  TEXT,
    record_id   TEXT,
    updated_at  REAL NOT NULL,
    PRIMARY KEY (module_id, dedup_key)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_ledger_module_state
    ON ledger_entries (module_id, state);

CREATE TABLE IF NOT EXISTS runs (
    id                   TEXT PRIMARY KEY,
    module_id            TEXT NOT NULL,
    kind                 TEXT NOT NULL,
    dry_run              INTEGER NOT NULL CHECK (dry_run IN (0, 1)),
    started_at           TEXT NOT NULL,
    finished_at          TEXT,
    duration_ms          INTEGER NOT NULL DEFAULT 0,
    total_rows           INTEGER NOT NULL DEFAULT 0,
    ok_count             INTEGER NOT NULL DEFAULT 0,
    failed_count         INTEGER NOT NULL DEFAULT 0,
    skipped_count        INTEGER NOT NULL DEFAULT 0,
    aborted              INTEGER NOT NULL DEFAULT 0,
    abort_reason         TEXT NOT NULL DEFAULT '',
    run_dir              TEXT NOT NULL,
    has_results_xlsx     INTEGER NOT NULL DEFAULT 0,
    has_failed_rows_xlsx INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX IF NOT EXISTS idx_runs_started_at
    ON runs (started_at DESC);
CREATE INDEX IF NOT EXISTS idx_runs_module_kind
    ON runs (module_id, kind, started_at DESC);

CREATE TABLE IF NOT EXISTS export_presets (
    id          TEXT PRIMARY KEY,
    module_id   TEXT NOT NULL,
    name        TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (module_id, name)
);

CREATE TABLE IF NOT EXISTS catalog_cache (
    catalog_key TEXT PRIMARY KEY NOT NULL,
    items_json  TEXT NOT NULL,
    fetched_at  TEXT NOT NULL
) WITHOUT ROWID;
";

/// Embedded SQLite WAL state engine (`hssk.db`).
pub struct SqliteStore {
    conn: Mutex<Connection>,
}

impl SqliteStore {
    /// Open (or create) a file-backed SQLite WAL database at `path` and run migrations.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::from_connection(conn)
    }

    /// Open an isolated in-memory SQLite database (for unit and integration tests).
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory()?;
        Self::from_connection(conn)
    }

    fn from_connection(mut conn: Connection) -> Result<Self, StorageError> {
        conn.execute_batch(PRAGMA_INIT_SQL)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock_conn(&self) -> Result<MutexGuard<'_, Connection>, StorageError> {
        self.conn.lock().map_err(|_| StorageError::LockPoisoned)
    }

    /// Return the current SQLite `PRAGMA user_version`.
    pub fn schema_version(&self) -> Result<i64, StorageError> {
        let conn = self.lock_conn()?;
        let v = conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
        Ok(v)
    }

    /// Return the active SQLite `PRAGMA journal_mode` (lowercase).
    pub fn journal_mode(&self) -> Result<String, StorageError> {
        let conn = self.lock_conn()?;
        let mode = conn.query_row("PRAGMA journal_mode", [], |row| row.get::<_, String>(0))?;
        Ok(mode.to_ascii_lowercase())
    }

    /// Return the configured `PRAGMA busy_timeout` in milliseconds.
    pub fn busy_timeout_ms(&self) -> Result<i64, StorageError> {
        let conn = self.lock_conn()?;
        let ms = conn.query_row("PRAGMA busy_timeout", [], |row| row.get::<_, i64>(0))?;
        Ok(ms)
    }
}

fn migrate(conn: &mut Connection) -> Result<(), StorageError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    match version {
        0 | SCHEMA_VERSION_V1 => {
            let tx = conn.transaction()?;
            tx.execute_batch(SCHEMA_V2_DDL)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION_V2)?;
            tx.commit()?;
            Ok(())
        }
        SCHEMA_VERSION_V2 => Ok(()),
        other => Err(StorageError::InvalidState(format!(
            "unsupported database schema version {other}"
        ))),
    }
}

impl StateStore for SqliteStore {
    fn get_state(
        &self,
        module_id: &str,
        dedup_key: &str,
    ) -> Result<Option<LedgerState>, StorageError> {
        let conn = self.lock_conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT state FROM ledger_entries WHERE module_id = ?1 AND dedup_key = ?2",
                params![module_id, dedup_key],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(LedgerState::from_db_str(&s)?)),
            None => Ok(None),
        }
    }

    fn has_pending(&self, module_id: &str) -> Result<bool, StorageError> {
        let conn = self.lock_conn()?;
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM ledger_entries WHERE module_id = ?1 AND state = 'pending' LIMIT 1",
                params![module_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    fn mark_pending(
        &self,
        module_id: &str,
        dedup_key: &str,
        now_secs: f64,
    ) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ledger_entries (module_id, dedup_key, state, patient_id, record_id, updated_at)
             VALUES (?1, ?2, 'pending', NULL, NULL, ?3)
             ON CONFLICT(module_id, dedup_key) DO UPDATE SET
                 state = 'pending',
                 patient_id = NULL,
                 record_id = NULL,
                 updated_at = excluded.updated_at",
            params![module_id, dedup_key, now_secs],
        )?;
        Ok(())
    }

    fn mark_done(
        &self,
        module_id: &str,
        dedup_key: &str,
        patient_id: Option<&str>,
        record_id: Option<&str>,
        now_secs: f64,
    ) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ledger_entries (module_id, dedup_key, state, patient_id, record_id, updated_at)
             VALUES (?1, ?2, 'done', ?3, ?4, ?5)
             ON CONFLICT(module_id, dedup_key) DO UPDATE SET
                 state = 'done',
                 patient_id = excluded.patient_id,
                 record_id = excluded.record_id,
                 updated_at = excluded.updated_at",
            params![module_id, dedup_key, patient_id, record_id, now_secs],
        )?;
        Ok(())
    }

    fn lookup_record_id(
        &self,
        module_id: &str,
        dedup_key: &str,
    ) -> Result<Option<String>, StorageError> {
        let conn = self.lock_conn()?;
        let rid: Option<String> = conn
            .query_row(
                "SELECT record_id FROM ledger_entries
                 WHERE module_id = ?1 AND dedup_key = ?2 AND state = 'done'
                   AND record_id IS NOT NULL AND record_id != ''",
                params![module_id, dedup_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(rid)
    }

    fn lookup_unique_record_id_by_prefix(
        &self,
        module_id: &str,
        dedup_key_prefix: &str,
    ) -> Result<Option<String>, StorageError> {
        let escaped = dedup_key_prefix
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let pattern = format!("{escaped}%");

        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT record_id FROM ledger_entries
             WHERE module_id = ?1
               AND state = 'done'
               AND record_id IS NOT NULL AND record_id != ''
               AND dedup_key LIKE ?2 ESCAPE '\\'
             LIMIT 2",
        )?;
        let rows = stmt.query_map(params![module_id, pattern], |row| row.get::<_, String>(0))?;
        let mut matches = Vec::with_capacity(2);
        for item in rows {
            matches.push(item?);
        }
        if matches.len() == 1 {
            Ok(matches.into_iter().next())
        } else {
            Ok(None)
        }
    }

    fn reset_module(&self, module_id: &str) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM ledger_entries WHERE module_id = ?1",
            params![module_id],
        )?;
        Ok(())
    }

    fn record_run(&self, run: &RunRecord) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO runs (
                id, module_id, kind, dry_run, started_at, finished_at, duration_ms,
                total_rows, ok_count, failed_count, skipped_count,
                aborted, abort_reason, run_dir, has_results_xlsx, has_failed_rows_xlsx
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11,
                ?12, ?13, ?14, ?15, ?16
            )
            ON CONFLICT(id) DO UPDATE SET
                module_id = excluded.module_id,
                kind = excluded.kind,
                dry_run = excluded.dry_run,
                started_at = excluded.started_at,
                finished_at = excluded.finished_at,
                duration_ms = excluded.duration_ms,
                total_rows = excluded.total_rows,
                ok_count = excluded.ok_count,
                failed_count = excluded.failed_count,
                skipped_count = excluded.skipped_count,
                aborted = excluded.aborted,
                abort_reason = excluded.abort_reason,
                run_dir = excluded.run_dir,
                has_results_xlsx = excluded.has_results_xlsx,
                has_failed_rows_xlsx = excluded.has_failed_rows_xlsx",
            params![
                run.id,
                run.module_id,
                run.kind,
                i64::from(run.dry_run),
                run.started_at,
                run.finished_at,
                run.duration_ms,
                run.total_rows,
                run.ok_count,
                run.failed_count,
                run.skipped_count,
                i64::from(run.aborted),
                run.abort_reason,
                run.run_dir,
                i64::from(run.has_results_xlsx),
                i64::from(run.has_failed_rows_xlsx),
            ],
        )?;
        Ok(())
    }

    fn list_runs(&self, filter: &RunFilter) -> Result<Vec<RunRecord>, StorageError> {
        let conn = self.lock_conn()?;

        let mut sql = String::from(
            "SELECT id, module_id, kind, dry_run, started_at, finished_at, duration_ms,
                    total_rows, ok_count, failed_count, skipped_count,
                    aborted, abort_reason, run_dir, has_results_xlsx, has_failed_rows_xlsx
             FROM runs",
        );

        let mut clauses: Vec<String> = Vec::new();
        let mut args: Vec<SqlValue> = Vec::new();

        if let Some(module_id) = &filter.module_id {
            clauses.push(format!("module_id = ?{}", args.len() + 1));
            args.push(SqlValue::Text(module_id.clone()));
        }
        if let Some(kind) = &filter.kind {
            clauses.push(format!("kind = ?{}", args.len() + 1));
            args.push(SqlValue::Text(kind.clone()));
        }
        if let Some(dry_run) = filter.dry_run {
            clauses.push(format!("dry_run = ?{}", args.len() + 1));
            args.push(SqlValue::Integer(i64::from(dry_run)));
        }

        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }

        sql.push_str(" ORDER BY started_at DESC, rowid DESC");

        match (filter.limit, filter.offset) {
            (Some(limit), Some(offset)) => {
                sql.push_str(&format!(
                    " LIMIT ?{} OFFSET ?{}",
                    args.len() + 1,
                    args.len() + 2
                ));
                args.push(SqlValue::Integer(limit as i64));
                args.push(SqlValue::Integer(offset as i64));
            }
            (Some(limit), None) => {
                sql.push_str(&format!(" LIMIT ?{}", args.len() + 1));
                args.push(SqlValue::Integer(limit as i64));
            }
            (None, Some(offset)) => {
                sql.push_str(&format!(" LIMIT -1 OFFSET ?{}", args.len() + 1));
                args.push(SqlValue::Integer(offset as i64));
            }
            (None, None) => {}
        }

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args.iter()), |row| {
            Ok(RunRecord {
                id: row.get(0)?,
                module_id: row.get(1)?,
                kind: row.get(2)?,
                dry_run: row.get::<_, i64>(3)? != 0,
                started_at: row.get(4)?,
                finished_at: row.get(5)?,
                duration_ms: row.get(6)?,
                total_rows: row.get(7)?,
                ok_count: row.get(8)?,
                failed_count: row.get(9)?,
                skipped_count: row.get(10)?,
                aborted: row.get::<_, i64>(11)? != 0,
                abort_reason: row.get(12)?,
                run_dir: row.get(13)?,
                has_results_xlsx: row.get::<_, i64>(14)? != 0,
                has_failed_rows_xlsx: row.get::<_, i64>(15)? != 0,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    fn list_presets(&self, module_id: &str) -> Result<Vec<ExportPreset>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, module_id, name, fields_json, updated_at
             FROM export_presets
             WHERE module_id = ?1
             ORDER BY updated_at DESC, name ASC",
        )?;
        let rows = stmt.query_map(params![module_id], |row| {
            Ok(ExportPreset {
                id: row.get(0)?,
                module_id: row.get(1)?,
                name: row.get(2)?,
                fields_json: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    fn save_preset(&self, preset: &ExportPreset) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO export_presets (id, module_id, name, fields_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                 module_id = excluded.module_id,
                 name = excluded.name,
                 fields_json = excluded.fields_json,
                 updated_at = excluded.updated_at",
            params![
                preset.id,
                preset.module_id,
                preset.name,
                preset.fields_json,
                preset.updated_at,
            ],
        )?;
        Ok(())
    }

    fn delete_preset(&self, id: &str) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM export_presets WHERE id = ?1", params![id])?;
        Ok(())
    }

    fn get_catalog(&self, catalog_key: &str) -> Result<Option<CachedCatalog>, StorageError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT catalog_key, items_json, fetched_at
                 FROM catalog_cache
                 WHERE catalog_key = ?1",
                params![catalog_key],
                |row| {
                    Ok(CachedCatalog {
                        catalog_key: row.get(0)?,
                        items_json: row.get(1)?,
                        fetched_at: row.get(2)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    fn upsert_catalog(
        &self,
        catalog_key: &str,
        items_json: &str,
        fetched_at: &str,
    ) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO catalog_cache (catalog_key, items_json, fetched_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(catalog_key) DO UPDATE SET
                 items_json = excluded.items_json,
                 fetched_at = excluded.fetched_at",
            params![catalog_key, items_json, fetched_at],
        )?;
        Ok(())
    }

    fn list_catalogs(&self) -> Result<Vec<CachedCatalog>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT catalog_key, items_json, fetched_at
             FROM catalog_cache
             ORDER BY catalog_key ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CachedCatalog {
                catalog_key: row.get(0)?,
                items_json: row.get(1)?,
                fetched_at: row.get(2)?,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }
}
