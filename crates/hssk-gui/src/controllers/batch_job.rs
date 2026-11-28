use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{Context, EventEmitter};
use hssk_app::{
    AutofillSummary, BatchMode, BatchRunRequest, Callbacks, ClinicalModule, DEFAULT_MODULE_ID,
    ExecutionMode, RowResult, RunOutcome, ValidationReport, ValidationService,
};
use hssk_platform::auth::ProfileData;
use hssk_platform::events::LogEvent;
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
    InputChanged(Option<PathBuf>),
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

/// GPUI entity controller driving workbook validation, offline `Mã hồ sơ` autofill,
/// and throttled batch execution via `hssk-app`.
pub struct BatchJobController {
    services: AppServices,
    module_id: String,
    batch_mode: BatchMode,
    input_path: Option<PathBuf>,
    explicit_mapping: Option<PathBuf>,
    dry_run: bool,
    delay_secs: f64,
    limit: usize,
    retry_pending: bool,
    reset_ledger: bool,
    validated_for_current_input: bool,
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
                let bm = match u.mode {
                    hssk_platform::ui_settings::RunMode::Create => BatchMode::Create,
                    hssk_platform::ui_settings::RunMode::Update => BatchMode::Update,
                    hssk_platform::ui_settings::RunMode::Delete => BatchMode::Delete,
                };
                let mid = if services.registry.get(&u.last_module_id).is_some() {
                    u.last_module_id.clone()
                } else {
                    DEFAULT_MODULE_ID.to_string()
                };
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
            dry_run,
            delay_secs,
            limit,
            retry_pending: false,
            reset_ledger: false,
            validated_for_current_input: false,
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
        if self.services.registry.get(&module_id).is_some() {
            self.module_id = module_id.clone();
            self.validated_for_current_input = false;
            self.last_autofill = None;
            if let Ok(mut ui) = self.services.ui_settings.lock() {
                ui.last_module_id = module_id;
            }
            self.services.save_ui_settings();
            cx.notify();
        }
    }

    pub fn batch_mode(&self) -> BatchMode {
        self.batch_mode
    }

    pub fn set_batch_mode(&mut self, mode: BatchMode, cx: &mut Context<Self>) {
        if self.is_busy() || self.batch_mode == mode {
            return;
        }
        self.batch_mode = mode;
        self.validated_for_current_input = false;
        cx.notify();
    }

    pub fn input_path(&self) -> Option<&PathBuf> {
        self.input_path.as_ref()
    }

    pub fn set_input_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.input_path = path.clone();
        self.validated_for_current_input = false;
        self.last_autofill = None;
        if let Some(ref p) = path
            && let Ok(mut ui) = self.services.ui_settings.lock()
        {
            ui.last_file = Some(p.display().to_string());
            ui.push_recent_file(p);
        }
        self.services.save_ui_settings();
        cx.emit(BatchJobEvent::InputChanged(path));
        cx.notify();
    }

    pub fn set_explicit_mapping(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.explicit_mapping = path;
        self.validated_for_current_input = false;
        cx.notify();
    }

    pub fn dry_run(&self) -> bool {
        self.dry_run
    }

    pub fn set_dry_run(&mut self, dry_run: bool, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        self.dry_run = dry_run;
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
        self.retry_pending
    }

    pub fn set_retry_pending(&mut self, retry: bool, cx: &mut Context<Self>) {
        self.retry_pending = retry;
        cx.notify();
    }

    pub fn reset_ledger(&self) -> bool {
        self.reset_ledger
    }

    pub fn set_reset_ledger(&mut self, reset: bool, cx: &mut Context<Self>) {
        self.reset_ledger = reset;
        cx.notify();
    }

    pub fn is_validated(&self) -> bool {
        self.validated_for_current_input
    }

    pub fn is_busy(&self) -> bool {
        self.validating || self.autofilling || self.running
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.progress_done, self.progress_total)
    }

    pub fn last_autofill(&self) -> Option<&AutofillSummary> {
        self.last_autofill.as_ref()
    }

    pub fn last_outcome(&self) -> Option<&RunOutcome> {
        self.last_outcome.as_ref()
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
            |this, res, cx| {
                this.validating = false;
                match res {
                    Ok(report) => {
                        this.validated_for_current_input = report.is_ok();
                        cx.emit(BatchJobEvent::Validated(report));
                    }
                    Err(err) => {
                        this.validated_for_current_input = false;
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
            retry_pending: self.retry_pending,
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

        let batch_service = hssk_app::BatchService::with_store(
            self.services.settings.clone(),
            self.services.registry.clone(),
            self.services.store.clone(),
        );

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
