use std::fs;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params, params_from_iter};

use crate::errors::StorageError;
use crate::storage::{
    CachedCatalog, ExportPreset, LedgerState, PENDING_ERR_API_ERROR, PENDING_ERR_AUTH_EXPIRED,
    PENDING_ERR_CANCELLED, PENDING_ERR_HTTP_4XX, PENDING_ERR_IN_FLIGHT, PENDING_ERR_RATE_LIMITED,
    PENDING_ERR_UNCERTAIN_5XX, PENDING_ERR_UNCERTAIN_NON_JSON, PENDING_ERR_UNCERTAIN_TRANSPORT,
    PendingLedgerEntry, PendingMutationOutcome, RunFilter, RunRecord, StateStore, ToolKvEntry,
    ToolPreference,
};

const SCHEMA_VERSION_V1: i64 = 1;
const SCHEMA_VERSION_V2: i64 = 2;

const PRAGMA_INIT_SQL: &str = "
PRAGMA busy_timeout = 5000;
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA foreign_keys = ON;
";

const SCHEMA_V2_DDL: &str = "
CREATE TABLE IF NOT EXISTS ledger_entries (
    namespace   TEXT NOT NULL,
    dedup_key   TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('pending', 'done')),
    entity_id   TEXT,
    record_id   TEXT,
    updated_at  REAL NOT NULL,
    last_run_id TEXT,
    last_error_code TEXT,
    PRIMARY KEY (namespace, dedup_key)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS idx_ledger_namespace_state
    ON ledger_entries (namespace, state);

CREATE TABLE IF NOT EXISTS runs (
    id                   TEXT PRIMARY KEY,
    tool_id              TEXT NOT NULL,
    workflow_id          TEXT NOT NULL DEFAULT '',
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

CREATE INDEX IF NOT EXISTS idx_runs_started_at ON runs (started_at DESC);
CREATE INDEX IF NOT EXISTS idx_runs_tool_kind ON runs (tool_id, workflow_id, kind, started_at DESC);

CREATE TABLE IF NOT EXISTS export_presets (
    id          TEXT PRIMARY KEY,
    namespace   TEXT NOT NULL,
    name        TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    UNIQUE (namespace, name)
);

CREATE TABLE IF NOT EXISTS catalog_cache (
    namespace   TEXT NOT NULL,
    catalog_key TEXT NOT NULL,
    items_json  TEXT NOT NULL,
    fetched_at  TEXT NOT NULL,
    PRIMARY KEY (namespace, catalog_key)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS tool_kv (
    tool_id     TEXT NOT NULL,
    key         TEXT NOT NULL,
    value_json  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (tool_id, key)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS tool_preferences (
    tool_id      TEXT PRIMARY KEY,
    enabled      INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    pinned       INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    sort_order   INTEGER,
    updated_at   TEXT NOT NULL
) WITHOUT ROWID;
";

/// Embedded SQLite WAL state engine (`nexa.db`).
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
    if conn.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))?
        == SCHEMA_VERSION_V2
    {
        return Ok(());
    }
    // Recheck under the writer lock in case another process migrated while we waited.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match tx.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))? {
        0 => tx.execute_batch(SCHEMA_V2_DDL)?,
        SCHEMA_VERSION_V1 => tx.execute_batch(
            "ALTER TABLE ledger_entries ADD COLUMN last_run_id TEXT;
             ALTER TABLE ledger_entries ADD COLUMN last_error_code TEXT;",
        )?,
        SCHEMA_VERSION_V2 => return Ok(()),
        other => {
            return Err(StorageError::InvalidState(format!(
                "unsupported database schema version {other}"
            )));
        }
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION_V2)?;
    tx.commit()?;
    Ok(())
}

fn validate_pending_error_code(code: &str) -> Result<(), StorageError> {
    if matches!(
        code,
        PENDING_ERR_IN_FLIGHT
            | PENDING_ERR_UNCERTAIN_TRANSPORT
            | PENDING_ERR_UNCERTAIN_5XX
            | PENDING_ERR_UNCERTAIN_NON_JSON
            | PENDING_ERR_HTTP_4XX
            | PENDING_ERR_API_ERROR
            | PENDING_ERR_AUTH_EXPIRED
            | PENDING_ERR_RATE_LIMITED
            | PENDING_ERR_CANCELLED
    ) {
        Ok(())
    } else {
        Err(StorageError::InvalidState(
            "invalid pending error code".into(),
        ))
    }
}

fn pending_mutation_outcome(changed: usize) -> PendingMutationOutcome {
    if changed == 1 {
        PendingMutationOutcome::Applied
    } else {
        PendingMutationOutcome::NotPending
    }
}

fn escape_like_literal(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn tool_catalog_like_pattern(tool_id: &str) -> String {
    format!("{}:%", escape_like_literal(tool_id))
}

/// Compute the tightest valid UTF-8 upper bound `upper` such that, under UTF-8
/// byte ordering (SQLite `BINARY` collation), `s.starts_with(prefix)` holds if
/// and only if `s >= prefix && s < upper`.
///
/// Returns `None` when `prefix` is empty or consists solely of `char::MAX`
/// (`\u{10FFFF}`), in which case `s >= prefix` alone is exact and no upper
/// bound is needed.
///
/// Note: relies on `ledger_entries.dedup_key` using SQLite's default `BINARY`
/// (UTF-8 byte) collation — do NOT add `COLLATE NOCASE` to `dedup_key`.
fn next_utf8_prefix(prefix: &str) -> Option<String> {
    let trimmed = prefix.trim_end_matches(char::MAX);
    let last = trimmed.chars().next_back()?;
    let next_u32 = match last as u32 {
        0xD7FF => 0xE000,
        code => code + 1,
    };
    let next_char = char::from_u32(next_u32)?;
    let stem_len = trimmed.len() - last.len_utf8();
    let mut upper = String::with_capacity(stem_len + next_char.len_utf8());
    upper.push_str(&trimmed[..stem_len]);
    upper.push(next_char);
    Some(upper)
}

const LOOKUP_PREFIX_BOUNDED_SQL: &str = "SELECT record_id FROM ledger_entries
 WHERE namespace = ?1
   AND dedup_key >= ?2
   AND dedup_key < ?3
   AND state = 'done'
   AND record_id IS NOT NULL AND record_id != ''
 LIMIT 2";

const LOOKUP_PREFIX_UNBOUNDED_SQL: &str = "SELECT record_id FROM ledger_entries
 WHERE namespace = ?1
   AND dedup_key >= ?2
   AND state = 'done'
   AND record_id IS NOT NULL AND record_id != ''
 LIMIT 2";

impl StateStore for SqliteStore {
    fn get_state(
        &self,
        namespace: &str,
        dedup_key: &str,
    ) -> Result<Option<LedgerState>, StorageError> {
        let conn = self.lock_conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT state FROM ledger_entries WHERE namespace = ?1 AND dedup_key = ?2",
                params![namespace, dedup_key],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(s) => Ok(Some(LedgerState::from_db_str(&s)?)),
            None => Ok(None),
        }
    }

    fn has_pending(&self, namespace: &str) -> Result<bool, StorageError> {
        let conn = self.lock_conn()?;
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM ledger_entries WHERE namespace = ?1 AND state = 'pending' LIMIT 1",
                params![namespace],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    fn mark_pending_with_meta(
        &self,
        namespace: &str,
        dedup_key: &str,
        last_run_id: Option<&str>,
        last_error_code: Option<&str>,
        now_secs: f64,
    ) -> Result<(), StorageError> {
        if let Some(code) = last_error_code {
            validate_pending_error_code(code)?;
        }
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ledger_entries (namespace, dedup_key, state, updated_at, last_run_id, last_error_code)
             VALUES (?1, ?2, 'pending', ?3, ?4, ?5)
             ON CONFLICT(namespace, dedup_key) DO UPDATE SET
                 state = 'pending',
                 entity_id = NULL,
                 record_id = NULL,
                 updated_at = excluded.updated_at,
                 last_run_id = excluded.last_run_id,
                 last_error_code = excluded.last_error_code",
            params![namespace, dedup_key, now_secs, last_run_id, last_error_code],
        )?;
        Ok(())
    }

    fn record_pending_outcome(
        &self,
        namespace: &str,
        dedup_key: &str,
        last_run_id: Option<&str>,
        last_error_code: &str,
        now_secs: f64,
    ) -> Result<(), StorageError> {
        validate_pending_error_code(last_error_code)?;
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE ledger_entries SET updated_at = ?3, last_run_id = ?4, last_error_code = ?5
             WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'",
            params![namespace, dedup_key, now_secs, last_run_id, last_error_code],
        )?;
        Ok(())
    }

    fn list_pending(&self, namespace: &str) -> Result<Vec<PendingLedgerEntry>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT dedup_key, entity_id, record_id, updated_at, last_run_id, last_error_code
             FROM ledger_entries WHERE namespace = ?1 AND state = 'pending'
             ORDER BY updated_at ASC, dedup_key ASC",
        )?;
        let rows = stmt.query_map([namespace], |row| {
            Ok(PendingLedgerEntry {
                namespace: namespace.to_owned(),
                dedup_key: row.get(0)?,
                entity_id: row.get(1)?,
                record_id: row.get(2)?,
                updated_at: row.get(3)?,
                last_run_id: row.get(4)?,
                last_error_code: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn count_pending(&self, namespace: &str) -> Result<usize, StorageError> {
        let conn = self.lock_conn()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM ledger_entries WHERE namespace = ?1 AND state = 'pending'",
            [namespace],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    fn resolve_pending_done(
        &self,
        namespace: &str,
        dedup_key: &str,
        entity_id: Option<&str>,
        record_id: Option<&str>,
        now_secs: f64,
    ) -> Result<PendingMutationOutcome, StorageError> {
        let conn = self.lock_conn()?;
        let changed = conn.execute(
            "UPDATE ledger_entries SET state = 'done', entity_id = ?3, record_id = ?4,
                 updated_at = ?5, last_error_code = NULL
             WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'",
            params![namespace, dedup_key, entity_id, record_id, now_secs],
        )?;
        Ok(pending_mutation_outcome(changed))
    }

    fn clear_pending_entry(
        &self,
        namespace: &str,
        dedup_key: &str,
    ) -> Result<PendingMutationOutcome, StorageError> {
        let conn = self.lock_conn()?;
        let changed = conn.execute(
            "DELETE FROM ledger_entries
             WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'pending'",
            params![namespace, dedup_key],
        )?;
        Ok(pending_mutation_outcome(changed))
    }

    fn mark_done(
        &self,
        namespace: &str,
        dedup_key: &str,
        entity_id: Option<&str>,
        record_id: Option<&str>,
        now_secs: f64,
    ) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO ledger_entries (namespace, dedup_key, state, entity_id, record_id, updated_at)
             VALUES (?1, ?2, 'done', ?3, ?4, ?5)
             ON CONFLICT(namespace, dedup_key) DO UPDATE SET
                 state = 'done',
                 entity_id = excluded.entity_id,
                 record_id = excluded.record_id,
                 updated_at = excluded.updated_at,
                 last_error_code = NULL",
            params![namespace, dedup_key, entity_id, record_id, now_secs],
        )?;
        Ok(())
    }

    fn lookup_record_id(
        &self,
        namespace: &str,
        dedup_key: &str,
    ) -> Result<Option<String>, StorageError> {
        let conn = self.lock_conn()?;
        let rid: Option<String> = conn
            .query_row(
                "SELECT record_id FROM ledger_entries
                 WHERE namespace = ?1 AND dedup_key = ?2 AND state = 'done'
                   AND record_id IS NOT NULL AND record_id != ''",
                params![namespace, dedup_key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(rid)
    }

    fn lookup_unique_record_id_by_prefix(
        &self,
        namespace: &str,
        dedup_key_prefix: &str,
    ) -> Result<Option<String>, StorageError> {
        let upper = next_utf8_prefix(dedup_key_prefix);

        let conn = self.lock_conn()?;
        let mut matches = Vec::with_capacity(2);
        if let Some(upper_bound) = upper {
            let mut stmt = conn.prepare(LOOKUP_PREFIX_BOUNDED_SQL)?;
            let rows = stmt
                .query_map(params![namespace, dedup_key_prefix, upper_bound], |row| {
                    row.get::<_, String>(0)
                })?;
            for item in rows {
                matches.push(item?);
            }
        } else {
            let mut stmt = conn.prepare(LOOKUP_PREFIX_UNBOUNDED_SQL)?;
            let rows = stmt.query_map(params![namespace, dedup_key_prefix], |row| {
                row.get::<_, String>(0)
            })?;
            for item in rows {
                matches.push(item?);
            }
        }
        if matches.len() == 1 {
            Ok(matches.into_iter().next())
        } else {
            Ok(None)
        }
    }

    fn reset_namespace(&self, namespace: &str) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM ledger_entries WHERE namespace = ?1",
            params![namespace],
        )?;
        Ok(())
    }

    fn record_run(&self, run: &RunRecord) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO runs (
                id, tool_id, workflow_id, kind, dry_run, started_at, finished_at, duration_ms,
                total_rows, ok_count, failed_count, skipped_count,
                aborted, abort_reason, run_dir, has_results_xlsx, has_failed_rows_xlsx
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8,
                ?9, ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17
            )
            ON CONFLICT(id) DO UPDATE SET
                tool_id = excluded.tool_id,
                workflow_id = excluded.workflow_id,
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
                run.tool_id,
                run.workflow_id,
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
            "SELECT id, tool_id, workflow_id, kind, dry_run, started_at, finished_at, duration_ms,
                    total_rows, ok_count, failed_count, skipped_count,
                    aborted, abort_reason, run_dir, has_results_xlsx, has_failed_rows_xlsx
             FROM runs",
        );

        let mut clauses: Vec<String> = Vec::new();
        let mut args: Vec<SqlValue> = Vec::new();

        if let Some(tool_id) = &filter.tool_id {
            clauses.push(format!("tool_id = ?{}", args.len() + 1));
            args.push(SqlValue::Text(tool_id.clone()));
        }
        if let Some(workflow_id) = &filter.workflow_id {
            clauses.push(format!("workflow_id = ?{}", args.len() + 1));
            args.push(SqlValue::Text(workflow_id.clone()));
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
                tool_id: row.get(1)?,
                workflow_id: row.get(2)?,
                kind: row.get(3)?,
                dry_run: row.get::<_, i64>(4)? != 0,
                started_at: row.get(5)?,
                finished_at: row.get(6)?,
                duration_ms: row.get(7)?,
                total_rows: row.get(8)?,
                ok_count: row.get(9)?,
                failed_count: row.get(10)?,
                skipped_count: row.get(11)?,
                aborted: row.get::<_, i64>(12)? != 0,
                abort_reason: row.get(13)?,
                run_dir: row.get(14)?,
                has_results_xlsx: row.get::<_, i64>(15)? != 0,
                has_failed_rows_xlsx: row.get::<_, i64>(16)? != 0,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    fn list_presets(&self, namespace: &str) -> Result<Vec<ExportPreset>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, namespace, name, fields_json, updated_at
             FROM export_presets
             WHERE namespace = ?1
             ORDER BY updated_at DESC, name ASC",
        )?;
        let rows = stmt.query_map(params![namespace], |row| {
            Ok(ExportPreset {
                id: row.get(0)?,
                namespace: row.get(1)?,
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
            "INSERT INTO export_presets (id, namespace, name, fields_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                 namespace = excluded.namespace,
                 name = excluded.name,
                 fields_json = excluded.fields_json,
                 updated_at = excluded.updated_at",
            params![
                preset.id,
                preset.namespace,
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

    fn get_catalog(
        &self,
        namespace: &str,
        catalog_key: &str,
    ) -> Result<Option<CachedCatalog>, StorageError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT namespace, catalog_key, items_json, fetched_at
                 FROM catalog_cache
                 WHERE namespace = ?1 AND catalog_key = ?2",
                params![namespace, catalog_key],
                |row| {
                    Ok(CachedCatalog {
                        namespace: row.get(0)?,
                        catalog_key: row.get(1)?,
                        items_json: row.get(2)?,
                        fetched_at: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    fn upsert_catalog(
        &self,
        namespace: &str,
        catalog_key: &str,
        items_json: &str,
        fetched_at: &str,
    ) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO catalog_cache (namespace, catalog_key, items_json, fetched_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(namespace, catalog_key) DO UPDATE SET
                 items_json = excluded.items_json,
                 fetched_at = excluded.fetched_at",
            params![namespace, catalog_key, items_json, fetched_at],
        )?;
        Ok(())
    }

    fn list_catalogs(&self, namespace: &str) -> Result<Vec<CachedCatalog>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT namespace, catalog_key, items_json, fetched_at
             FROM catalog_cache
             WHERE namespace = ?1
             ORDER BY catalog_key ASC",
        )?;
        let rows = stmt.query_map(params![namespace], |row| {
            Ok(CachedCatalog {
                namespace: row.get(0)?,
                catalog_key: row.get(1)?,
                items_json: row.get(2)?,
                fetched_at: row.get(3)?,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    fn count_catalogs_for_tool(&self, tool_id: &str) -> Result<usize, StorageError> {
        let conn = self.lock_conn()?;
        let pattern = tool_catalog_like_pattern(tool_id);
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM catalog_cache
             WHERE namespace = ?1 OR namespace LIKE ?2 ESCAPE '\\'",
            params![tool_id, pattern],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    fn delete_catalogs_for_tool(&self, tool_id: &str) -> Result<usize, StorageError> {
        let conn = self.lock_conn()?;
        let pattern = tool_catalog_like_pattern(tool_id);
        let deleted = conn.execute(
            "DELETE FROM catalog_cache
             WHERE namespace = ?1 OR namespace LIKE ?2 ESCAPE '\\'",
            params![tool_id, pattern],
        )?;
        Ok(deleted)
    }

    fn get_kv(&self, tool_id: &str, key: &str) -> Result<Option<ToolKvEntry>, StorageError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT tool_id, key, value_json, updated_at
                 FROM tool_kv
                 WHERE tool_id = ?1 AND key = ?2",
                params![tool_id, key],
                |row| {
                    Ok(ToolKvEntry {
                        tool_id: row.get(0)?,
                        key: row.get(1)?,
                        value_json: row.get(2)?,
                        updated_at: row.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    fn set_kv(
        &self,
        tool_id: &str,
        key: &str,
        value_json: &str,
        updated_at: &str,
    ) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO tool_kv (tool_id, key, value_json, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(tool_id, key) DO UPDATE SET
                 value_json = excluded.value_json,
                 updated_at = excluded.updated_at",
            params![tool_id, key, value_json, updated_at],
        )?;
        Ok(())
    }

    fn delete_kv(&self, tool_id: &str, key: &str) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM tool_kv WHERE tool_id = ?1 AND key = ?2",
            params![tool_id, key],
        )?;
        Ok(())
    }

    fn list_kv(&self, tool_id: &str) -> Result<Vec<ToolKvEntry>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT tool_id, key, value_json, updated_at
             FROM tool_kv
             WHERE tool_id = ?1
             ORDER BY key ASC",
        )?;
        let rows = stmt.query_map(params![tool_id], |row| {
            Ok(ToolKvEntry {
                tool_id: row.get(0)?,
                key: row.get(1)?,
                value_json: row.get(2)?,
                updated_at: row.get(3)?,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    fn count_tool_kv(&self, tool_id: &str) -> Result<usize, StorageError> {
        let conn = self.lock_conn()?;
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tool_kv WHERE tool_id = ?1",
            params![tool_id],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    fn clear_tool_kv(&self, tool_id: &str) -> Result<usize, StorageError> {
        let conn = self.lock_conn()?;
        let deleted = conn.execute("DELETE FROM tool_kv WHERE tool_id = ?1", params![tool_id])?;
        Ok(deleted)
    }

    fn get_tool_preference(&self, tool_id: &str) -> Result<Option<ToolPreference>, StorageError> {
        let conn = self.lock_conn()?;
        let row = conn
            .query_row(
                "SELECT tool_id, enabled, pinned, sort_order, updated_at
                 FROM tool_preferences
                 WHERE tool_id = ?1",
                params![tool_id],
                |row| {
                    Ok(ToolPreference {
                        tool_id: row.get(0)?,
                        enabled: row.get::<_, i64>(1)? != 0,
                        pinned: row.get::<_, i64>(2)? != 0,
                        sort_order: row.get(3)?,
                        updated_at: row.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    fn list_tool_preferences(&self) -> Result<Vec<ToolPreference>, StorageError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT tool_id, enabled, pinned, sort_order, updated_at
             FROM tool_preferences
             ORDER BY COALESCE(sort_order, 9223372036854775807) ASC, tool_id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(ToolPreference {
                tool_id: row.get(0)?,
                enabled: row.get::<_, i64>(1)? != 0,
                pinned: row.get::<_, i64>(2)? != 0,
                sort_order: row.get(3)?,
                updated_at: row.get(4)?,
            })
        })?;

        let mut out = Vec::new();
        for item in rows {
            out.push(item?);
        }
        Ok(out)
    }

    fn upsert_tool_preference(&self, pref: &ToolPreference) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO tool_preferences (tool_id, enabled, pinned, sort_order, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(tool_id) DO UPDATE SET
                 enabled = excluded.enabled,
                 pinned = excluded.pinned,
                 sort_order = excluded.sort_order,
                 updated_at = excluded.updated_at",
            params![
                pref.tool_id,
                i64::from(pref.enabled),
                i64::from(pref.pinned),
                pref.sort_order,
                pref.updated_at,
            ],
        )?;
        Ok(())
    }

    fn upsert_tool_preferences_batch(&self, prefs: &[ToolPreference]) -> Result<(), StorageError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO tool_preferences (tool_id, enabled, pinned, sort_order, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(tool_id) DO UPDATE SET
                     enabled = excluded.enabled,
                     pinned = excluded.pinned,
                     sort_order = excluded.sort_order,
                     updated_at = excluded.updated_at",
            )?;
            for pref in prefs {
                stmt.execute(params![
                    pref.tool_id,
                    i64::from(pref.enabled),
                    i64::from(pref.pinned),
                    pref.sort_order,
                    pref.updated_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn delete_tool_preference(&self, tool_id: &str) -> Result<(), StorageError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM tool_preferences WHERE tool_id = ?1",
            params![tool_id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::next_utf8_prefix;

    #[test]
    fn next_utf8_prefix_handles_ascii_multibyte_surrogate_and_max_boundaries() {
        assert_eq!(next_utf8_prefix(""), None);
        assert_eq!(next_utf8_prefix("\u{10FFFF}"), None);
        assert_eq!(next_utf8_prefix("\u{10FFFF}\u{10FFFF}"), None);

        assert_eq!(next_utf8_prefix("abc").as_deref(), Some("abd"));
        assert_eq!(
            next_utf8_prefix("079090001234|").as_deref(),
            Some("079090001234}")
        );

        // UTF-8 byte-length transitions
        assert_eq!(next_utf8_prefix("\u{007F}").as_deref(), Some("\u{0080}"));
        assert_eq!(next_utf8_prefix("a\u{07FF}").as_deref(), Some("a\u{0800}"));
        assert_eq!(next_utf8_prefix("a\u{FFFF}").as_deref(), Some("a\u{10000}"));

        // Surrogate range 0xD800..=0xDFFF must be skipped
        assert_eq!(next_utf8_prefix("\u{D7FF}").as_deref(), Some("\u{E000}"));
        assert_eq!(
            next_utf8_prefix("x\u{D7FF}\u{10FFFF}").as_deref(),
            Some("x\u{E000}")
        );

        // Multibyte Vietnamese UTF-8 (Ệ = U+1EC6, ệ = U+1EC7)
        assert_eq!(
            next_utf8_prefix("Phạm Thị Ệ").as_deref(),
            Some("Phạm Thị ệ")
        );

        // Trailing char::MAX carry-over
        assert_eq!(next_utf8_prefix("a\u{10FFFF}").as_deref(), Some("b"));
        assert_eq!(
            next_utf8_prefix("a\u{10FFFF}\u{10FFFF}").as_deref(),
            Some("b")
        );
        assert_eq!(
            next_utf8_prefix("h\u{10FFFE}").as_deref(),
            Some("h\u{10FFFF}")
        );
    }

    #[test]
    fn next_utf8_prefix_range_matches_starts_with_exactly() {
        let prefixes = [
            "",
            "a",
            "a\u{10FFFF}",
            "a\u{10FFFF}\u{10FFFF}",
            "s\u{D7FF}",
            "s\u{D7FF}\u{10FFFF}",
            "k\u{007F}",
            "k\u{07FF}",
            "k\u{FFFF}",
            "Phạm Thị Ệ",
            "\u{10FFFF}",
            "\u{10FFFF}\u{10FFFF}",
        ];
        let candidates = [
            "",
            "a",
            "a\u{0000}",
            "a\u{10FFFE}",
            "a\u{10FFFF}",
            "a\u{10FFFF}x",
            "a\u{10FFFF}\u{10FFFF}",
            "a\u{10FFFF}\u{10FFFF}x",
            "b",
            "k\u{007F}",
            "k\u{007F}z",
            "k\u{0080}",
            "k\u{07FF}z",
            "k\u{0800}",
            "k\u{FFFF}z",
            "k\u{10000}",
            "s\u{D7FE}",
            "s\u{D7FF}",
            "s\u{D7FF}x",
            "s\u{D7FF}\u{10FFFF}",
            "s\u{D7FF}\u{10FFFF}x",
            "s\u{E000}",
            "Phạm Thị Ệ",
            "Phạm Thị Ệ|1",
            "Phạm Thị ệ",
            "\u{10FFFE}",
            "\u{10FFFF}",
            "\u{10FFFF}a",
            "\u{10FFFF}\u{10FFFF}",
            "\u{10FFFF}\u{10FFFF}a",
        ];

        for prefix in prefixes {
            let upper = next_utf8_prefix(prefix);
            for candidate in candidates {
                let in_range = match upper.as_deref() {
                    Some(hi) => {
                        candidate.as_bytes() >= prefix.as_bytes()
                            && candidate.as_bytes() < hi.as_bytes()
                    }
                    None => candidate.as_bytes() >= prefix.as_bytes(),
                };
                assert_eq!(
                    in_range,
                    candidate.starts_with(prefix),
                    "mismatch for prefix={prefix:?}, upper={upper:?}, candidate={candidate:?}"
                );
            }
        }
    }
}
