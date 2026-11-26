//! Batch pipeline orchestrator: read rows -> coerce -> resolve/fetch -> build -> dry-run/send -> report.
//!
//! Mirrors `src/hssk/pipeline/runner.py`: holds [`RunLock`] for the entire batch, isolates per-row
//! failures while aborting cleanly on auth/rate-limit/cancellation, persists write-ahead `pending`
//! markers before `create`, and writes `results.{csv,xlsx}` + `events.jsonl` even on abort.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::Local;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::api::client::{ApiClient, LogCallback};
use crate::api::{exams, patients, records};
use crate::auth::{ProfileData, decode_exp, load_profile};
use crate::config::Settings;
use crate::errors::HsskError;
use crate::events::{LogEvent, LogLevel, MessageCode, Msg};
use crate::excel::coerce::{RowResult, coerce_row};
use crate::excel::reader;
use crate::mapping::MappingConfig;
use crate::payload::{builder, update_builder};
use crate::pipeline::ledger::Ledger;
use crate::pipeline::lock::RunLock;
use crate::pipeline::results::{RowOutcome, RunSummary, Status};
use crate::report;

const REQUEST_OVERHEAD_S: f64 = 0.8;
const REQUESTS_PER_ROW: f64 = 2.0;

pub type ProgressCallback = Arc<dyn Fn(usize, usize) + Send + Sync>;
pub type RowCallback = Arc<dyn Fn(RowOutcome) + Send + Sync>;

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

/// Configuration for a single `run`, `run_update`, or `run_delete` execution.
#[derive(Clone)]
pub struct RunOptions {
    pub input_path: PathBuf,
    pub mapping: MappingConfig,
    pub token: Zeroizing<String>,
    pub dry_run: bool,
    pub limit: Option<usize>,
    pub settings: Settings,
    pub ledger_override: Option<Ledger>,
    pub retry_pending: bool,
    pub cancel: CancellationToken,
}

impl fmt::Debug for RunOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunOptions")
            .field("input_path", &self.input_path)
            .field("dry_run", &self.dry_run)
            .field("limit", &self.limit)
            .field("retry_pending", &self.retry_pending)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// Rough upper bound on batch duration in seconds.
pub fn estimate_batch_seconds(rows: usize, settings: &Settings) -> f64 {
    let per_request = settings.request_delay + settings.jitter / 2.0 + REQUEST_OVERHEAD_S;
    (rows as f64) * REQUESTS_PER_ROW * per_request
}

/// Return `LOG_TOKEN_SHORT` when the JWT `exp` will likely expire before `rows` finish, else `None`.
pub fn token_expiry_warning(
    token: &str,
    rows: usize,
    settings: &Settings,
    now_unix: Option<f64>,
) -> Option<Msg> {
    let exp = decode_exp(token)? as f64;
    let now = now_unix.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    });
    let remaining = exp - now;
    let needed = estimate_batch_seconds(rows, settings);
    if remaining >= needed {
        return None;
    }
    Some(
        Msg::new(MessageCode::LogTokenShort)
            .with("needed", format!("{:.0}", needed / 60.0))
            .with("left", format!("{:.0}", remaining.max(0.0) / 60.0)),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatchMode {
    Create,
    Update,
    Delete,
}

enum SendAction {
    Create,
    Update,
    Delete(Value),
}

struct PreparedStep {
    payload: Value,
    patient_id: Option<Value>,
    who: String,
    success_status: Status,
    success_code: MessageCode,
    dryrun_record_id: Option<Value>,
    ledger_key: Option<String>,
    action: SendAction,
}

enum RowPrepResult {
    Done(RowOutcome),
    Proceed(PreparedStep),
}

fn passthrough_outcome(
    row_index: usize,
    identifier: Option<String>,
    status: Status,
    detail: impl Into<String>,
) -> RowOutcome {
    let mut o = RowOutcome::new(row_index, identifier, status);
    o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(detail)];
    o
}

fn log_warn(cb: &Callbacks, msg: Msg) {
    (cb.on_log)(LogEvent {
        code: Some(msg.code),
        params: msg.params,
        detail: msg.detail,
        level: LogLevel::Warning,
    });
}

fn extract_detail_meta(detail: &Value) -> (Option<Value>, String) {
    let container = detail
        .get("medicalRecordInfo")
        .and_then(Value::as_object)
        .or_else(|| detail.get("medicalRecords").and_then(Value::as_object))
        .or_else(|| detail.as_object());

    let Some(map) = container else {
        return (None, String::new());
    };

    let existing_facility_id = map
        .get("healthfacilitiesId")
        .filter(|v| !v.is_null())
        .cloned();
    let who = map
        .get("doctorName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (existing_facility_id, who)
}

fn write_json_pretty(path: &Path, val: &Value) -> Result<(), HsskError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(val)?;
    fs::write(path, text.as_bytes())?;
    Ok(())
}

struct CreatePrepCtx<'a> {
    opts: &'a RunOptions,
    ledger: &'a Ledger,
    payload_base: &'a Value,
    profile: Option<&'a ProfileData>,
}

async fn prepare_create_row(
    client: &mut ApiClient,
    row_index: usize,
    coerced: &RowResult,
    ctx: &CreatePrepCtx<'_>,
    raw_logger: &mut (dyn FnMut(&Value) + Send),
    drift_logger: &mut (dyn FnMut(&str, &str) + Send),
) -> Result<RowPrepResult, HsskError> {
    let identifier = coerced.identifier();
    let key = Ledger::make_key(identifier.as_deref(), coerced.exam_date().as_deref());

    if ctx.ledger.done(&key) {
        let mut o = RowOutcome::new(row_index, identifier, Status::SkippedAlready);
        o.record_id = ctx.ledger.record_id(&key).cloned();
        o.msgs = vec![Msg::new(MessageCode::RowAlreadyProcessed)];
        o.warnings = coerced.warnings.clone();
        return Ok(RowPrepResult::Done(o));
    }

    if !ctx.opts.retry_pending && ctx.ledger.pending(&key) {
        let mut o = RowOutcome::new(row_index, identifier, Status::PendingVerify);
        o.msgs = vec![Msg::new(MessageCode::RowPendingVerify)];
        o.warnings = coerced.warnings.clone();
        return Ok(RowPrepResult::Done(o));
    }

    let Some(ident_str) = identifier.as_deref() else {
        let mut o = RowOutcome::new(row_index, None, Status::Invalid);
        o.msgs = vec![Msg::new(MessageCode::RowIdBlank)];
        o.warnings = coerced.warnings.clone();
        return Ok(RowPrepResult::Done(o));
    };

    let mut drift_cb = |detail: &str| drift_logger(patients::SEARCH_PATH, detail);
    let resolved = match patients::resolve(
        client,
        ident_str,
        &ctx.opts.mapping.search,
        Some(raw_logger),
        Some(&mut drift_cb),
    )
    .await
    {
        Ok(r) => r,
        Err(
            err @ (HsskError::BatchCancelled
            | HsskError::AuthExpired(_)
            | HsskError::RateLimited(_)),
        ) => {
            return Err(err);
        }
        Err(HsskError::PatientNotFound { message, msg }) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::NoPatient);
            o.msgs = vec![
                msg.unwrap_or_else(|| Msg::new(MessageCode::Passthrough).with_detail(message)),
            ];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
        Err(HsskError::MultiMatch { message, msg, .. }) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::MultiMatch);
            o.msgs = vec![
                msg.unwrap_or_else(|| Msg::new(MessageCode::Passthrough).with_detail(message)),
            ];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
        Err(HsskError::ApiError { message, .. }) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Failed);
            o.msgs = vec![Msg::new(MessageCode::RowSearchFailed).with_detail(message)];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
        Err(other) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Failed);
            o.msgs = vec![Msg::new(MessageCode::RowSearchFailed).with_detail(other.to_string())];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
    };

    let pid = resolved.patient_id;
    let payload_res = builder::build(
        coerced,
        ctx.payload_base,
        pid.clone(),
        resolved.medical_identifier_code.as_deref(),
        ctx.profile,
    )
    .and_then(|p| {
        builder::ensure_facility_resolved(&p)?;
        Ok(p)
    });

    let payload = match payload_res {
        Ok(p) => p,
        Err(HsskError::PayloadInvalid { msg, .. }) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Invalid);
            o.patient_id = Some(pid);
            o.msgs = vec![msg];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
        Err(other) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Invalid);
            o.patient_id = Some(pid);
            o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(other.to_string())];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
    };

    Ok(RowPrepResult::Proceed(PreparedStep {
        payload,
        patient_id: Some(pid),
        who: resolved.fullname.unwrap_or_default(),
        success_status: Status::Created,
        success_code: MessageCode::RowCreated,
        dryrun_record_id: None,
        ledger_key: Some(key),
        action: SendAction::Create,
    }))
}

async fn prepare_update_row(
    client: &mut ApiClient,
    row_index: usize,
    coerced: &RowResult,
    opts: &RunOptions,
    payload_base: &Value,
    profile: Option<&ProfileData>,
    drift_logger: &mut (dyn FnMut(&str, &str) + Send),
) -> Result<RowPrepResult, HsskError> {
    let identifier = coerced.identifier();
    let Some(medical_record_id) = coerced
        .values
        .get("medicalRecordId")
        .filter(|v| !v.is_null())
        .cloned()
    else {
        let mut o = RowOutcome::new(row_index, identifier, Status::Invalid);
        o.msgs = vec![Msg::new(MessageCode::RowRecordIdBlank)];
        o.warnings = coerced.warnings.clone();
        return Ok(RowPrepResult::Done(o));
    };

    let detail = match records::fetch_detail(client, &medical_record_id).await {
        Ok(d) => d,
        Err(
            err @ (HsskError::BatchCancelled
            | HsskError::AuthExpired(_)
            | HsskError::RateLimited(_)),
        ) => {
            return Err(err);
        }
        Err(err) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Failed);
            o.msgs = vec![Msg::new(MessageCode::RowFetchDetailFailed).with_detail(err.to_string())];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
    };

    let mut drift_cb = |d: &str| drift_logger(records::DETAIL_PATH, d);
    let (patient_id, mic) = records::extract_patient_ref(&detail, Some(&mut drift_cb));
    let (existing_facility_id, who) = extract_detail_meta(&detail);

    let payload_res = update_builder::build_update(
        coerced,
        &opts.mapping,
        patient_id.clone().unwrap_or(Value::Null),
        medical_record_id.clone(),
        mic.as_deref(),
        profile,
        existing_facility_id.as_ref(),
        Some(payload_base),
    )
    .and_then(|p| {
        builder::ensure_facility_resolved(&p)?;
        Ok(p)
    });

    let payload = match payload_res {
        Ok(p) => p,
        Err(HsskError::PayloadInvalid { msg, .. }) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Invalid);
            o.patient_id = patient_id;
            o.record_id = Some(medical_record_id);
            o.msgs = vec![msg];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
        Err(other) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Invalid);
            o.patient_id = patient_id;
            o.record_id = Some(medical_record_id);
            o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(other.to_string())];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
    };

    Ok(RowPrepResult::Proceed(PreparedStep {
        payload,
        patient_id,
        who,
        success_status: Status::Updated,
        success_code: MessageCode::RowUpdated,
        dryrun_record_id: Some(medical_record_id),
        ledger_key: None,
        action: SendAction::Update,
    }))
}

async fn prepare_delete_row(
    client: &mut ApiClient,
    row_index: usize,
    coerced: &RowResult,
    drift_logger: &mut (dyn FnMut(&str, &str) + Send),
) -> Result<RowPrepResult, HsskError> {
    let identifier = coerced.identifier();
    let Some(medical_record_id) = coerced
        .values
        .get("medicalRecordId")
        .filter(|v| !v.is_null())
        .cloned()
    else {
        let mut o = RowOutcome::new(row_index, identifier, Status::Invalid);
        o.msgs = vec![Msg::new(MessageCode::RowRecordIdBlank)];
        o.warnings = coerced.warnings.clone();
        return Ok(RowPrepResult::Done(o));
    };

    let detail = match records::fetch_detail(client, &medical_record_id).await {
        Ok(d) => d,
        Err(
            err @ (HsskError::BatchCancelled
            | HsskError::AuthExpired(_)
            | HsskError::RateLimited(_)),
        ) => {
            return Err(err);
        }
        Err(err) => {
            let mut o = RowOutcome::new(row_index, identifier, Status::Failed);
            o.msgs = vec![Msg::new(MessageCode::RowFetchDetailFailed).with_detail(err.to_string())];
            o.warnings = coerced.warnings.clone();
            return Ok(RowPrepResult::Done(o));
        }
    };

    let mut drift_cb = |d: &str| drift_logger(records::DETAIL_PATH, d);
    let (patient_id, mic) = records::extract_patient_ref(&detail, Some(&mut drift_cb));
    let (_, who) = extract_detail_meta(&detail);

    // The live delete POST sends an empty body; this marker populates payloads/row_N.json in dry-run.
    let payload = json!({
        "action": "delete",
        "medicalRecordId": medical_record_id,
        "patientId": patient_id,
        "medicalIdentifierCode": mic,
    });

    Ok(RowPrepResult::Proceed(PreparedStep {
        payload,
        patient_id,
        who,
        success_status: Status::Deleted,
        success_code: MessageCode::RowDeleted,
        dryrun_record_id: Some(medical_record_id.clone()),
        ledger_key: None,
        action: SendAction::Delete(medical_record_id),
    }))
}

async fn run_batch_locked(
    mut opts: RunOptions,
    cb: Callbacks,
    mode: BatchMode,
) -> Result<RunSummary, HsskError> {
    let _lock = RunLock::acquire(&opts.settings.run_lock_file()?)?;

    let mut ledger = if mode == BatchMode::Create {
        let led = match opts.ledger_override.take() {
            Some(l) => l,
            None => Ledger::load(&opts.settings.ledger_file()?)?,
        };
        if led.corrupt_lines > 0 {
            log_warn(
                &cb,
                Msg::new(MessageCode::LogLedgerCorrupt).with("n", led.corrupt_lines as u64),
            );
        }
        Some(led)
    } else {
        None
    };

    let profile = if matches!(mode, BatchMode::Create | BatchMode::Update) {
        load_profile(&opts.settings)
    } else {
        None
    };
    let payload_base = if matches!(mode, BatchMode::Create | BatchMode::Update) {
        Some(builder::prepare_base(&opts.mapping))
    } else {
        None
    };

    let mut rows = reader::read_rows(
        &opts.input_path,
        &opts.mapping,
        Some(|m: Msg| log_warn(&cb, m)),
    )?;
    if let Some(lim) = opts.limit {
        rows.truncate(lim);
    }
    let total = rows.len();

    if !opts.dry_run
        && let Some(expiry_msg) = token_expiry_warning(&opts.token, total, &opts.settings, None)
    {
        log_warn(&cb, expiry_msg);
    }

    let out_base = opts.settings.output_dir()?;
    fs::create_dir_all(&out_base)?;
    let run_dir = report::new_run_dir(&out_base, opts.dry_run)?;
    let payloads_dir = run_dir.join("payloads");

    let mut outcomes: Vec<RowOutcome> = Vec::new();
    let mut counts: HashMap<Status, usize> = HashMap::new();
    let mut aborted = false;
    let mut abort_reason = String::new();
    let mut logged_raw = false;
    let mut drifted_endpoints: HashSet<String> = HashSet::new();

    let mut client = ApiClient::new(
        &opts.token,
        opts.settings.clone(),
        opts.cancel.clone(),
        Some(cb.on_log.clone()),
    )?;

    let emit = |mut outcome: RowOutcome,
                outcomes: &mut Vec<RowOutcome>,
                counts: &mut HashMap<Status, usize>| {
        outcome.timestamp = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        *counts.entry(outcome.status).or_insert(0) += 1;
        outcomes.push(outcome.clone());
        (cb.on_row)(outcome);
    };

    for (idx, row) in rows.into_iter().enumerate() {
        if opts.cancel.is_cancelled() {
            aborted = true;
            abort_reason = "cancelled by user".to_string();
            break;
        }
        (cb.on_progress)(idx, total);

        let coerced = coerce_row(&row.raw, &opts.mapping, row.row_index);
        let identifier = coerced.identifier();

        if !coerced.ok() {
            let mut o = RowOutcome::new(row.row_index, identifier, Status::Invalid);
            o.msgs = coerced.errors;
            o.warnings = coerced.warnings;
            emit(o, &mut outcomes, &mut counts);
            continue;
        }

        let mut last_raw: Option<Value> = None;
        let prep_res = {
            let mut raw_logger = |data: &Value| {
                last_raw = Some(data.clone());
                if !logged_raw {
                    logged_raw = true;
                    if let Err(err) =
                        write_json_pretty(&run_dir.join("first_search_response.json"), data)
                    {
                        tracing::warn!(error = %err, "failed to write first_search_response.json");
                    }
                    (cb.on_log)(LogEvent::new(Some(MessageCode::LogFirstSearchSaved)));
                }
            };
            let mut drift_logger = |endpoint: &str, detail: &str| {
                if drifted_endpoints.insert(endpoint.to_string()) {
                    (cb.on_log)(
                        LogEvent::new(Some(MessageCode::LogDrift))
                            .with("endpoint", endpoint)
                            .with_detail(detail)
                            .with_level(LogLevel::Warning),
                    );
                }
            };

            match mode {
                BatchMode::Create => {
                    let led_ref = ledger
                        .as_ref()
                        .expect("create mode always initializes ledger");
                    let base_ref = payload_base
                        .as_ref()
                        .expect("create mode always prepares payload base");
                    let ctx = CreatePrepCtx {
                        opts: &opts,
                        ledger: led_ref,
                        payload_base: base_ref,
                        profile: profile.as_ref(),
                    };
                    prepare_create_row(
                        &mut client,
                        row.row_index,
                        &coerced,
                        &ctx,
                        &mut raw_logger,
                        &mut drift_logger,
                    )
                    .await
                }
                BatchMode::Update => {
                    let base_ref = payload_base
                        .as_ref()
                        .expect("update mode always prepares payload base");
                    prepare_update_row(
                        &mut client,
                        row.row_index,
                        &coerced,
                        &opts,
                        base_ref,
                        profile.as_ref(),
                        &mut drift_logger,
                    )
                    .await
                }
                BatchMode::Delete => {
                    prepare_delete_row(&mut client, row.row_index, &coerced, &mut drift_logger)
                        .await
                }
            }
        };

        let step = match prep_res {
            Ok(RowPrepResult::Done(outcome)) => {
                if matches!(outcome.status, Status::NoPatient | Status::MultiMatch)
                    && let Some(raw_val) = last_raw
                {
                    let name = format!("search_response_row_{}.json", row.row_index);
                    if let Err(err) = write_json_pretty(&run_dir.join(&name), &raw_val) {
                        tracing::warn!(error = %err, file = %name, "failed to write search response dump");
                    }
                    (cb.on_log)(
                        LogEvent::new(Some(MessageCode::LogSearchSavedRow))
                            .with("row", row.row_index as u64)
                            .with("filename", name),
                    );
                }
                emit(outcome, &mut outcomes, &mut counts);
                continue;
            }
            Ok(RowPrepResult::Proceed(step)) => step,
            Err(HsskError::BatchCancelled) => {
                aborted = true;
                abort_reason = "cancelled by user".to_string();
                break;
            }
            Err(HsskError::AuthExpired(msg)) => {
                emit(
                    passthrough_outcome(row.row_index, identifier, Status::AuthExpired, &msg),
                    &mut outcomes,
                    &mut counts,
                );
                aborted = true;
                abort_reason = msg;
                break;
            }
            Err(HsskError::RateLimited(msg)) => {
                emit(
                    passthrough_outcome(row.row_index, identifier, Status::RateLimited, &msg),
                    &mut outcomes,
                    &mut counts,
                );
                aborted = true;
                abort_reason = msg;
                break;
            }
            Err(other) => {
                emit(
                    passthrough_outcome(
                        row.row_index,
                        identifier,
                        Status::Failed,
                        other.to_string(),
                    ),
                    &mut outcomes,
                    &mut counts,
                );
                continue;
            }
        };

        if opts.dry_run {
            let payload_path = payloads_dir.join(format!("row_{}.json", row.row_index));
            write_json_pretty(&payload_path, &step.payload)?;
            let mut o = RowOutcome::new(row.row_index, identifier, Status::DryRunOk);
            o.patient_id = step.patient_id;
            o.record_id = step.dryrun_record_id;
            o.msgs = vec![Msg::new(MessageCode::RowDryRun).with("who", step.who)];
            o.warnings = coerced.warnings;
            emit(o, &mut outcomes, &mut counts);
            continue;
        }

        if let Some(ref key) = step.ledger_key
            && let Some(led) = ledger.as_mut()
        {
            led.mark_pending(key)?;
        }

        let send_res = match step.action {
            SendAction::Create => exams::create(&mut client, &step.payload).await,
            SendAction::Update => records::update(&mut client, &step.payload).await,
            SendAction::Delete(ref rid) => records::delete(&mut client, rid)
                .await
                .map(|(id, raw)| (Some(id), raw)),
        };

        let (rid, _resp) = match send_res {
            Ok(pair) => pair,
            Err(HsskError::BatchCancelled) => {
                aborted = true;
                abort_reason = "cancelled by user".to_string();
                break;
            }
            Err(HsskError::AuthExpired(msg)) => {
                emit(
                    passthrough_outcome(row.row_index, identifier, Status::AuthExpired, &msg),
                    &mut outcomes,
                    &mut counts,
                );
                aborted = true;
                abort_reason = msg;
                break;
            }
            Err(HsskError::RateLimited(msg)) => {
                emit(
                    passthrough_outcome(row.row_index, identifier, Status::RateLimited, &msg),
                    &mut outcomes,
                    &mut counts,
                );
                aborted = true;
                abort_reason = msg;
                break;
            }
            Err(err) => {
                let mut o = RowOutcome::new(row.row_index, identifier, Status::Failed);
                o.patient_id = step.patient_id;
                o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(err.to_string())];
                o.warnings = coerced.warnings;
                emit(o, &mut outcomes, &mut counts);
                continue;
            }
        };

        if let Some(ref key) = step.ledger_key
            && let Some(led) = ledger.as_mut()
        {
            led.mark_done(key, rid.clone())?;
        }

        let no_record_id = rid.is_none() && step.dryrun_record_id.is_none();
        let mut msg = Msg::new(step.success_code).with("who", step.who);
        if no_record_id {
            (cb.on_log)(
                LogEvent::new(Some(MessageCode::LogNoRecordId))
                    .with("row", row.row_index as u64)
                    .with_level(LogLevel::Warning),
            );
            msg = msg.with("no_record_id", true);
        }

        let mut o = RowOutcome::new(row.row_index, identifier, step.success_status);
        o.patient_id = step.patient_id;
        o.record_id = rid.or(step.dryrun_record_id);
        o.msgs = vec![msg];
        o.warnings = coerced.warnings;
        emit(o, &mut outcomes, &mut counts);
    }

    (cb.on_progress)(total, total);
    report::write_report(&run_dir, &outcomes, opts.dry_run)?;

    Ok(RunSummary {
        total,
        counts,
        outcomes,
        run_dir,
        aborted,
        abort_reason,
    })
}

/// Run a create batch (dry-run or commit) using the write-ahead dedup ledger.
pub async fn run(opts: RunOptions, callbacks: Callbacks) -> Result<RunSummary, HsskError> {
    let bad_targets = builder::validate_targets(&opts.mapping);
    if !bad_targets.is_empty() {
        return Err(HsskError::Config(format!(
            "Mapping uses unknown API field target(s): {bad_targets:?}"
        )));
    }
    run_batch_locked(opts, callbacks, BatchMode::Create).await
}

fn require_record_id_column(mapping: &MappingConfig, mode_label: &str) -> Result<(), HsskError> {
    if !mapping
        .columns
        .values()
        .any(|spec| spec.target == "medicalRecordId" && spec.required)
    {
        return Err(HsskError::Config(format!(
            "{mode_label} mode requires a mapping column with target: medicalRecordId, required: true."
        )));
    }
    Ok(())
}

/// Run an update batch (ledger-free; fetches record detail and overlays row values).
pub async fn run_update(opts: RunOptions, callbacks: Callbacks) -> Result<RunSummary, HsskError> {
    require_record_id_column(&opts.mapping, "Update")?;
    let bad_targets = builder::validate_targets(&opts.mapping);
    if !bad_targets.is_empty() {
        return Err(HsskError::Config(format!(
            "Mapping uses unknown API field target(s): {bad_targets:?}"
        )));
    }
    run_batch_locked(opts, callbacks, BatchMode::Update).await
}

/// Run a delete batch (ledger-free; fetches detail to verify existence, sends empty-body POST).
pub async fn run_delete(opts: RunOptions, callbacks: Callbacks) -> Result<RunSummary, HsskError> {
    require_record_id_column(&opts.mapping, "Delete")?;
    let bad_targets = builder::validate_targets(&opts.mapping);
    if !bad_targets.is_empty() {
        return Err(HsskError::Config(format!(
            "Mapping uses unknown API field target(s): {bad_targets:?}"
        )));
    }
    run_batch_locked(opts, callbacks, BatchMode::Delete).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runner_futures_are_send_for_tokio_spawn() {
        fn assert_send_future<F: std::future::Future + Send>(_f: F) {}
        let _check = |opts: RunOptions, cb: Callbacks| {
            assert_send_future(run(opts.clone(), cb.clone()));
            assert_send_future(run_update(opts.clone(), cb.clone()));
            assert_send_future(run_delete(opts, cb));
        };
    }
}
