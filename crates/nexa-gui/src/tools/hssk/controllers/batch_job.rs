use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, EventEmitter};
use nexa_platform::events::{LogEvent, RowStatus};
use nexa_platform::ui_settings::{RunMode, UiSettings};
use nexa_tool_hssk::{
    AutofillSummary, BatchMode, BatchRunRequest, Callbacks, ClinicalModule, DEFAULT_MODULE_ID,
    ExecutionMode, HSSK_TOOL_ID, HsskUiSettings, HsskValidationService, ModuleCapabilities,
    ProfileData, RowResult, RunOutcome, ValidationReport,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::shared::async_bridge::spawn_tokio_once;
use crate::shell::root::AppServices;

/// Delay before surfacing the validation spinner so fast offline checks stay flicker-free.
pub const VALIDATION_SPINNER_DELAY_MS: u64 = 150;

enum BatchStreamMsg {
    Progress(usize, usize),
    Row(RowResult),
    Log(LogEvent),
    Finished(RunOutcome),
    Failed(String),
}

struct DrainedBatchMessages {
    rows: Vec<RowResult>,
    logs: Vec<LogEvent>,
    latest_progress: Option<(usize, usize)>,
    terminal: Option<Result<RunOutcome, String>>,
    disconnected: bool,
}

fn drain_batch_messages(rx: &mut mpsc::UnboundedReceiver<BatchStreamMsg>) -> DrainedBatchMessages {
    let mut drained = DrainedBatchMessages {
        rows: Vec::new(),
        logs: Vec::new(),
        latest_progress: None,
        terminal: None,
        disconnected: false,
    };

    loop {
        match rx.try_recv() {
            Ok(BatchStreamMsg::Progress(d, t)) => drained.latest_progress = Some((d, t)),
            Ok(BatchStreamMsg::Row(r)) => drained.rows.push(r),
            Ok(BatchStreamMsg::Log(l)) => drained.logs.push(l),
            Ok(BatchStreamMsg::Finished(out)) => {
                drained.terminal = Some(Ok(out));
                break;
            }
            Ok(BatchStreamMsg::Failed(err)) => {
                drained.terminal = Some(Err(err));
                break;
            }
            Err(mpsc::error::TryRecvError::Empty) => break,
            Err(mpsc::error::TryRecvError::Disconnected) => {
                drained.disconnected = true;
                break;
            }
        }
    }

    drained
}

/// Events emitted by [`BatchJobController`] to update results tables, logs, and history.
#[derive(Debug, Clone)]
pub enum BatchJobEvent {
    InputChanged,
    Validated {
        report: ValidationReport,
        preserve_view_state: bool,
    },
    ValidationFailed(String),
    Autofilled(AutofillSummary),
    AutofillFailed(String),
    Progress {
        done: usize,
        total: usize,
    },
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
    pub last_dry_run_limit: Option<usize>,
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
            last_dry_run_limit: None,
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
        self.last_dry_run_limit = None;
        self.has_pending_verify = false;
        self.validation_epoch = self.validation_epoch.wrapping_add(1);
    }

    pub fn record_dry_run_result(&mut self, passed: bool, run_limit: usize) {
        self.last_dry_run_passed = passed;
        self.last_dry_run_limit = passed.then_some(run_limit);
    }

    pub fn apply_limit_change(&mut self, new_limit: usize) {
        if self.last_dry_run_passed
            && let Some(prev) = self.last_dry_run_limit
            && prev > 0
            && (new_limit == 0 || new_limit > prev)
        {
            self.last_dry_run_passed = false;
            self.last_dry_run_limit = None;
        }
    }
}

/// Cached validation display snapshot held across rapid context switches while re-validation runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValidationDisplayCache {
    snapshot: Option<(bool, Option<ValidationSummary>)>,
}

impl ValidationDisplayCache {
    pub fn capture_if_empty(&mut self, validated: bool, summary: Option<ValidationSummary>) {
        if self.snapshot.is_none() && (validated || summary.is_some()) {
            self.snapshot = Some((validated, summary));
        }
    }

    pub fn clear(&mut self) {
        self.snapshot = None;
    }

    pub fn resolve_validated(&self, validating: bool, current: bool) -> bool {
        if validating && let Some((validated, _)) = self.snapshot {
            return validated;
        }
        current
    }

    pub fn resolve_summary(
        &self,
        validating: bool,
        current: Option<ValidationSummary>,
    ) -> Option<ValidationSummary> {
        if validating && let Some((_, summary)) = self.snapshot {
            return summary;
        }
        current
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

type ValidationCtxKey = (String, BatchMode, PathBuf, Option<String>);

/// GPUI entity controller driving workbook validation, offline/online `Mã hồ sơ` autofill,
/// and throttled batch execution via `nexa-tool-hssk`.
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
    pending_count: usize,
    pending_count_epoch: u64,
    validating_epoch: Option<u64>,
    validating_ctx: Option<ValidationCtxKey>,
    validation_indicator_visible: bool,
    stale_validation_display: ValidationDisplayCache,
    last_applied_validation_ctx: Option<ValidationCtxKey>,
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
        let hssk_rt = services.runtime.hssk();
        let (module_id, batch_mode, delay_secs, limit, dry_run, last_file) = services
            .ui_settings
            .lock()
            .map(|u| {
                let hssk_ui = u
                    .get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                    .normalized();
                let raw_bm = match hssk_ui.mode {
                    RunMode::Create => BatchMode::Create,
                    RunMode::Update => BatchMode::Update,
                    RunMode::Delete => BatchMode::Delete,
                };
                let (mid, caps) = match hssk_rt.registry().get(&hssk_ui.last_module_id) {
                    Some(module) => (hssk_ui.last_module_id.clone(), module.capabilities()),
                    None => (
                        DEFAULT_MODULE_ID.to_string(),
                        hssk_rt.registry().default_module().capabilities(),
                    ),
                };
                let bm = clamp_batch_mode(raw_bm, caps);
                (
                    mid,
                    bm,
                    u.batch_defaults.delay,
                    u.batch_defaults.limit as usize,
                    u.batch_defaults.dry_run,
                    hssk_ui
                        .last_file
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
            pending_count: 0,
            pending_count_epoch: 0,
            validating_epoch: None,
            validating_ctx: None,
            validation_indicator_visible: false,
            stale_validation_display: ValidationDisplayCache::default(),
            last_applied_validation_ctx: None,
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
        let registry = self.services.runtime.hssk().registry();
        registry
            .get(&self.module_id)
            .unwrap_or_else(|| registry.default_module())
    }

    fn clear_in_flight_validation(&mut self) {
        self.validating_epoch = None;
        self.validating_ctx = None;
        self.validation_indicator_visible = false;
    }

    fn apply_batch_mode_change(&mut self, mode: BatchMode) -> bool {
        let mode = clamp_batch_mode(mode, self.active_module().capabilities());
        if self.is_busy() || self.batch_mode == mode {
            return false;
        }
        self.batch_mode = mode;
        if self.input_path.is_some() {
            self.stale_validation_display.capture_if_empty(
                self.safety.validated_for_current_input,
                self.safety.last_validation,
            );
        } else {
            self.stale_validation_display.clear();
        }
        self.clear_in_flight_validation();
        self.safety.reset_for_context_change();
        self.last_outcome = None;
        true
    }

    fn apply_input_path_change(&mut self, path: Option<PathBuf>) -> bool {
        if self.is_busy() {
            return false;
        }
        if path.is_some() {
            self.stale_validation_display.capture_if_empty(
                self.safety.validated_for_current_input,
                self.safety.last_validation,
            );
            self.clear_in_flight_validation();
        } else {
            self.clear_in_flight_validation();
            self.stale_validation_display.clear();
            self.last_applied_validation_ctx = None;
        }
        if self.input_path != path {
            self.input_path = path;
            self.safety.reset_for_context_change();
        } else {
            self.safety.clear_check_and_run_state();
        }
        self.last_outcome = None;
        self.last_autofill = None;
        true
    }

    fn begin_validation(
        &mut self,
        expected_facility_id: Option<String>,
    ) -> Option<(u64, ValidationCtxKey, PathBuf)> {
        if self.is_busy() {
            return None;
        }
        let input_path = self.input_path.clone()?;
        let ctx_key = (
            self.module_id.clone(),
            self.batch_mode,
            input_path.clone(),
            expected_facility_id,
        );
        if self.validating_ctx.as_ref() == Some(&ctx_key) {
            return None;
        }

        self.safety.validation_epoch = self.safety.validation_epoch.wrapping_add(1);
        let epoch = self.safety.validation_epoch;
        self.validating_epoch = Some(epoch);
        self.validating_ctx = Some(ctx_key.clone());
        self.validation_indicator_visible = false;
        Some((epoch, ctx_key, input_path))
    }

    fn try_begin_validation_finish(&mut self, epoch: u64) -> bool {
        if self.safety.validation_epoch != epoch {
            return false;
        }
        self.clear_in_flight_validation();
        self.stale_validation_display.clear();
        self.last_outcome = None;
        self.safety.last_dry_run_passed = false;
        self.safety.last_dry_run_limit = None;
        self.safety.has_pending_verify = false;
        true
    }

    /// Reload run defaults and HSSK-scoped settings after a tool reset (`on_tool_reset`).
    pub fn reload_from_ui_settings(&mut self, ui: &UiSettings, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let hssk_ui = ui
            .get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
            .normalized();
        let registry = self.services.runtime.hssk().registry();
        let (mid, caps) = match registry.get(&hssk_ui.last_module_id) {
            Some(module) => (hssk_ui.last_module_id.clone(), module.capabilities()),
            None => (
                DEFAULT_MODULE_ID.to_string(),
                registry.default_module().capabilities(),
            ),
        };
        let raw_bm = match hssk_ui.mode {
            RunMode::Create => BatchMode::Create,
            RunMode::Update => BatchMode::Update,
            RunMode::Delete => BatchMode::Delete,
        };
        if self.module_id != mid {
            self.pending_count = 0;
        }
        self.module_id = mid;
        self.batch_mode = clamp_batch_mode(raw_bm, caps);
        self.input_path = hssk_ui
            .last_file
            .as_ref()
            .map(PathBuf::from)
            .filter(|p| p.is_file());
        self.delay_secs = ui.batch_defaults.delay;
        self.limit = ui.batch_defaults.limit as usize;
        self.clear_in_flight_validation();
        self.stale_validation_display.clear();
        self.last_applied_validation_ctx = None;
        self.safety = ContextSafetyState::new(ui.batch_defaults.dry_run);
        self.last_outcome = None;
        self.last_autofill = None;
        self.refresh_pending_count(cx);
        cx.emit(BatchJobEvent::InputChanged);
        cx.notify();
    }

    pub fn set_module_id(&mut self, module_id: String, cx: &mut Context<Self>) {
        if self.is_busy() || self.module_id == module_id {
            return;
        }
        if let Some(module) = self.services.runtime.hssk().registry().get(&module_id) {
            self.module_id = module_id.clone();
            self.pending_count = 0;
            let clamped = clamp_batch_mode(self.batch_mode, module.capabilities());
            let was_clamped = clamped != self.batch_mode;
            self.batch_mode = clamped;
            self.clear_in_flight_validation();
            self.stale_validation_display.clear();
            self.last_applied_validation_ctx = None;
            self.safety.reset_for_context_change();
            self.last_outcome = None;
            self.last_autofill = None;
            if let Ok(mut ui) = self.services.ui_settings.lock() {
                let mut hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
                hssk_ui.last_module_id = module_id;
                if was_clamped {
                    hssk_ui.mode = RunMode::Create;
                }
                let _ = ui.set_tool_settings(HSSK_TOOL_ID, &hssk_ui);
            }
            self.services.save_ui_settings();
            self.refresh_pending_count(cx);
            cx.notify();
        }
    }

    pub fn batch_mode(&self) -> BatchMode {
        self.batch_mode
    }

    pub fn set_batch_mode(&mut self, mode: BatchMode, cx: &mut Context<Self>) {
        if self.apply_batch_mode_change(mode) {
            if mode == BatchMode::Create {
                self.refresh_pending_count(cx);
            }
            cx.notify();
        }
    }

    pub fn input_path(&self) -> Option<&PathBuf> {
        self.input_path.as_ref()
    }

    pub fn set_input_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if !self.apply_input_path_change(path.clone()) {
            return;
        }
        if let Some(ref p) = path
            && let Ok(mut ui) = self.services.ui_settings.lock()
        {
            let mut hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
            hssk_ui.last_file = Some(p.display().to_string());
            hssk_ui.push_recent_file(p);
            let _ = ui.set_tool_settings(HSSK_TOOL_ID, &hssk_ui);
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
        self.safety.apply_limit_change(limit);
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

    pub fn last_validation(&self) -> Option<ValidationSummary> {
        self.safety.last_validation
    }

    pub fn display_validated(&self) -> bool {
        self.stale_validation_display.resolve_validated(
            self.is_validating(),
            self.safety.validated_for_current_input,
        )
    }

    pub fn display_validation(&self) -> Option<ValidationSummary> {
        self.stale_validation_display
            .resolve_summary(self.is_validating(), self.safety.last_validation)
    }

    pub fn last_dry_run_passed(&self) -> bool {
        self.safety.last_dry_run_passed
    }

    pub fn has_pending_verify(&self) -> bool {
        self.pending_count > 0 || self.safety.has_pending_verify
    }

    pub fn pending_count(&self) -> usize {
        self.pending_count
    }

    pub fn refresh_pending_count(&mut self, cx: &mut Context<Self>) {
        self.pending_count_epoch = self.pending_count_epoch.wrapping_add(1);
        let epoch = self.pending_count_epoch;
        let module = self.module_id.clone();
        let service = self.services.runtime.hssk().batch_service().clone();
        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move { service.pending_ledger_count(&module) },
            move |controller, result, cx| {
                if let Ok(count) = result
                    && controller.apply_pending_count(epoch, count)
                {
                    cx.notify();
                }
            },
        );
    }

    fn apply_pending_count(&mut self, epoch: u64, count: usize) -> bool {
        if epoch != self.pending_count_epoch {
            return false;
        }
        self.pending_count = count;
        if count == 0 {
            self.safety.has_pending_verify = false;
        }
        true
    }

    pub fn last_outcome(&self) -> Option<&RunOutcome> {
        self.last_outcome.as_ref()
    }

    pub fn is_validating(&self) -> bool {
        self.validating_epoch.is_some()
    }

    pub fn is_validation_indicator_visible(&self) -> bool {
        self.validating_epoch.is_some() && self.validation_indicator_visible
    }

    pub fn is_busy(&self) -> bool {
        self.autofilling || self.running
    }

    pub fn can_cancel(&self) -> bool {
        self.active_cancel.is_some()
    }

    /// Cancel any active batch run.
    pub fn cancel(&mut self) {
        if let Some(tok) = &self.active_cancel {
            tok.cancel();
        }
    }

    /// Run offline Excel + mapping validation via [`HsskValidationService`].
    pub fn validate_current(
        &mut self,
        expected_facility_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some((epoch, ctx_key, input_path)) =
            self.begin_validation(expected_facility_id.clone())
        else {
            return;
        };

        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(VALIDATION_SPINNER_DELAY_MS))
                .await;
            let _ = this.update(cx, |ctrl, cx| {
                if ctrl.validating_epoch == Some(epoch) && !ctrl.validation_indicator_visible {
                    ctrl.validation_indicator_visible = true;
                    cx.notify();
                }
            });
        })
        .detach();

        let mapping_svc = self.services.runtime.hssk().mapping_service().clone();
        let module = self.active_module();
        let mode = self.batch_mode;
        let explicit = self.explicit_mapping.clone();

        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move {
                HsskValidationService::validate_with_profile_for_facility(
                    &mapping_svc,
                    module.as_ref(),
                    mode,
                    &input_path,
                    explicit.as_deref(),
                    expected_facility_id.as_deref(),
                )
            },
            move |this, res, cx| {
                if !this.try_begin_validation_finish(epoch) {
                    return;
                }
                match res {
                    Ok(report) => {
                        let preserve_view_state =
                            this.last_applied_validation_ctx.as_ref() == Some(&ctx_key);
                        this.last_applied_validation_ctx = Some(ctx_key);
                        this.safety.validated_for_current_input = report.is_ok();
                        this.safety.last_validation = Some(ValidationSummary::from_report(&report));
                        cx.emit(BatchJobEvent::Validated {
                            report,
                            preserve_view_state,
                        });
                    }
                    Err(err) => {
                        this.last_applied_validation_ctx = None;
                        this.safety.validated_for_current_input = false;
                        this.safety.last_validation = None;
                        cx.emit(BatchJobEvent::ValidationFailed(err.to_string()));
                    }
                }
                cx.notify();
            },
        );
    }

    /// Enrich blank `Mã hồ sơ` cells offline from SQLite `ledger_entries` via
    /// [`HsskAutofillService`](nexa_tool_hssk::HsskAutofillService).
    pub fn run_autofill(&mut self, output_path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.is_busy() || self.is_validating() {
            return;
        }
        let Some(input_path) = self.input_path.clone() else {
            return;
        };

        self.autofilling = true;
        cx.notify();

        let autofill_svc = self.services.runtime.hssk().autofill_service().clone();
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
    /// via a throttled [`HsskApiClient`](nexa_tool_hssk::HsskApiClient) for remaining
    /// unmatched rows.
    pub fn run_autofill_online(
        &mut self,
        token: Zeroizing<String>,
        profile: Option<ProfileData>,
        output_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() || self.is_validating() {
            return;
        }
        let Some(input_path) = self.input_path.clone() else {
            return;
        };

        let cancel = CancellationToken::new();
        self.active_cancel = Some(cancel.clone());
        self.autofilling = true;
        cx.notify();

        let autofill_svc = self.services.runtime.hssk().autofill_service().clone();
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

    /// Start a dry-run or confirmed live batch execution through
    /// [`HsskBatchService`](nexa_tool_hssk::HsskBatchService).
    pub fn start_batch(
        &mut self,
        execution_mode: ExecutionMode,
        token: Option<Zeroizing<String>>,
        token_exp_unix: Option<i64>,
        profile: Option<ProfileData>,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() || self.is_validating() {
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
        self.last_applied_validation_ctx = None;
        self.stale_validation_display.clear();
        cx.notify();

        let run_limit = self.limit;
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

        let batch_service = self.services.runtime.hssk().batch_service().clone();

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
                let mut drained = drain_batch_messages(&mut rx);
                let finished = drained.terminal.is_some();
                let has_updates = !drained.rows.is_empty()
                    || !drained.logs.is_empty()
                    || drained.latest_progress.is_some()
                    || finished;

                if has_updates {
                    let _ = this.update(cx, |ctrl, cx| {
                        if let Some((done, total)) = drained.latest_progress {
                            ctrl.progress_done = done;
                            ctrl.progress_total = total;
                            cx.emit(BatchJobEvent::Progress { done, total });
                        }
                        if !drained.rows.is_empty() {
                            cx.emit(BatchJobEvent::RowsBatch(drained.rows));
                        }
                        if !drained.logs.is_empty() {
                            cx.emit(BatchJobEvent::LogsBatch(drained.logs));
                        }
                        if let Some(term) = drained.terminal.take() {
                            ctrl.running = false;
                            ctrl.active_cancel = None;
                            match term {
                                Ok(out) => {
                                    ctrl.safety.has_pending_verify =
                                        out.summary.count(RowStatus::PendingVerify) > 0;
                                    let passed = out.dry_run
                                        && !out.summary.aborted
                                        && out.summary.failed_count() == 0
                                        && out.summary.total > 0;
                                    ctrl.safety.record_dry_run_result(passed, run_limit);
                                    ctrl.last_outcome = Some(out.clone());
                                    cx.emit(BatchJobEvent::Finished(out));
                                }
                                Err(err) => {
                                    cx.emit(BatchJobEvent::RunFailed(err));
                                }
                            }
                            ctrl.refresh_pending_count(cx);
                        }
                        cx.notify();
                    });
                }

                if finished || drained.disconnected {
                    let _ = this.update(cx, |ctrl, cx| {
                        if ctrl.running {
                            ctrl.running = false;
                            ctrl.active_cancel = None;
                            ctrl.refresh_pending_count(cx);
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

    use nexa_app::AppRuntime;
    use nexa_platform::config::AppSettings;
    use nexa_platform::secrets::InMemorySecretStore;
    use nexa_platform::storage::SqliteStore;
    use nexa_tool_hssk::{CoercedRowResult, HsskConfig};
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
            module_id: "health-checkup".into(),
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
        state.last_dry_run_limit = Some(5);
        state.has_pending_verify = true;

        state.reset_for_context_change();

        assert!(state.dry_run);
        assert!(!state.retry_pending);
        assert!(!state.validated_for_current_input);
        assert_eq!(state.last_validation, None);
        assert!(!state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, None);
        assert!(!state.has_pending_verify);
        assert_eq!(state.validation_epoch, 1);
    }

    #[test]
    fn clear_check_and_run_state_clears_stale_dry_run_pass_without_touching_dry_run_flag() {
        let mut state = ContextSafetyState::new(false);
        state.retry_pending = true;
        state.validated_for_current_input = true;
        state.last_dry_run_passed = true;
        state.last_dry_run_limit = Some(5);
        state.has_pending_verify = true;

        state.clear_check_and_run_state();

        assert!(!state.dry_run);
        assert!(state.retry_pending);
        assert!(!state.validated_for_current_input);
        assert_eq!(state.last_validation, None);
        assert!(!state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, None);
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

    #[test]
    fn validation_display_cache_preserves_first_snapshot_and_resolves_by_validating_state() {
        let mut cache = ValidationDisplayCache::default();
        let first_summary = ValidationSummary {
            total_rows: 10,
            valid_rows: 9,
            invalid_rows: 1,
            warning_count: 2,
            rows_with_warnings: 2,
            blank_record_id_rows: 0,
        };
        let newer_summary = ValidationSummary {
            total_rows: 5,
            valid_rows: 5,
            invalid_rows: 0,
            warning_count: 0,
            rows_with_warnings: 0,
            blank_record_id_rows: 0,
        };

        cache.capture_if_empty(false, None);
        assert!(!cache.resolve_validated(true, false));
        assert_eq!(cache.resolve_summary(true, None), None);

        cache.capture_if_empty(true, Some(first_summary));
        cache.capture_if_empty(false, None);
        cache.capture_if_empty(false, Some(newer_summary));

        assert!(cache.resolve_validated(true, false));
        assert_eq!(cache.resolve_summary(true, None), Some(first_summary));

        assert!(!cache.resolve_validated(false, false));
        assert_eq!(
            cache.resolve_summary(false, Some(newer_summary)),
            Some(newer_summary)
        );

        cache.clear();
        assert!(!cache.resolve_validated(true, false));
        assert_eq!(cache.resolve_summary(true, None), None);

        cache.capture_if_empty(false, Some(newer_summary));
        assert!(!cache.resolve_validated(true, true));
        assert_eq!(cache.resolve_summary(true, None), Some(newer_summary));
    }

    fn make_test_controller(dir: &tempfile::TempDir) -> BatchJobController {
        let settings = AppSettings::with_dirs(dir.path().join("data"), dir.path().join("cfg"));
        let store = Arc::new(SqliteStore::open_in_memory().unwrap());
        let secrets = Arc::new(InMemorySecretStore::new());
        let runtime = AppRuntime::with_backends(settings, store, secrets, HsskConfig::default());
        let tokio_rt = Arc::new(tokio::runtime::Runtime::new().unwrap());
        let services = AppServices::with_runtime(runtime, UiSettings::default(), tokio_rt);
        BatchJobController::new(services)
    }

    #[test]
    fn module_pending_count_survives_revalidation_and_rejects_older_refreshes() {
        let dir = tempfile::tempdir().unwrap();
        let mut controller = make_test_controller(&dir);
        let namespace = "hssk:health-checkup";
        let store = controller.services.runtime.store().clone();
        store.mark_pending(namespace, "synthetic|", 1.0).unwrap();
        let service = controller.services.runtime.hssk().batch_service().clone();
        let count = service
            .pending_ledger_count(controller.module_id())
            .unwrap();
        assert!(controller.apply_pending_count(0, count));
        assert_eq!(controller.pending_count(), 1);
        assert!(controller.apply_input_path_change(Some(dir.path().join("workbook.xlsx"))));
        let (epoch, _, _) = controller.begin_validation(None).unwrap();
        assert!(controller.try_begin_validation_finish(epoch));
        assert!(controller.has_pending_verify());
        assert_eq!(controller.pending_count(), 1);

        service
            .clear_pending_entry(controller.module_id(), "synthetic|")
            .unwrap();
        controller.pending_count_epoch += 1;
        let count = service
            .pending_ledger_count(controller.module_id())
            .unwrap();
        assert!(controller.apply_pending_count(1, count));
        assert!(!controller.apply_pending_count(0, 1));
        assert!(!controller.has_pending_verify());
        assert_eq!(controller.pending_count(), 0);
    }

    #[test]
    fn reselecting_same_input_while_validating_invalidates_epoch_without_wedging_new_run() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctrl = make_test_controller(&dir);
        let path = dir.path().join("input.xlsx");
        let summary = ValidationSummary {
            total_rows: 4,
            valid_rows: 4,
            invalid_rows: 0,
            warning_count: 0,
            rows_with_warnings: 0,
            blank_record_id_rows: 0,
        };

        assert!(ctrl.apply_input_path_change(Some(path.clone())));
        let (epoch1, _, _) = ctrl
            .begin_validation(None)
            .expect("first validation starts");
        assert!(ctrl.try_begin_validation_finish(epoch1));
        ctrl.safety.validated_for_current_input = true;
        ctrl.safety.last_validation = Some(summary);

        let (epoch2, _, _) = ctrl
            .begin_validation(None)
            .expect("second validation starts");
        ctrl.validation_indicator_visible = true;
        assert!(ctrl.apply_input_path_change(Some(path.clone())));

        assert!(!ctrl.is_validating());
        assert!(!ctrl.is_validation_indicator_visible());
        assert!(ctrl.validating_ctx.is_none());

        let (epoch3, _, _) = ctrl
            .begin_validation(None)
            .expect("re-validation after re-selecting same path must launch");
        assert_ne!(epoch3, epoch2);
        assert!(ctrl.is_validating());
        assert!(ctrl.display_validated());
        assert_eq!(ctrl.display_validation(), Some(summary));
        assert!(!ctrl.is_validated());
        assert_eq!(ctrl.last_validation(), None);

        assert!(!ctrl.try_begin_validation_finish(epoch2));
        assert!(ctrl.is_validating());
        assert_eq!(ctrl.validating_epoch, Some(epoch3));

        assert!(ctrl.try_begin_validation_finish(epoch3));
        assert!(!ctrl.is_validating());
        assert!(!ctrl.display_validated());
        assert_eq!(ctrl.display_validation(), None);
    }

    #[test]
    fn changing_batch_mode_while_validating_clears_in_flight_state_and_preserves_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctrl = make_test_controller(&dir);
        let path = dir.path().join("input.xlsx");
        let summary = ValidationSummary {
            total_rows: 8,
            valid_rows: 7,
            invalid_rows: 1,
            warning_count: 1,
            rows_with_warnings: 1,
            blank_record_id_rows: 2,
        };

        assert!(ctrl.apply_input_path_change(Some(path)));
        ctrl.safety.validated_for_current_input = false;
        ctrl.safety.last_validation = Some(summary);

        let (epoch1, _, _) = ctrl
            .begin_validation(None)
            .expect("initial validation starts");
        ctrl.validation_indicator_visible = true;

        assert!(ctrl.apply_batch_mode_change(BatchMode::Delete));
        assert!(!ctrl.is_validating());
        assert!(!ctrl.is_validation_indicator_visible());
        assert!(!ctrl.try_begin_validation_finish(epoch1));

        let (epoch2, _, _) = ctrl
            .begin_validation(None)
            .expect("delete validation starts");
        assert_eq!(ctrl.display_validation(), Some(summary));
        assert_eq!(ctrl.last_validation(), None);

        assert!(ctrl.apply_batch_mode_change(BatchMode::Create));
        let (epoch3, _, _) = ctrl
            .begin_validation(None)
            .expect("create validation starts");
        assert_eq!(ctrl.display_validation(), Some(summary));
        assert!(!ctrl.try_begin_validation_finish(epoch2));
        assert_eq!(ctrl.validating_epoch, Some(epoch3));

        assert!(ctrl.try_begin_validation_finish(epoch3));
        assert!(!ctrl.is_validating());
        assert_eq!(ctrl.display_validation(), None);
    }

    #[test]
    fn drain_batch_messages_captures_finished_sent_right_before_disconnect() {
        use nexa_tool_hssk::RunSummary;
        use std::collections::HashMap;

        let (tx, mut rx) = mpsc::unbounded_channel();
        let row = RowResult::new(2, Some("0123456789".into()), RowStatus::DryRunOk);
        let log = LogEvent::new(None).with_detail("done");
        let mut counts = HashMap::new();
        counts.insert(RowStatus::DryRunOk, 1);
        let outcome = RunOutcome {
            run_id: "run-1".into(),
            tool_id: HSSK_TOOL_ID.into(),
            workflow_id: DEFAULT_MODULE_ID.into(),
            mode: BatchMode::Create,
            dry_run: true,
            started_at: "2026-12-06T00:00:00Z".into(),
            finished_at: "2026-12-06T00:00:01Z".into(),
            duration_ms: 1000,
            summary: RunSummary {
                total: 1,
                counts,
                run_dir: PathBuf::from("/tmp/run-1"),
                aborted: false,
                abort_reason: String::new(),
            },
            results: vec![row.clone()],
            run_dir: PathBuf::from("/tmp/run-1"),
            has_results_xlsx: true,
            has_failed_rows_xlsx: false,
        };

        tx.send(BatchStreamMsg::Progress(1, 1)).unwrap();
        tx.send(BatchStreamMsg::Row(row)).unwrap();
        tx.send(BatchStreamMsg::Log(log)).unwrap();
        tx.send(BatchStreamMsg::Finished(outcome)).unwrap();
        drop(tx);

        let drained = drain_batch_messages(&mut rx);
        assert_eq!(drained.latest_progress, Some((1, 1)));
        assert_eq!(drained.rows.len(), 1);
        assert_eq!(drained.logs.len(), 1);
        assert!(!drained.disconnected);
        match drained.terminal {
            Some(Ok(out)) => {
                assert_eq!(out.run_id, "run-1");
                assert_eq!(out.summary.total, 1);
            }
            other => panic!("expected Finished outcome, got {other:?}"),
        }

        let after = drain_batch_messages(&mut rx);
        assert!(after.disconnected);
        assert!(after.terminal.is_none());
    }

    #[test]
    fn expanding_limit_clears_last_dry_run_passed_while_shrinking_preserves_it() {
        let mut state = ContextSafetyState::new(true);

        // limit=1 -> 10 clears last_dry_run_passed
        state.record_dry_run_result(true, 1);
        assert!(state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, Some(1));
        state.apply_limit_change(10);
        assert!(!state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, None);

        // limit=1 -> 0 (all rows) clears last_dry_run_passed
        state.record_dry_run_result(true, 1);
        state.apply_limit_change(0);
        assert!(!state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, None);

        // limit=10 -> 5 preserves last_dry_run_passed
        state.record_dry_run_result(true, 10);
        state.apply_limit_change(5);
        assert!(state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, Some(10));

        // limit=0 (all rows) -> 5 preserves last_dry_run_passed
        state.record_dry_run_result(true, 0);
        state.apply_limit_change(5);
        assert!(state.last_dry_run_passed);
        assert_eq!(state.last_dry_run_limit, Some(0));
    }
}
