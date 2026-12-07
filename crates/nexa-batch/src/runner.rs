//! Generic batch job runner: lock -> read -> coerce -> ledger -> prepare -> dry-run/send -> report -> history.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use nexa_platform::api::client::LogCallback;
use nexa_platform::api::transport::DynTransport;
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::{LogEvent, LogLevel, MessageCode, Msg, RowStatus, render_en};
use nexa_platform::http::HttpThrottleConfig;
use nexa_platform::lock::RunLock;
use nexa_platform::storage::{
    LedgerState, PENDING_ERR_API_ERROR, PENDING_ERR_AUTH_EXPIRED, PENDING_ERR_CANCELLED,
    PENDING_ERR_HTTP_4XX, PENDING_ERR_IN_FLIGHT, PENDING_ERR_RATE_LIMITED,
    PENDING_ERR_UNCERTAIN_5XX, PENDING_ERR_UNCERTAIN_NON_JSON, PENDING_ERR_UNCERTAIN_TRANSPORT,
    RunRecord, StateStore, ledger_namespace,
};
use nexa_tabular::excel::coerce::coerce_row;
use nexa_tabular::excel::reader;
use nexa_tabular::mapping::MappingConfig;
use nexa_tabular::schema::RecordSchema;

use crate::mode::ExecutionMode;
use crate::operation::{BatchMode, BatchOperation, PreparedRow};
use crate::report::{
    ReportContext, ReportSink, default_report_sinks, new_run_dir, run_id_from_dir,
    write_all_reports_best_effort,
};

const REQUEST_OVERHEAD_S: f64 = 0.8;
const REQUESTS_PER_ROW: f64 = 2.0;

pub type ProgressCallback = Arc<dyn Fn(usize, usize) + Send + Sync>;
pub type RowCallback = Arc<dyn Fn(RowResult) + Send + Sync>;

/// UI-free progress, row, and log callbacks supplied by CLI or GUI callers.
#[derive(Clone)]
pub struct Callbacks {
    pub on_progress: ProgressCallback,
    pub on_row: RowCallback,
    pub on_log: LogCallback,
}

impl Default for Callbacks {
    fn default() -> Self {
        Self {
            on_progress: Arc::new(|_, _| {}),
            on_row: Arc::new(|_| {}),
            on_log: Arc::new(|_| {}),
        }
    }
}

/// Configuration for a single [`BatchRunner`] execution.
#[derive(Clone)]
pub struct RunOptions {
    pub input_path: PathBuf,
    pub mapping: MappingConfig,
    pub mode: ExecutionMode,
    pub limit: Option<usize>,
    pub settings: AppSettings,
    pub throttle: HttpThrottleConfig,
    pub retry_pending: bool,
    pub reset_ledger: bool,
    pub cancel: CancellationToken,
    /// Optional decoded JWT `exp` claim (Unix seconds) used for pre-flight expiry warning.
    pub token_exp_unix: Option<i64>,
}

impl fmt::Debug for RunOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunOptions")
            .field("input_path", &self.input_path)
            .field("dry_run", &self.mode.is_dry_run())
            .field("limit", &self.limit)
            .field("retry_pending", &self.retry_pending)
            .field("reset_ledger", &self.reset_ledger)
            .finish()
    }
}

/// Stable `SCREAMING_SNAKE_CASE` wire/CSV token for a [`RowStatus`].
pub fn status_token(status: RowStatus) -> &'static str {
    match status {
        RowStatus::Created => "CREATED",
        RowStatus::Updated => "UPDATED",
        RowStatus::Deleted => "DELETED",
        RowStatus::DryRunOk => "DRY_RUN_OK",
        RowStatus::SkippedAlready => "SKIPPED_ALREADY",
        RowStatus::PendingVerify => "PENDING_VERIFY",
        RowStatus::Invalid => "INVALID",
        RowStatus::NoPatient => "NO_PATIENT",
        RowStatus::MultiMatch => "MULTI_MATCH",
        RowStatus::Failed => "FAILED",
        RowStatus::AuthExpired => "AUTH_EXPIRED",
        RowStatus::RateLimited => "RATE_LIMITED",
    }
}

/// Returns `true` when `status` counts as a failed/uncompleted row for `failed_rows.xlsx`
/// and `RunSummary::failed_count`.
pub fn is_failed_status(status: RowStatus) -> bool {
    matches!(
        status,
        RowStatus::Failed
            | RowStatus::NoPatient
            | RowStatus::MultiMatch
            | RowStatus::Invalid
            | RowStatus::PendingVerify
            | RowStatus::AuthExpired
            | RowStatus::RateLimited
    )
}

/// Outcome recorded for a single processed Excel row.
#[derive(Debug, Clone, PartialEq)]
pub struct RowResult {
    pub row_index: usize,
    pub identifier: Option<String>,
    pub status: RowStatus,
    pub patient_id: Option<Value>,
    pub record_id: Option<Value>,
    pub msgs: Vec<Msg>,
    pub warnings: Vec<Msg>,
    /// ISO-8601 local timestamp (`YYYY-MM-DDTHH:MM:SS`), stamped by the runner on emit.
    pub timestamp: String,
}

pub type RowOutcome = RowResult;

impl RowResult {
    pub fn new(row_index: usize, identifier: Option<String>, status: RowStatus) -> Self {
        Self {
            row_index,
            identifier,
            status,
            patient_id: None,
            record_id: None,
            msgs: Vec::new(),
            warnings: Vec::new(),
            timestamp: String::new(),
        }
    }

    /// English rendering of `msgs`, joined by `"; "` for CLI output and reports.
    pub fn message(&self) -> String {
        self.msgs
            .iter()
            .map(render_en)
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// English renderings of `warnings` for CLI output and reports.
    pub fn warning_texts(&self) -> Vec<String> {
        self.warnings.iter().map(render_en).collect()
    }
}

/// Aggregate summary counts and abort status for a batch run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunSummary {
    pub total: usize,
    pub counts: HashMap<RowStatus, usize>,
    pub run_dir: PathBuf,
    pub aborted: bool,
    pub abort_reason: String,
}

impl RunSummary {
    pub fn count(&self, status: RowStatus) -> usize {
        self.counts.get(&status).copied().unwrap_or(0)
    }

    pub fn created(&self) -> usize {
        self.count(RowStatus::Created)
    }

    pub fn updated(&self) -> usize {
        self.count(RowStatus::Updated)
    }

    pub fn deleted(&self) -> usize {
        self.count(RowStatus::Deleted)
    }

    pub fn ok_count(&self) -> usize {
        [
            RowStatus::Created,
            RowStatus::Updated,
            RowStatus::Deleted,
            RowStatus::DryRunOk,
        ]
        .into_iter()
        .map(|s| self.count(s))
        .sum()
    }

    pub fn skipped_count(&self) -> usize {
        self.count(RowStatus::SkippedAlready)
    }

    pub fn failed_count(&self) -> usize {
        [
            RowStatus::Failed,
            RowStatus::NoPatient,
            RowStatus::MultiMatch,
            RowStatus::Invalid,
            RowStatus::PendingVerify,
            RowStatus::AuthExpired,
            RowStatus::RateLimited,
        ]
        .into_iter()
        .map(|s| self.count(s))
        .sum()
    }

    pub fn failed(&self) -> usize {
        self.failed_count()
    }
}

/// Complete batch run output including persisted artifact flags and row results.
#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub run_id: String,
    pub tool_id: String,
    pub workflow_id: String,
    pub mode: BatchMode,
    pub dry_run: bool,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    pub summary: RunSummary,
    pub results: Vec<RowResult>,
    pub run_dir: PathBuf,
    pub has_results_xlsx: bool,
    pub has_failed_rows_xlsx: bool,
}

/// Rough upper bound on batch duration in seconds.
pub fn estimate_batch_seconds(rows: usize, throttle: &HttpThrottleConfig) -> f64 {
    let per_request = throttle.request_delay + throttle.jitter / 2.0 + REQUEST_OVERHEAD_S;
    (rows as f64) * REQUESTS_PER_ROW * per_request
}

/// Return `LogTokenShort` when `exp_unix` will likely expire before `rows` finish, else `None`.
pub fn token_expiry_warning_from_exp(
    exp_unix: i64,
    rows: usize,
    throttle: &HttpThrottleConfig,
    now_unix: Option<f64>,
) -> Option<Msg> {
    if rows == 0 {
        return None;
    }
    let now = now_unix.unwrap_or_else(now_unix_secs);
    let remaining = (exp_unix as f64) - now;
    let needed = estimate_batch_seconds(rows, throttle);
    if remaining >= needed {
        return None;
    }
    Some(
        Msg::new(MessageCode::LogTokenShort)
            .with("needed", format!("{:.0}", needed / 60.0))
            .with("left", format!("{:.0}", remaining.max(0.0) / 60.0)),
    )
}

fn pending_error_code(error: &NexaError) -> &'static str {
    match error {
        NexaError::BatchCancelled => PENDING_ERR_CANCELLED,
        NexaError::AuthExpired(_) => PENDING_ERR_AUTH_EXPIRED,
        NexaError::RateLimited(_) => PENDING_ERR_RATE_LIMITED,
        NexaError::UncertainOutcome { message, .. } if message.starts_with("HTTP 5") => {
            PENDING_ERR_UNCERTAIN_5XX
        }
        NexaError::UncertainOutcome { message, .. }
            if ["JSON", "HTML", "content-type"]
                .iter()
                .any(|marker| message.contains(marker)) =>
        {
            PENDING_ERR_UNCERTAIN_NON_JSON
        }
        NexaError::UncertainOutcome { .. } => PENDING_ERR_UNCERTAIN_TRANSPORT,
        NexaError::ApiError {
            status: Some(400..=499),
            ..
        } => PENDING_ERR_HTTP_4XX,
        _ => PENDING_ERR_API_ERROR,
    }
}

fn now_unix_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn log_warn(cb: &Callbacks, msg: Msg) {
    (cb.on_log)(LogEvent {
        code: Some(msg.code),
        params: msg.params,
        detail: msg.detail,
        level: LogLevel::Warning,
    });
}

fn passthrough_result(
    row_index: usize,
    identifier: Option<String>,
    status: RowStatus,
    detail: impl Into<String>,
    warnings: Vec<Msg>,
) -> RowResult {
    let mut o = RowResult::new(row_index, identifier, status);
    o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(detail)];
    o.warnings = warnings;
    o
}

fn write_json_pretty(path: &Path, val: &Value) -> Result<(), NexaError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(val)?;
    fs::write(path, text.as_bytes())?;
    Ok(())
}

fn value_to_id_str(val: Option<&Value>) -> Option<String> {
    match val {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::Bool(b)) => Some(b.to_string()),
        Some(other) => Some(other.to_string()),
    }
}

fn id_str_to_value(raw: String) -> Value {
    let is_clean_int = !raw.is_empty()
        && raw.bytes().all(|b| b.is_ascii_digit())
        && (!raw.starts_with('0') || raw == "0");
    if is_clean_int && let Ok(n) = raw.parse::<i64>() {
        return Value::Number(n.into());
    }
    Value::String(raw)
}

/// Validate that an auxiliary artifact path stays strictly relative to `run_dir`.
///
/// Rejects empty paths, traversal (`..`), rooted/UNC paths (`/` or `\`), Windows drive
/// prefixes (e.g. `C:foo`, `C:\foo`), NUL bytes, and paths without any normal component.
pub fn sanitize_artifact_relpath(raw: &str) -> Option<&Path> {
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    if raw.starts_with('/') || raw.starts_with('\\') {
        return None;
    }
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return None;
    }
    if raw.split(['/', '\\']).any(|seg| seg == "..") {
        return None;
    }

    let p = Path::new(raw);
    let mut has_normal = false;
    for c in p.components() {
        match c {
            std::path::Component::Normal(_) => has_normal = true,
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    if !has_normal {
        return None;
    }
    Some(p)
}

fn emit_logs_and_artifacts(prepared: &PreparedRow, run_dir: &Path, cb: &Callbacks) {
    for ev in &prepared.logs {
        (cb.on_log)(ev.clone());
    }
    for (rel, val) in &prepared.artifacts {
        if let Some(rel_path) = sanitize_artifact_relpath(rel) {
            if let Err(err) = write_json_pretty(&run_dir.join(rel_path), val) {
                tracing::warn!(error = %err, artifact = %rel, "failed to write row artifact");
            }
        } else {
            tracing::warn!(artifact = %rel, "ignoring unsafe artifact path");
        }
    }
}

/// Orchestrates locked batch runs over [`BatchOperation`], [`StateStore`], and [`ReportSink`]s.
pub struct BatchRunner;

impl BatchRunner {
    /// Execute a batch using the default report sinks (`Csv`, `Xlsx`, `FailedRows`, `EventLog`, `RunMeta`).
    pub async fn run(
        op: &mut dyn BatchOperation,
        schema: &dyn RecordSchema,
        transport: DynTransport<'_>,
        store: &dyn StateStore,
        opts: &RunOptions,
        callbacks: &Callbacks,
    ) -> Result<RunOutcome, NexaError> {
        let sinks = default_report_sinks();
        Self::run_with_sinks(op, schema, transport, store, opts, callbacks, &sinks).await
    }

    /// Execute a batch with an explicit slice of [`ReportSink`] implementations.
    pub async fn run_with_sinks(
        op: &mut dyn BatchOperation,
        schema: &dyn RecordSchema,
        transport: DynTransport<'_>,
        store: &dyn StateStore,
        opts: &RunOptions,
        callbacks: &Callbacks,
        sinks: &[Box<dyn ReportSink>],
    ) -> Result<RunOutcome, NexaError> {
        let tool_id = op.tool_id();
        let workflow_id = op.workflow_id();
        let _lock = RunLock::acquire_for_tool(&opts.settings, tool_id)?;

        if let Some(pref) = store.get_tool_preference(tool_id)?
            && !pref.enabled
        {
            return Err(NexaError::ToolDisabled {
                tool_id: tool_id.to_string(),
            });
        }

        let mut raw_rows = reader::read_rows(
            &opts.input_path,
            &opts.mapping,
            Some(|m: Msg| log_warn(callbacks, m)),
        )?;
        if let Some(lim) = opts.limit {
            raw_rows.truncate(lim);
        }
        let total = raw_rows.len();
        let dry_run = opts.mode.is_dry_run();
        op.set_execution_mode(dry_run);
        let mode = op.mode();
        let uses_ledger = op.uses_ledger();
        let namespace = ledger_namespace(tool_id, workflow_id);

        if opts.reset_ledger && uses_ledger {
            store.reset_namespace(&namespace)?;
        }

        if !dry_run
            && let Some(exp) = opts.token_exp_unix
            && let Some(expiry_msg) =
                token_expiry_warning_from_exp(exp, total, &opts.throttle, None)
        {
            log_warn(callbacks, expiry_msg);
        }

        let out_base = opts.settings.tool_output_dir(tool_id)?;
        let run_dir = new_run_dir(&out_base, dry_run)?;
        let run_id = format!("{tool_id}-{}", run_id_from_dir(&run_dir));
        let payloads_dir = run_dir.join("payloads");

        let started_at = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let t0 = Instant::now();

        let mut results: Vec<RowResult> = Vec::new();
        let mut counts: HashMap<RowStatus, usize> = HashMap::new();
        let mut aborted = false;
        let mut abort_reason = String::new();

        let emit = |mut res: RowResult,
                    results: &mut Vec<RowResult>,
                    counts: &mut HashMap<RowStatus, usize>| {
            res.timestamp = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
            *counts.entry(res.status).or_insert(0) += 1;
            results.push(res.clone());
            (callbacks.on_row)(res);
        };

        for (idx, row) in raw_rows.iter().enumerate() {
            if opts.cancel.is_cancelled() || transport.is_cancelled() {
                aborted = true;
                abort_reason = "cancelled by user".to_string();
                break;
            }
            (callbacks.on_progress)(idx, total);

            let coerced = coerce_row(row, &opts.mapping, schema);
            let identifier = coerced.identifier();

            if !coerced.ok() {
                let mut r = RowResult::new(row.row_index, identifier, RowStatus::Invalid);
                r.msgs = coerced.errors;
                r.warnings = coerced.warnings;
                emit(r, &mut results, &mut counts);
                continue;
            }

            let row_dedup_key = if uses_ledger {
                let key = op.dedup_key(row);
                match store.get_state(&namespace, &key)? {
                    Some(LedgerState::Done) => {
                        let rid = store
                            .lookup_record_id(&namespace, &key)?
                            .map(id_str_to_value);
                        let mut r =
                            RowResult::new(row.row_index, identifier, RowStatus::SkippedAlready);
                        r.record_id = rid;
                        r.msgs = vec![Msg::new(MessageCode::RowAlreadyProcessed)];
                        r.warnings = coerced.warnings;
                        emit(r, &mut results, &mut counts);
                        continue;
                    }
                    Some(LedgerState::Pending) if !opts.retry_pending => {
                        let mut r =
                            RowResult::new(row.row_index, identifier, RowStatus::PendingVerify);
                        r.msgs = vec![Msg::new(MessageCode::RowPendingVerify)];
                        r.warnings = coerced.warnings;
                        emit(r, &mut results, &mut counts);
                        continue;
                    }
                    _ => Some(key),
                }
            } else {
                None
            };

            let prepared = match op.prepare_row(&coerced, transport).await {
                Ok(p) => p,
                Err(NexaError::BatchCancelled) => {
                    aborted = true;
                    abort_reason = "cancelled by user".to_string();
                    break;
                }
                Err(NexaError::AuthExpired(msg)) => {
                    emit(
                        passthrough_result(
                            row.row_index,
                            identifier,
                            RowStatus::AuthExpired,
                            &msg,
                            coerced.warnings,
                        ),
                        &mut results,
                        &mut counts,
                    );
                    aborted = true;
                    abort_reason = msg;
                    break;
                }
                Err(NexaError::RateLimited(msg)) => {
                    emit(
                        passthrough_result(
                            row.row_index,
                            identifier,
                            RowStatus::RateLimited,
                            &msg,
                            coerced.warnings,
                        ),
                        &mut results,
                        &mut counts,
                    );
                    aborted = true;
                    abort_reason = msg;
                    break;
                }
                Err(NexaError::PatientNotFound { message, msg }) => {
                    let mut r = RowResult::new(row.row_index, identifier, RowStatus::NoPatient);
                    r.msgs = vec![msg.unwrap_or_else(|| {
                        Msg::new(MessageCode::Passthrough).with_detail(message)
                    })];
                    r.warnings = coerced.warnings;
                    emit(r, &mut results, &mut counts);
                    continue;
                }
                Err(NexaError::UnverifiedPatientMatch { message, msg }) => {
                    let mut r = RowResult::new(row.row_index, identifier, RowStatus::Failed);
                    r.msgs = vec![msg.unwrap_or_else(|| {
                        Msg::new(MessageCode::Passthrough).with_detail(message)
                    })];
                    r.warnings = coerced.warnings;
                    emit(r, &mut results, &mut counts);
                    continue;
                }
                Err(NexaError::MultiMatch { message, msg, .. }) => {
                    let mut r = RowResult::new(row.row_index, identifier, RowStatus::MultiMatch);
                    r.msgs = vec![msg.unwrap_or_else(|| {
                        Msg::new(MessageCode::Passthrough).with_detail(message)
                    })];
                    r.warnings = coerced.warnings;
                    emit(r, &mut results, &mut counts);
                    continue;
                }
                Err(NexaError::PayloadInvalid { msg, .. }) => {
                    let mut r = RowResult::new(row.row_index, identifier, RowStatus::Invalid);
                    r.msgs = vec![msg];
                    r.warnings = coerced.warnings;
                    emit(r, &mut results, &mut counts);
                    continue;
                }
                Err(other) => {
                    emit(
                        passthrough_result(
                            row.row_index,
                            identifier,
                            RowStatus::Failed,
                            other.to_string(),
                            coerced.warnings,
                        ),
                        &mut results,
                        &mut counts,
                    );
                    continue;
                }
            };

            emit_logs_and_artifacts(&prepared, &run_dir, callbacks);

            if let Some(early) = prepared.early_outcome {
                let mut warnings = coerced.warnings;
                warnings.extend(prepared.warnings);
                warnings.extend(early.warnings);
                let mut r = RowResult::new(
                    row.row_index,
                    prepared.identifier.or(identifier),
                    early.status,
                );
                r.patient_id = prepared.patient_id;
                r.record_id = prepared.record_id;
                r.msgs = early.msgs;
                r.warnings = warnings;
                emit(r, &mut results, &mut counts);
                continue;
            }

            let row_ident = prepared.identifier.clone().or(identifier);
            let mut combined_warnings = coerced.warnings;
            combined_warnings.extend(prepared.warnings.clone());

            match &opts.mode {
                ExecutionMode::DryRun => {
                    let payload_path = payloads_dir.join(format!("row_{}.json", row.row_index));
                    write_json_pretty(&payload_path, &prepared.payload)?;

                    let mut r = RowResult::new(row.row_index, row_ident, RowStatus::DryRunOk);
                    r.patient_id = prepared.patient_id;
                    r.record_id = prepared.record_id;
                    r.msgs = vec![Msg::new(MessageCode::RowDryRun).with("who", prepared.who)];
                    r.warnings = combined_warnings;
                    emit(r, &mut results, &mut counts);
                }
                ExecutionMode::Live(_) => {
                    let ledger_key = if uses_ledger {
                        let key = if prepared.dedup_key.is_empty() {
                            row_dedup_key.unwrap_or_default()
                        } else {
                            prepared.dedup_key.clone()
                        };
                        store.mark_pending_with_meta(
                            &namespace,
                            &key,
                            Some(&run_id),
                            Some(PENDING_ERR_IN_FLIGHT),
                            now_unix_secs(),
                        )?;
                        Some(key)
                    } else {
                        None
                    };

                    let send_result = op.execute_send(&prepared, transport).await;
                    if let (Err(error), Some(key)) = (&send_result, &ledger_key) {
                        // Pending was already committed before the send. Diagnostics are best effort.
                        let _ = store.record_pending_outcome(
                            &namespace,
                            key,
                            Some(&run_id),
                            pending_error_code(error),
                            now_unix_secs(),
                        );
                    }
                    let send_outcome = match send_result {
                        Ok(outcome) => outcome,
                        Err(NexaError::BatchCancelled) => {
                            aborted = true;
                            abort_reason = "cancelled by user".to_string();
                            break;
                        }
                        Err(NexaError::AuthExpired(msg)) => {
                            emit(
                                passthrough_result(
                                    row.row_index,
                                    row_ident,
                                    RowStatus::AuthExpired,
                                    &msg,
                                    combined_warnings,
                                ),
                                &mut results,
                                &mut counts,
                            );
                            aborted = true;
                            abort_reason = msg;
                            break;
                        }
                        Err(NexaError::RateLimited(msg)) => {
                            emit(
                                passthrough_result(
                                    row.row_index,
                                    row_ident,
                                    RowStatus::RateLimited,
                                    &msg,
                                    combined_warnings,
                                ),
                                &mut results,
                                &mut counts,
                            );
                            aborted = true;
                            abort_reason = msg;
                            break;
                        }
                        Err(NexaError::UncertainOutcome { message, msg }) => {
                            let mut r =
                                RowResult::new(row.row_index, row_ident, RowStatus::PendingVerify);
                            r.patient_id = prepared.patient_id;
                            r.record_id = prepared.record_id;
                            r.msgs = vec![msg.unwrap_or_else(|| {
                                Msg::new(MessageCode::RowPendingVerify).with_detail(message)
                            })];
                            r.warnings = combined_warnings;
                            emit(r, &mut results, &mut counts);
                            continue;
                        }
                        Err(err) => {
                            let mut r = RowResult::new(row.row_index, row_ident, RowStatus::Failed);
                            r.patient_id = prepared.patient_id;
                            r.record_id = prepared.record_id;
                            r.msgs = vec![
                                Msg::new(MessageCode::Passthrough).with_detail(err.to_string()),
                            ];
                            r.warnings = combined_warnings;
                            emit(r, &mut results, &mut counts);
                            continue;
                        }
                    };

                    for ev in &send_outcome.logs {
                        (callbacks.on_log)(ev.clone());
                    }

                    let patient_id = send_outcome.patient_id.or(prepared.patient_id);
                    let record_id = send_outcome.record_id.or(prepared.record_id);
                    let who = send_outcome.who.unwrap_or(prepared.who);
                    combined_warnings.extend(send_outcome.warnings);

                    if let Some(ref key) = ledger_key {
                        let pid_str = value_to_id_str(patient_id.as_ref());
                        let rid_str = value_to_id_str(record_id.as_ref());
                        store.mark_done(
                            &namespace,
                            key,
                            pid_str.as_deref(),
                            rid_str.as_deref(),
                            now_unix_secs(),
                        )?;
                    }

                    let (success_status, success_code) = match mode {
                        BatchMode::Create => (RowStatus::Created, MessageCode::RowCreated),
                        BatchMode::Update => (RowStatus::Updated, MessageCode::RowUpdated),
                        BatchMode::Delete => (RowStatus::Deleted, MessageCode::RowDeleted),
                    };

                    let msgs = if send_outcome.msgs.is_empty() {
                        let mut msg = Msg::new(success_code).with("who", who);
                        if record_id.is_none() {
                            (callbacks.on_log)(
                                LogEvent::new(Some(MessageCode::LogNoRecordId))
                                    .with("row", row.row_index as u64)
                                    .with_level(LogLevel::Warning),
                            );
                            msg = msg.with("no_record_id", true);
                        }
                        vec![msg]
                    } else {
                        send_outcome.msgs
                    };

                    let mut r = RowResult::new(row.row_index, row_ident, success_status);
                    r.patient_id = patient_id;
                    r.record_id = record_id;
                    r.msgs = msgs;
                    r.warnings = combined_warnings;
                    emit(r, &mut results, &mut counts);
                }
            }
        }

        (callbacks.on_progress)(total, total);

        let duration_ms = t0.elapsed().as_millis() as u64;
        let finished_at = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();

        let summary = RunSummary {
            total,
            counts,
            run_dir: run_dir.clone(),
            aborted,
            abort_reason,
        };

        let ctx = ReportContext {
            tool_id,
            workflow_id,
            mode,
            dry_run,
            run_id: &run_id,
            run_dir: &run_dir,
            started_at: &started_at,
            duration_ms,
            summary: &summary,
            results: &results,
            raw_rows: &raw_rows,
            mapping: &opts.mapping,
        };
        let report_errors = write_all_reports_best_effort(&ctx, sinks);
        for err in &report_errors {
            tracing::warn!(error = %err, run_id = %run_id, "report sink failed");
            (callbacks.on_log)(
                LogEvent::new(Some(MessageCode::Passthrough))
                    .with_detail(format!("report sink error: {err}"))
                    .with_level(LogLevel::Warning),
            );
        }

        let has_results_xlsx = run_dir.join("results.xlsx").exists();
        let has_failed_rows_xlsx = run_dir.join("failed_rows.xlsx").exists();

        let run_record = RunRecord {
            id: run_id.clone(),
            tool_id: tool_id.to_string(),
            workflow_id: workflow_id.to_string(),
            kind: mode.as_kind_str().to_string(),
            dry_run,
            started_at: started_at.clone(),
            finished_at: Some(finished_at.clone()),
            duration_ms: duration_ms as i64,
            total_rows: total as i64,
            ok_count: summary.ok_count() as i64,
            failed_count: summary.failed_count() as i64,
            skipped_count: summary.skipped_count() as i64,
            aborted: summary.aborted,
            abort_reason: summary.abort_reason.clone(),
            run_dir: run_dir.display().to_string(),
            has_results_xlsx,
            has_failed_rows_xlsx,
        };
        store.record_run(&run_record)?;

        Ok(RunOutcome {
            run_id,
            tool_id: tool_id.to_string(),
            workflow_id: workflow_id.to_string(),
            mode,
            dry_run,
            started_at,
            finished_at,
            duration_ms,
            summary,
            results,
            run_dir,
            has_results_xlsx,
            has_failed_rows_xlsx,
        })
    }
}
