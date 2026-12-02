use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, EventEmitter};
use hssk_app::{
    AutofillSummary, BatchMode, BatchRunRequest, Callbacks, ClinicalModule, DEFAULT_MODULE_ID,
    ExecutionMode, ModuleCapabilities, RowResult, RunOutcome, ValidationReport, ValidationService,
};
use hssk_platform::auth::ProfileData;
use hssk_platform::events::{LogEvent, RowStatus};
use hssk_platform::ui_settings::RunMode;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::app::async_bridge::spawn_tokio_once;
use crate::app::root::AppServices;

enum BatchStreamMsg {
    Progress(usize, usize),
    Row(RowResult),
    Log(LogEvent),
    Finished(RunOutcome),
    Failed(String),
}

/// Events emitted by [`BatchJobController`] to update results tables, logs, and history.
#[derive(Debug, Clone)]
pub enum BatchJobEvent {
    InputChanged,
    Validated(ValidationReport),
    ValidationFailed(String),
    Autofilled(AutofillSummary),
    AutofillFailed(String),
    Progress { done: usize, total: usize },
    RowsBatch(Vec<RowResult>),
    LogsBatch(Vec<LogEvent>),
    Finished(RunOutcome),
    RunFailed(String),
}

/// Compact summary of the most recent offline workbook validation pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidationSummary {
    pub total_rows: usize,
    pub valid_rows: usize,
    pub invalid_rows: usize,
    pub warning_count: usize,
    pub rows_with_warnings: usize,
    pub blank_record_id_rows: usize,
}

impl ValidationSummary {
    pub fn from_report(report: &ValidationReport) -> Self {
        Self {
            total_rows: report.total_rows,
            valid_rows: report.valid_rows,
            invalid_rows: report.invalid_rows,
            warning_count: report.warning_count,
            rows_with_warnings: report.rows_with_warnings,
            blank_record_id_rows: count_blank_record_id_rows(report),
        }
    }
}

/// Count rows in a [`ValidationReport`] whose coerced values lack a `medicalRecordId` entry.
pub fn count_blank_record_id_rows(report: &ValidationReport) -> usize {
    report
        .rows
        .iter()
        .filter(|row| !row.values.contains_key("medicalRecordId"))
        .count()
}

/// Effective row count processed when a `limit` is applied (`0` means all rows).
pub fn effective_row_count(total_rows: usize, limit: usize) -> usize {
    if limit == 0 {
        total_rows
    } else {
        total_rows.min(limit)
    }
}

/// Context-scoped safety & check state held by [`BatchJobController`].
///
/// Whenever the active file, batch mode, or clinical module changes, [`reset_for_context_change`]
/// returns the controller to safe Dry-run defaults and invalidates any prior check/run state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSafetyState {
    pub dry_run: bool,
    pub retry_pending: bool,
    pub validated_for_current_input: bool,
    pub last_validation: Option<ValidationSummary>,
    pub last_dry_run_passed: bool,
    pub has_pending_verify: bool,
    pub validation_epoch: u64,
}

impl ContextSafetyState {
    pub fn new(dry_run: bool) -> Self {
        Self {
            dry_run,
            retry_pending: false,
            validated_for_current_input: false,
            last_validation: None,
            last_dry_run_passed: false,
            has_pending_verify: false,
            validation_epoch: 0,
        }
    }

    pub fn reset_for_context_change(&mut self) {
        self.dry_run = true;
        self.retry_pending = false;
        self.clear_check_and_run_state();
    }

    pub fn clear_check_and_run_state(&mut self) {
        self.validated_for_current_input = false;
        self.last_validation = None;
        self.last_dry_run_passed = false;
        self.has_pending_verify = false;
        self.validation_epoch = self.validation_epoch.wrapping_add(1);
    }
}

/// Clamp `mode` to the capabilities declared by a clinical module, falling back to `Create`.
fn clamp_batch_mode(mode: BatchMode, caps: ModuleCapabilities) -> BatchMode {
    let supported = match mode {
        BatchMode::Create => caps.supports_create,
        BatchMode::Update => caps.supports_update,
        BatchMode::Delete => caps.supports_delete,
    };
    if supported { mode } else { BatchMode::Create }
}

/// GPUI entity controller driving workbook validation, offline/online `Mã hồ sơ` autofill,
/// and throttled batch execution via `hssk-app`.
pub struct BatchJobController {
    services: AppServices,
    module_id: String,
    batch_mode: BatchMode,
    input_path: Option<PathBuf>,
    explicit_mapping: Option<PathBuf>,
    delay_secs: f64,
    limit: usize,
    reset_ledger: bool,
    safety: ContextSafetyState,
    validating: bool,
    autofilling: bool,
    running: bool,
    progress_done: usize,
    progress_total: usize,
    last_autofill: Option<AutofillSummary>,
    last_outcome: Option<RunOutcome>,
    active_cancel: Option<CancellationToken>,
}

impl EventEmitter<BatchJobEvent> for BatchJobController {}

impl Drop for BatchJobController {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl BatchJobController {
    pub fn new(services: AppServices) -> Self {
        let (module_id, batch_mode, delay_secs, limit, dry_run, last_file) = services
            .ui_settings
            .lock()
            .map(|u| {
                let raw_bm = match u.mode {
                    RunMode::Create => BatchMode::Create,
                    RunMode::Update => BatchMode::Update,
                    RunMode::Delete => BatchMode::Delete,
                };
                let (mid, caps) = match services.registry.get(&u.last_module_id) {
                    Some(module) => (u.last_module_id.clone(), module.capabilities()),
                    None => (
                        DEFAULT_MODULE_ID.to_string(),
                        services.registry.default_module().capabilities(),
                    ),
                };
                let bm = clamp_batch_mode(raw_bm, caps);
                (
                    mid,
                    bm,
                    u.delay,
                    u.limit as usize,
                    u.dry_run,
                    u.last_file
                        .as_ref()
                        .map(PathBuf::from)
                        .filter(|p| p.is_file()),
                )
            })
            .unwrap_or_else(|_| {
                (
                    DEFAULT_MODULE_ID.to_string(),
                    BatchMode::Create,
                    1.0,
                    0,
                    true,
                    None,
                )
            });

        Self {
            services,
            module_id,
            batch_mode,
            input_path: last_file,
            explicit_mapping: None,
            delay_secs,
            limit,
            reset_ledger: false,
            safety: ContextSafetyState::new(dry_run),
            validating: false,
            autofilling: false,
            running: false,
            progress_done: 0,
            progress_total: 0,
            last_autofill: None,
            last_outcome: None,
            active_cancel: None,
        }
    }

    pub fn module_id(&self) -> &str {
        &self.module_id
    }

    pub fn active_module(&self) -> Arc<dyn ClinicalModule> {
        self.services
            .registry
            .get(&self.module_id)
            .unwrap_or_else(|| self.services.registry.default_module())
    }

    pub fn set_module_id(&mut self, module_id: String, cx: &mut Context<Self>) {
        if self.is_busy() || self.module_id == module_id {
            return;
        }
        if let Some(module) = self.services.registry.get(&module_id) {
            self.module_id = module_id.clone();
            let clamped = clamp_batch_mode(self.batch_mode, module.capabilities());
            let was_clamped = clamped != self.batch_mode;
            self.batch_mode = clamped;
            self.safety.reset_for_context_change();
            self.last_outcome = None;
            self.last_autofill = None;
            if let Ok(mut ui) = self.services.ui_settings.lock() {
                ui.last_module_id = module_id;
                if was_clamped {
                    ui.mode = RunMode::Create;
                }
            }
            self.services.save_ui_settings();
            cx.notify();
        }
    }

    pub fn batch_mode(&self) -> BatchMode {
        self.batch_mode
    }

    pub fn set_batch_mode(&mut self, mode: BatchMode, cx: &mut Context<Self>) {
        let mode = clamp_batch_mode(mode, self.active_module().capabilities());
        if self.is_busy() || self.batch_mode == mode {
            return;
        }
        self.batch_mode = mode;
        self.safety.reset_for_context_change();
        self.last_outcome = None;
        cx.notify();
    }

    pub fn input_path(&self) -> Option<&PathBuf> {
        self.input_path.as_ref()
    }

    pub fn set_input_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        if self.input_path != path {
            self.input_path = path.clone();
            self.safety.reset_for_context_change();
        } else {
            self.safety.clear_check_and_run_state();
        }
        self.last_outcome = None;
        self.last_autofill = None;
        if let Some(ref p) = path
            && let Ok(mut ui) = self.services.ui_settings.lock()
        {
            ui.last_file = Some(p.display().to_string());
            ui.push_recent_file(p);
        }
        self.services.save_ui_settings();
        cx.emit(BatchJobEvent::InputChanged);
        cx.notify();
    }

    pub fn dry_run(&self) -> bool {
        self.safety.dry_run
    }

    pub fn set_dry_run(&mut self, dry_run: bool, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.safety.dry_run = dry_run;
        cx.notify();
    }

    pub fn delay_secs(&self) -> f64 {
        self.delay_secs
    }

    pub fn set_delay_secs(&mut self, delay: f64, cx: &mut Context<Self>) {
        self.delay_secs = delay;
        cx.notify();
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn set_limit(&mut self, limit: usize, cx: &mut Context<Self>) {
        self.limit = limit;
        cx.notify();
    }

    pub fn retry_pending(&self) -> bool {
        self.safety.retry_pending
    }

    pub fn set_retry_pending(&mut self, retry: bool, cx: &mut Context<Self>) {
        self.safety.retry_pending = retry;
        cx.notify();
    }

    pub fn is_validated(&self) -> bool {
        self.safety.validated_for_current_input
    }

    #[allow(dead_code)]
    pub fn last_validation(&self) -> Option<ValidationSummary> {
        self.safety.last_validation
    }

    #[allow(dead_code)]
    pub fn last_dry_run_passed(&self) -> bool {
        self.safety.last_dry_run_passed
    }

    #[allow(dead_code)]
    pub fn has_pending_verify(&self) -> bool {
        self.safety.has_pending_verify
    }

    #[allow(dead_code)]
    pub fn last_outcome(&self) -> Option<&RunOutcome> {
        self.last_outcome.as_ref()
    }

    #[allow(dead_code)]
    pub fn is_validating(&self) -> bool {
        self.validating
    }

    pub fn is_busy(&self) -> bool {
        self.validating || self.autofilling || self.running
    }

    /// Cancel any active batch run.
    pub fn cancel(&mut self) {
        if let Some(tok) = &self.active_cancel {
            tok.cancel();
        }
    }

    /// Run offline Excel + mapping validation via [`ValidationService`].
    pub fn validate_current(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(input_path) = self.input_path.clone() else {
            return;
        };

        self.validating = true;
        let epoch = self.safety.validation_epoch;
        cx.notify();

        let mapping_svc = self.services.mapping_service.clone();
        let module = self.active_module();
        let mode = self.batch_mode;
        let explicit = self.explicit_mapping.clone();

        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move {
                ValidationService::validate_with_profile(
                    &mapping_svc,
                    module.as_ref(),
                    mode,
                    &input_path,
                    explicit.as_deref(),
                )
            },
            move |this, res, cx| {
                this.validating = false;
                if this.safety.validation_epoch != epoch {
                    cx.notify();
                    return;
                }
                this.last_outcome = None;
                this.safety.last_dry_run_passed = false;
                this.safety.has_pending_verify = false;
                match res {
                    Ok(report) => {
                        this.safety.validated_for_current_input = report.is_ok();
                        this.safety.last_validation = Some(ValidationSummary::from_report(&report));
                        cx.emit(BatchJobEvent::Validated(report));
                    }
                    Err(err) => {
                        this.safety.validated_for_current_input = false;
                        this.safety.last_validation = None;
                        cx.emit(BatchJobEvent::ValidationFailed(err.to_string()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Enrich blank `Mã hồ sơ` cells offline from SQLite `ledger_entries` via [`AutofillService`].
    pub fn run_autofill(&mut self, output_path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let Some(input_path) = self.input_path.clone() else {
            return;
        };

        self.autofilling = true;
        cx.notify();

        let autofill_svc = self.services.autofill_service.clone();
        let module = self.active_module();
        let explicit = self.explicit_mapping.clone();

        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move {
                autofill_svc.autofill_workbook(
                    module.as_ref(),
                    &input_path,
                    output_path.as_deref(),
                    explicit.as_deref(),
                )
            },
            |this, res, cx| {
                this.autofilling = false;
                match res {
                    Ok(summary) => {
                        this.last_autofill = Some(summary.clone());
                        cx.emit(BatchJobEvent::Autofilled(summary));
                    }
                    Err(err) => {
                        cx.emit(BatchJobEvent::AutofillFailed(err.to_string()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Enrich blank `Mã hồ sơ` cells from local SQLite first, then query the HSSK portal
    /// via a throttled [`ApiClient`](hssk_platform::api::client::ApiClient) for remaining
    /// unmatched rows.
    pub fn run_autofill_online(
        &mut self,
        token: Zeroizing<String>,
        profile: Option<ProfileData>,
        output_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let Some(input_path) = self.input_path.clone() else {
            return;
        };

        let cancel = CancellationToken::new();
        self.active_cancel = Some(cancel.clone());
        self.autofilling = true;
        cx.notify();

        let autofill_svc = self.services.autofill_service.clone();
        let module = self.active_module();
        let explicit = self.explicit_mapping.clone();
        let delay_secs = self.delay_secs;

        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move {
                autofill_svc
                    .autofill_workbook_online(
                        module.as_ref(),
                        &input_path,
                        output_path.as_deref(),
                        explicit.as_deref(),
                        Some(token.as_str()),
                        profile.as_ref(),
                        Some(delay_secs),
                        cancel,
                    )
                    .await
            },
            |this, res, cx| {
                this.autofilling = false;
                this.active_cancel = None;
                match res {
                    Ok(summary) => {
                        this.last_autofill = Some(summary.clone());
                        cx.emit(BatchJobEvent::Autofilled(summary));
                    }
                    Err(err) => {
                        cx.emit(BatchJobEvent::AutofillFailed(err.to_string()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Start a dry-run or confirmed live batch execution through [`BatchService`].
    pub fn start_batch(
        &mut self,
        execution_mode: ExecutionMode,
        token: Option<Zeroizing<String>>,
        token_exp_unix: Option<i64>,
        profile: Option<ProfileData>,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        let Some(input_path) = self.input_path.clone() else {
            return;
        };

        let cancel = CancellationToken::new();
        self.active_cancel = Some(cancel.clone());
        self.running = true;
        self.progress_done = 0;
        self.progress_total = 0;
        self.last_outcome = None;
        cx.notify();

        let req = BatchRunRequest {
            module_id: self.module_id.clone(),
            batch_mode: self.batch_mode,
            input_path,
            explicit_mapping: self.explicit_mapping.clone(),
            execution_mode,
            limit: (self.limit > 0).then_some(self.limit),
            delay_override: Some(self.delay_secs),
            retry_pending: self.safety.retry_pending,
            reset_ledger: self.reset_ledger,
            token,
            token_exp_unix,
            profile,
            cancel,
        };

        let (tx, mut rx) = mpsc::unbounded_channel::<BatchStreamMsg>();
        let tx_prog = tx.clone();
        let tx_row = tx.clone();
        let tx_log = tx.clone();

        let callbacks = Callbacks {
            on_progress: Arc::new(move |done, total| {
                let _ = tx_prog.send(BatchStreamMsg::Progress(done, total));
            }),
            on_row: Arc::new(move |row| {
                let _ = tx_row.send(BatchStreamMsg::Row(row));
            }),
            on_log: Arc::new(move |ev| {
                let _ = tx_log.send(BatchStreamMsg::Log(ev));
            }),
        };

        let batch_service = self.services.batch_service.clone();

        self.services.tokio_rt.spawn(async move {
            match batch_service.run_batch(req, callbacks).await {
                Ok(outcome) => {
                    let _ = tx.send(BatchStreamMsg::Finished(outcome));
                }
                Err(err) => {
                    let _ = tx.send(BatchStreamMsg::Failed(err.to_string()));
                }
            }
        });

        cx.spawn(async move |this, cx| {
            loop {
                let mut rows_batch = Vec::new();
                let mut logs_batch = Vec::new();
                let mut latest_progress: Option<(usize, usize)> = None;
                let mut terminal: Option<Result<RunOutcome, String>> = None;

                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        BatchStreamMsg::Progress(d, t) => latest_progress = Some((d, t)),
                        BatchStreamMsg::Row(r) => rows_batch.push(r),
                        BatchStreamMsg::Log(l) => logs_batch.push(l),
                        BatchStreamMsg::Finished(out) => {
                            terminal = Some(Ok(out));
                            break;
                        }
                        BatchStreamMsg::Failed(err) => {
                            terminal = Some(Err(err));
                            break;
                        }
                    }
                }

                let finished = terminal.is_some();
                let has_updates = !rows_batch.is_empty()
                    || !logs_batch.is_empty()
                    || latest_progress.is_some()
                    || finished;

                if has_updates {
                    let _ = this.update(cx, |ctrl, cx| {
                        if let Some((done, total)) = latest_progress {
                            ctrl.progress_done = done;
                            ctrl.progress_total = total;
                            cx.emit(BatchJobEvent::Progress { done, total });
                        }
                        if !rows_batch.is_empty() {
                            cx.emit(BatchJobEvent::RowsBatch(rows_batch));
                        }
                        if !logs_batch.is_empty() {
                            cx.emit(BatchJobEvent::LogsBatch(logs_batch));
                        }
                        if let Some(term) = terminal.take() {
                            ctrl.running = false;
                            ctrl.active_cancel = None;
                            match term {
                                Ok(out) => {
                                    ctrl.safety.has_pending_verify =
                                        out.summary.count(RowStatus::PendingVerify) > 0;
                                    ctrl.safety.last_dry_run_passed = out.dry_run
                                        && !out.summary.aborted
                                        && out.summary.failed_count() == 0
                                        && out.summary.total > 0;
                                    ctrl.last_outcome = Some(out.clone());
                                    cx.emit(BatchJobEvent::Finished(out));
                                }
                                Err(err) => {
                                    cx.emit(BatchJobEvent::RunFailed(err));
                                }
                            }
                        }
                        cx.notify();
                    });
                }

                if finished || matches!(rx.try_recv(), Err(mpsc::error::TryRecvError::Disconnected))
                {
                    let _ = this.update(cx, |ctrl, cx| {
                        if ctrl.running {
                            ctrl.running = false;
                            ctrl.active_cancel = None;
                            cx.notify();
                        }
                    });
                    break;
                }

                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hssk_app::CoercedRowResult;
    use serde_json::json;

    use super::*;

    fn make_row(row_index: usize, has_record_id: bool) -> CoercedRowResult {
        let mut values = BTreeMap::new();
        values.insert("medicalIdentifierCode".to_string(), json!("0123456789"));
        if has_record_id {
            values.insert("medicalRecordId".to_string(), json!(42));
        }
        CoercedRowResult {
            row_index,
            raw: Default::default(),
            values,
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn count_blank_record_id_rows_counts_rows_without_medical_record_id() {
        let report = ValidationReport {
            module_id: "medical-history".into(),
            total_rows: 3,
            valid_rows: 3,
            invalid_rows: 0,
            error_count: 0,
            warning_count: 1,
            rows_with_warnings: 1,
            header_warnings: Vec::new(),
            rows: vec![make_row(2, true), make_row(3, false), make_row(4, false)],
        };
        assert_eq!(count_blank_record_id_rows(&report), 2);
        let summary = ValidationSummary::from_report(&report);
        assert_eq!(
            summary,
            ValidationSummary {
                total_rows: 3,
                valid_rows: 3,
                invalid_rows: 0,
                warning_count: 1,
                rows_with_warnings: 1,
                blank_record_id_rows: 2,
            }
        );
    }

    #[test]
    fn effective_row_count_respects_zero_and_positive_limits() {
        assert_eq!(effective_row_count(100, 0), 100);
        assert_eq!(effective_row_count(100, 5), 5);
        assert_eq!(effective_row_count(3, 10), 3);
        assert_eq!(effective_row_count(0, 5), 0);
    }

    #[test]
    fn context_safety_state_resets_dry_run_and_retry_pending_on_context_change() {
        let mut state = ContextSafetyState::new(false);
        state.retry_pending = true;
        state.validated_for_current_input = true;
        state.last_validation = Some(ValidationSummary {
            total_rows: 10,
            valid_rows: 10,
            invalid_rows: 0,
            warning_count: 0,
            rows_with_warnings: 0,
            blank_record_id_rows: 0,
        });
        state.last_dry_run_passed = true;
        state.has_pending_verify = true;

        state.reset_for_context_change();

        assert!(state.dry_run);
        assert!(!state.retry_pending);
        assert!(!state.validated_for_current_input);
        assert_eq!(state.last_validation, None);
        assert!(!state.last_dry_run_passed);
        assert!(!state.has_pending_verify);
        assert_eq!(state.validation_epoch, 1);
    }

    #[test]
    fn clear_check_and_run_state_clears_stale_dry_run_pass_without_touching_dry_run_flag() {
        let mut state = ContextSafetyState::new(false);
        state.retry_pending = true;
        state.validated_for_current_input = true;
        state.last_dry_run_passed = true;
        state.has_pending_verify = true;

        state.clear_check_and_run_state();

        assert!(!state.dry_run);
        assert!(state.retry_pending);
        assert!(!state.validated_for_current_input);
        assert_eq!(state.last_validation, None);
        assert!(!state.last_dry_run_passed);
        assert!(!state.has_pending_verify);
        assert_eq!(state.validation_epoch, 1);
    }

    #[test]
    fn clamp_batch_mode_respects_module_capabilities() {
        let create_only = ModuleCapabilities {
            supports_create: true,
            supports_update: false,
            supports_delete: false,
            supports_export: false,
            supports_autofill: false,
        };
        assert_eq!(
            clamp_batch_mode(BatchMode::Create, create_only),
            BatchMode::Create
        );
        assert_eq!(
            clamp_batch_mode(BatchMode::Update, create_only),
            BatchMode::Create
        );
        assert_eq!(
            clamp_batch_mode(BatchMode::Delete, create_only),
            BatchMode::Create
        );

        let full_crud = ModuleCapabilities {
            supports_create: true,
            supports_update: true,
            supports_delete: true,
            supports_export: false,
            supports_autofill: true,
        };
        assert_eq!(
            clamp_batch_mode(BatchMode::Create, full_crud),
            BatchMode::Create
        );
        assert_eq!(
            clamp_batch_mode(BatchMode::Update, full_crud),
            BatchMode::Update
        );
        assert_eq!(
            clamp_batch_mode(BatchMode::Delete, full_crud),
            BatchMode::Delete
        );
    }
}
