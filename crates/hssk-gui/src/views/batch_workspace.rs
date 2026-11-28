use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use hssk_app::{
    AutofillSummary, BatchMode, ExecutionMode, RunOutcome, TemplateMode, ValidationReport,
    has_resolved_facility_id,
};
use hssk_platform::events::{Language, MessageCode, RowStatus};
use hssk_platform::ui_settings::{RunMode, UiSettings};
use zeroize::Zeroizing;

use crate::app::root::AppServices;
use crate::app::theme::{SemanticTone, production_banner_colors};
use crate::components::{
    BannerAction, DropZone, ErrorBanner, ErrorBannerKind, KeyValueGrid, KeyValueItem,
};
use crate::controllers::{BatchJobController, BatchJobEvent, SessionController, SessionEvent};
use crate::dialogs::confirm_production::{build_confirm_message, open_confirm_production_dialog};
use crate::i18n::{TextKey, format_mapping_error, render_log, tr};
use crate::views::results_panel::{CounterBadge, ResultsPanel, ValidationProblem};

#[derive(Debug, Clone)]
pub enum BatchWorkspaceEvent {
    RunCompleted,
}

/// Pure pre-run Start button readiness calculation (unit-tested independently).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartBlockReason {
    Ready,
    Busy,
    NeedBoth,
    NeedLogin,
    NeedFile,
    NeedFacility,
}

pub fn evaluate_start_readiness(
    busy: bool,
    has_valid_token: bool,
    has_file: bool,
    mode: BatchMode,
    has_facility_id: bool,
) -> StartBlockReason {
    if busy {
        return StartBlockReason::Busy;
    }
    if !has_valid_token && !has_file {
        return StartBlockReason::NeedBoth;
    }
    if !has_valid_token {
        return StartBlockReason::NeedLogin;
    }
    if !has_file {
        return StartBlockReason::NeedFile;
    }
    if mode == BatchMode::Create && !has_facility_id {
        return StartBlockReason::NeedFacility;
    }
    StartBlockReason::Ready
}

/// Middle-elide a long path to at most `max_chars` Unicode characters.
pub fn elide_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 5 {
        return text.to_string();
    }
    let keep = max_chars - 1;
    let head = keep / 2;
    let tail = keep - head;
    let prefix: String = chars[..head].iter().collect();
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    format!("{prefix}…{suffix}")
}

/// Extract the first `.xlsx` / `.xlsm` path from dropped external paths.
pub fn first_excel_path(paths: &[PathBuf]) -> Option<PathBuf> {
    paths.iter().find_map(|p| {
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        matches!(ext.as_str(), "xlsx" | "xlsm").then(|| p.clone())
    })
}

/// Clinical batch workflow workspace (file drop/pick, autofill, offline validation,
/// dry-run / confirmed live push, and virtualized results + logs).
pub struct BatchWorkspaceView {
    lang: Language,
    services: AppServices,
    session: Entity<SessionController>,
    batch: Entity<BatchJobController>,
    results_panel: Entity<ResultsPanel>,
    delay_input: Entity<InputState>,
    limit_input: Entity<InputState>,
    mapping_default_facility: Option<String>,
    notice: Option<(ErrorBannerKind, String)>,
    autofill_summary: Option<AutofillSummary>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<BatchWorkspaceEvent> for BatchWorkspaceView {}

impl BatchWorkspaceView {
    pub fn new(
        lang: Language,
        services: AppServices,
        session: Entity<SessionController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let batch = cx.new(|_| BatchJobController::new(services.clone()));
        let initial_ui = services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();

        let delay_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("1.0");
            st.set_value(format!("{:.1}", batch.read(cx).delay_secs()), window, cx);
            st
        });
        let limit_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("0");
            st.set_value(batch.read(cx).limit().to_string(), window, cx);
            st
        });

        let sub_delay = cx.subscribe_in(&delay_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                let d = this.parsed_delay(cx);
                this.batch.update(cx, |b, cx| b.set_delay_secs(d, cx));
                cx.notify();
            }
        });
        let sub_limit = cx.subscribe_in(&limit_input, window, |this, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                let l = this.parsed_limit(cx) as usize;
                this.batch.update(cx, |b, cx| b.set_limit(l, cx));
                cx.notify();
            }
        });

        let results_panel =
            cx.new(|cx| ResultsPanel::new(lang, initial_ui.splitter_ratio, window, cx));

        let active_module = batch.read(cx).active_module();
        let mapping_default_facility = services
            .mapping_service
            .extract_default_facility(active_module.as_ref(), None);

        let sub_batch = cx.subscribe(&batch, |this, _, ev: &BatchJobEvent, cx| match ev {
            BatchJobEvent::InputChanged => {
                this.autofill_summary = None;
                cx.notify();
            }
            BatchJobEvent::Validated(report) => {
                this.handle_validation_finished(report, cx);
            }
            BatchJobEvent::ValidationFailed(msg) => {
                this.results_panel.update(cx, |p, cx| {
                    p.flush_now(cx);
                    p.set_status(tr(this.lang, TextKey::LblError), cx);
                });
                this.set_notice(
                    ErrorBannerKind::Error,
                    format!("{}: {msg}", tr(this.lang, TextKey::DlgValidation)),
                    cx,
                );
            }
            BatchJobEvent::Autofilled(summary) => {
                this.autofill_summary = Some(summary.clone());
                this.notice = None;
                cx.notify();
            }
            BatchJobEvent::AutofillFailed(msg) => {
                this.set_notice(ErrorBannerKind::Error, msg.clone(), cx);
            }
            BatchJobEvent::Progress { done, total } => {
                this.results_panel.update(cx, |p, cx| {
                    p.set_progress(*done, *total, cx);
                });
            }
            BatchJobEvent::RowsBatch(rows) => {
                let cloned = rows.clone();
                this.results_panel.update(cx, |p, cx| {
                    p.add_rows(cloned, cx);
                });
            }
            BatchJobEvent::LogsBatch(logs) => {
                let lang = this.lang;
                let mut warn_text = None;
                let rendered: Vec<String> = logs
                    .iter()
                    .map(|ev| {
                        let line = render_log(ev, lang);
                        if matches!(
                            ev.code,
                            Some(MessageCode::LogTokenShort | MessageCode::LogDrift)
                        ) {
                            warn_text = Some(line.clone());
                        }
                        line
                    })
                    .collect();
                this.results_panel.update(cx, |p, cx| {
                    for line in &rendered {
                        p.append_log(line, cx);
                    }
                });
                if let Some(w) = warn_text {
                    this.set_notice(ErrorBannerKind::Warning, w, cx);
                }
            }
            BatchJobEvent::Finished(outcome) => {
                this.handle_run_finished(outcome, cx);
                cx.emit(BatchWorkspaceEvent::RunCompleted);
            }
            BatchJobEvent::RunFailed(msg) => {
                this.results_panel.update(cx, |p, cx| {
                    p.flush_now(cx);
                    p.set_status(tr(this.lang, TextKey::LblError), cx);
                });
                this.set_notice(
                    ErrorBannerKind::Error,
                    format!("{}: {msg}", tr(this.lang, TextKey::DlgRunFailed)),
                    cx,
                );
            }
        });

        let obs_batch = cx.observe(&batch, |_, _, cx| cx.notify());
        let obs_session = cx.observe(&session, |_, _, cx| cx.notify());
        let sub_session = cx.subscribe(&session, |_, _, ev: &SessionEvent, cx| {
            if matches!(
                ev,
                SessionEvent::Authenticated { .. }
                    | SessionEvent::ProfileRefreshed(_)
                    | SessionEvent::SignedOut
            ) {
                cx.notify();
            }
        });

        Self {
            lang,
            services,
            session,
            batch,
            results_panel,
            delay_input,
            limit_input,
            mapping_default_facility,
            notice: None,
            autofill_summary: None,
            _subs: vec![
                sub_delay,
                sub_limit,
                sub_batch,
                obs_batch,
                obs_session,
                sub_session,
            ],
        }
    }

    pub fn is_busy(&self, cx: &App) -> bool {
        self.batch.read(cx).is_busy()
    }

    pub fn has_file(&self, cx: &App) -> bool {
        self.batch.read(cx).input_path().is_some()
    }

    pub fn is_validated(&self, cx: &App) -> bool {
        self.batch.read(cx).is_validated()
    }

    pub fn is_dry_run(&self, cx: &App) -> bool {
        self.batch.read(cx).dry_run()
    }

    pub fn active_module_id(&self, cx: &App) -> String {
        self.batch.read(cx).module_id().to_string()
    }

    pub fn set_module_id(&mut self, module_id: String, cx: &mut Context<Self>) {
        self.batch
            .update(cx, |b, cx| b.set_module_id(module_id, cx));
        self.refresh_facility_from_mapping(cx);
        cx.notify();
    }

    pub fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            self.results_panel.update(cx, |p, cx| {
                p.set_language(lang, window, cx);
            });
            cx.notify();
        }
    }

    pub fn apply_preferences_snapshot(
        &mut self,
        ui: &UiSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delay_s = format!("{:.1}", ui.delay);
        let limit_s = ui.limit.to_string();
        self.delay_input.update(cx, |st, cx| {
            st.set_value(delay_s, window, cx);
        });
        self.limit_input.update(cx, |st, cx| {
            st.set_value(limit_s, window, cx);
        });
        self.batch.update(cx, |b, cx| {
            b.set_delay_secs(ui.delay, cx);
            b.set_limit(ui.limit as usize, cx);
            b.set_dry_run(ui.dry_run, cx);
        });
        self.refresh_facility_from_mapping(cx);
    }

    pub fn splitter_ratio(&self, cx: &App) -> f32 {
        self.results_panel.read(cx).splitter_ratio()
    }

    pub fn persist_run_controls(&self, cx: &App) {
        let b = self.batch.read(cx);
        let run_mode = match b.batch_mode() {
            BatchMode::Create => RunMode::Create,
            BatchMode::Update => RunMode::Update,
            BatchMode::Delete => RunMode::Delete,
        };
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.delay = self.parsed_delay(cx);
            ui.limit = self.parsed_limit(cx);
            ui.dry_run = b.dry_run();
            ui.mode = run_mode;
            ui.last_module_id = b.module_id().to_string();
            ui.splitter_ratio = self.splitter_ratio(cx);
            let _ = ui.save(&self.services.settings);
        }
    }

    pub fn refresh_facility_from_mapping(&mut self, cx: &mut Context<Self>) {
        let module = self.batch.read(cx).active_module();
        self.mapping_default_facility = self
            .services
            .mapping_service
            .extract_default_facility(module.as_ref(), None);
        cx.notify();
    }

    pub fn set_notice(
        &mut self,
        kind: ErrorBannerKind,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.notice = Some((kind, text.into()));
        cx.notify();
    }

    pub fn copy_selected_row(&mut self, cx: &mut Context<Self>) {
        self.results_panel.update(cx, |p, cx| {
            p.copy_selected_row(cx);
        });
    }

    pub fn stop_active_job(&mut self, cx: &mut Context<Self>) {
        self.batch.update(cx, |b, _| b.cancel());
        cx.notify();
    }

    pub fn choose_excel(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        let mut dlg = rfd::AsyncFileDialog::new()
            .set_title(tr(self.lang, TextKey::BtnChooseExcel))
            .add_filter("Excel (*.xlsx, *.xlsm)", &["xlsx", "xlsm"]);

        if let Some(cur) = self.batch.read(cx).input_path() {
            if let Some(parent) = cur.parent()
                && parent.exists()
            {
                dlg = dlg.set_directory(parent);
            }
        } else if let Ok(ui) = self.services.ui_settings.lock()
            && let Some(ref last) = ui.last_file
        {
            let p = PathBuf::from(last);
            if let Some(parent) = p.parent()
                && parent.exists()
            {
                dlg = dlg.set_directory(parent);
            }
        }

        let fut = dlg.pick_file();
        cx.spawn(async move |this, cx| {
            let Some(handle) = fut.await else {
                return;
            };
            let path = handle.path().to_path_buf();
            let _ = this.update(cx, |view, cx| {
                view.set_excel_path(path, cx);
            });
        })
        .detach();
    }

    pub fn set_excel_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.batch
            .update(cx, |b, cx| b.set_input_path(Some(path), cx));
    }

    pub fn handle_dropped_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        if self.is_busy(cx) {
            return;
        }
        if let Some(excel) = first_excel_path(paths.paths()) {
            self.set_excel_path(excel, cx);
        } else {
            self.set_notice(
                ErrorBannerKind::Warning,
                tr(self.lang, TextKey::DropInvalidFile),
                cx,
            );
        }
    }

    fn open_recent_file(&mut self, path_str: String, cx: &mut Context<Self>) {
        let p = PathBuf::from(&path_str);
        if p.exists() {
            self.set_excel_path(p, cx);
            return;
        }
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.recent_files.retain(|x| x != &path_str);
            let _ = ui.save(&self.services.settings);
        }
        let msg = match self.lang {
            Language::Vi => format!("File không còn tồn tại: {path_str}"),
            Language::En => format!("File no longer exists: {path_str}"),
        };
        self.set_notice(ErrorBannerKind::Warning, msg, cx);
    }

    fn make_excel_template(&mut self, cx: &mut Context<Self>) {
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let module_id = b.module_id().to_string();
        let current_input = b.input_path().cloned();
        let lang = self.lang;
        let batch_service = self.services.batch_service.clone();

        let (tpl_mode, default_name) = match mode {
            BatchMode::Create => (TemplateMode::Create, "hssk_template.xlsx"),
            BatchMode::Update => (TemplateMode::Update, "hssk_update_template.xlsx"),
            BatchMode::Delete => (TemplateMode::Delete, "hssk_delete_template.xlsx"),
        };

        let mut dlg = rfd::AsyncFileDialog::new()
            .set_title(tr(lang, TextKey::BtnTemplate))
            .set_file_name(default_name)
            .add_filter("Excel (*.xlsx)", &["xlsx"]);
        if let Some(ref cur) = current_input
            && let Some(parent) = cur.parent()
            && parent.exists()
        {
            dlg = dlg.set_directory(parent);
        }
        let fut = dlg.save_file();

        cx.spawn(async move |this, cx| {
            let Some(handle) = fut.await else {
                return;
            };
            let mut dest = handle.path().to_path_buf();
            if dest
                .extension()
                .and_then(|e| e.to_str())
                .is_none_or(|e| !e.eq_ignore_ascii_case("xlsx"))
            {
                dest.set_extension("xlsx");
            }

            let res = cx
                .background_executor()
                .spawn(async move {
                    batch_service.generate_template(&module_id, tpl_mode, &dest, None, true, true)
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(saved) => {
                    let _ = open::that(&saved);
                    let msg = match view.lang {
                        Language::Vi => format!("Đã tạo mẫu Excel: {}", saved.display()),
                        Language::En => format!("Template saved to: {}", saved.display()),
                    };
                    view.set_notice(ErrorBannerKind::Success, msg, cx);
                }
                Err(err) => {
                    view.set_notice(
                        ErrorBannerKind::Error,
                        format!("{}: {err}", tr(view.lang, TextKey::DlgTemplateError)),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn open_mapping_file(&mut self, cx: &mut Context<Self>) {
        let module = self.batch.read(cx).active_module();
        let mode = self.batch.read(cx).batch_mode();
        let res = match mode {
            BatchMode::Create => self
                .services
                .mapping_service
                .ensure_active_mapping_file(module.as_ref()),
            BatchMode::Update | BatchMode::Delete => self
                .services
                .mapping_service
                .ensure_active_update_overlay_file(module.as_ref()),
        };
        match res {
            Ok(path) => {
                let _ = open::that(&path);
            }
            Err(err) => {
                self.set_notice(
                    ErrorBannerKind::Error,
                    format!(
                        "{}: {}",
                        tr(self.lang, TextKey::DlgMappingError),
                        format_mapping_error(self.lang, &err)
                    ),
                    cx,
                );
            }
        }
    }

    pub fn start_validate(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !self.has_file(cx) {
            return;
        }
        self.notice = None;
        self.results_panel.update(cx, |p, cx| p.reset(true, cx));
        self.batch.update(cx, |b, cx| b.validate_current(cx));
    }

    fn run_autofill(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !self.has_file(cx) {
            return;
        }
        self.notice = None;
        self.autofill_summary = None;
        self.batch.update(cx, |b, cx| b.run_autofill(None, cx));
    }

    fn handle_validation_finished(&mut self, report: &ValidationReport, cx: &mut Context<Self>) {
        let lang = self.lang;
        self.results_panel.update(cx, |p, cx| {
            p.set_progress(report.total_rows, report.total_rows, cx);
            for w in &report.header_warnings {
                p.add_validation_row(
                    ValidationProblem {
                        row_index: 1,
                        identifier: String::new(),
                        errors: vec![],
                        warnings: vec![w.clone()],
                    },
                    cx,
                );
            }
            for row in &report.rows {
                if !row.ok() || !row.warnings.is_empty() {
                    p.add_validation_row(
                        ValidationProblem {
                            row_index: row.row_index,
                            identifier: row.identifier().unwrap_or_default(),
                            errors: row.errors.clone(),
                            warnings: row.warnings.clone(),
                        },
                        cx,
                    );
                }
            }
            p.flush_now(cx);
            if report.invalid_rows == 0 && report.warning_count == 0 {
                p.set_status(tr(lang, TextKey::MsgNoIssues), cx);
            } else {
                let st = match lang {
                    Language::Vi => format!("Kiểm tra xong ({} hàng).", report.total_rows),
                    Language::En => format!("Validation finished ({} rows).", report.total_rows),
                };
                p.set_status(st, cx);
            }
            p.set_counters(
                vec![
                    CounterBadge {
                        label_key: TextKey::CounterValid,
                        count: report.valid_rows,
                        tone: SemanticTone::Success,
                    },
                    CounterBadge {
                        label_key: TextKey::CounterWarns,
                        count: report.warning_count,
                        tone: SemanticTone::Warning,
                    },
                    CounterBadge {
                        label_key: TextKey::CounterInvalid,
                        count: report.invalid_rows,
                        tone: SemanticTone::Danger,
                    },
                ],
                cx,
            );
        });
        cx.notify();
    }

    pub fn request_start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.start_readiness(cx) != StartBlockReason::Ready {
            return;
        }
        self.notice = None;
        let b = self.batch.read(cx);
        let dry_run = b.dry_run();
        let mode = b.batch_mode();
        let validated = b.is_validated();

        if !dry_run {
            let msg = build_confirm_message(self.lang, mode, validated, 0);
            let ws = cx.entity().downgrade();
            open_confirm_production_dialog(
                self.lang,
                msg,
                move |exec_mode, _window, cx| {
                    let _ = ws.update(cx, |view, cx| {
                        view.launch_batch_run(exec_mode, cx);
                    });
                },
                window,
                cx,
            );
        } else {
            self.launch_batch_run(ExecutionMode::DryRun, cx);
        }
    }

    fn launch_batch_run(&mut self, execution_mode: ExecutionMode, cx: &mut Context<Self>) {
        let sess = self.session.read(cx);
        let Some(token_data) = sess
            .token()
            .filter(|t| t.is_valid(self.services.settings.token_exp_skew))
        else {
            return;
        };
        let token_str = Some(Zeroizing::new(token_data.token.clone()));
        let token_exp = token_data.exp;
        let profile = sess.profile().cloned();

        let (module, mode) = {
            let b = self.batch.read(cx);
            (b.active_module(), b.batch_mode())
        };
        if matches!(mode, BatchMode::Update | BatchMode::Delete) {
            match self
                .services
                .mapping_service
                .load_for_mode(module.as_ref(), mode, None)
            {
                Ok(mapping)
                    if !mapping
                        .columns
                        .values()
                        .any(|spec| spec.target == "medicalRecordId" && spec.required) =>
                {
                    let key = if mode == BatchMode::Update {
                        TextKey::MsgUpdateNeedsRecordId
                    } else {
                        TextKey::MsgDeleteNeedsRecordId
                    };
                    self.set_notice(ErrorBannerKind::Error, tr(self.lang, key), cx);
                    return;
                }
                Ok(_) => {}
                Err(err) => {
                    self.set_notice(
                        ErrorBannerKind::Error,
                        format!(
                            "{}: {}",
                            tr(self.lang, TextKey::DlgMappingError),
                            format_mapping_error(self.lang, &err)
                        ),
                        cx,
                    );
                    return;
                }
            }
        }

        let delay = self.parsed_delay(cx);
        let limit = self.parsed_limit(cx) as usize;
        self.batch.update(cx, |b, cx| {
            b.set_delay_secs(delay, cx);
            b.set_limit(limit, cx);
        });
        self.persist_run_controls(cx);

        self.results_panel.update(cx, |p, cx| p.reset(false, cx));
        self.batch.update(cx, |b, cx| {
            b.start_batch(execution_mode, token_str, token_exp, profile, cx);
        });
    }

    fn handle_run_finished(&mut self, outcome: &RunOutcome, cx: &mut Context<Self>) {
        let lang = self.lang;
        let summary = &outcome.summary;
        let processed = outcome.results.len();
        let skipped = summary.count(RowStatus::SkippedAlready);
        let failed_count = summary.failed_count();
        let mut lines = Vec::new();
        let status_line: String;

        if summary.aborted {
            if summary.count(RowStatus::AuthExpired) > 0 {
                lines.push(tr(lang, TextKey::MsgTokenExpiredAbort).to_string());
                status_line = tr(lang, TextKey::LblAbortedToken).to_string();
            } else if summary.count(RowStatus::RateLimited) > 0 {
                lines.push(tr(lang, TextKey::MsgRateLimitedAbort).to_string());
                status_line = tr(lang, TextKey::LblAbortedServer).to_string();
            } else {
                lines.push(tr(lang, TextKey::MsgRunCancelled).to_string());
                status_line = tr(lang, TextKey::LblCancelled).to_string();
            }
            lines.push(match lang {
                Language::Vi => format!(
                    "Đã xử lý {processed}/{} hàng trước khi dừng.",
                    summary.total
                ),
                Language::En => format!(
                    "Processed {processed} of {} rows before stopping.",
                    summary.total
                ),
            });
        } else {
            lines.push(match lang {
                Language::Vi => format!("Hoàn thành — đã xử lý {processed} hàng."),
                Language::En => format!("Done — {processed} rows processed."),
            });
            status_line = match lang {
                Language::Vi => format!("Hoàn thành ({processed} hàng)."),
                Language::En => format!("Finished ({processed} rows)."),
            };
        }

        if skipped > 0 {
            lines.push(match lang {
                Language::Vi => format!(
                    "{skipped} hàng đã gửi trước đó đã được bỏ qua — có thể chạy lại an toàn."
                ),
                Language::En => {
                    format!("{skipped} already-sent row(s) were skipped — safe to re-run.")
                }
            });
        }
        lines.push(match lang {
            Language::Vi => format!("Báo cáo: {}", outcome.run_dir.display()),
            Language::En => format!("Report: {}", outcome.run_dir.display()),
        });

        let summary_log = format!("\n{}", lines.join("\n"));
        let run_dir = outcome.run_dir.clone();
        let has_results = outcome.has_results_xlsx;
        let has_failed = outcome.has_failed_rows_xlsx;

        self.results_panel.update(cx, |p, cx| {
            p.flush_now(cx);
            p.record_run_outcome(run_dir, has_results, has_failed, failed_count, cx);
            p.set_status(status_line, cx);
            p.append_log(&summary_log, cx);
        });
        cx.notify();
    }

    fn parsed_delay(&self, cx: &App) -> f64 {
        self.delay_input
            .read(cx)
            .value()
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.2, 10.0))
            .unwrap_or(1.0)
    }

    fn parsed_limit(&self, cx: &App) -> u32 {
        self.limit_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok()
            .map(|v| v.min(1_000_000))
            .unwrap_or(0)
    }

    fn has_valid_token(&self, cx: &App) -> bool {
        self.session
            .read(cx)
            .token()
            .is_some_and(|t| t.is_valid(self.services.settings.token_exp_skew))
    }

    fn has_facility_id(&self, cx: &App) -> bool {
        has_resolved_facility_id(
            self.session.read(cx).profile(),
            self.mapping_default_facility.as_deref(),
        )
    }

    fn start_readiness(&self, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        evaluate_start_readiness(
            b.is_busy(),
            self.has_valid_token(cx),
            b.input_path().is_some(),
            b.batch_mode(),
            self.has_facility_id(cx),
        )
    }

    fn start_tooltip(&self, cx: &App) -> &'static str {
        match self.start_readiness(cx) {
            StartBlockReason::Ready => tr(self.lang, TextKey::TipStartReady),
            StartBlockReason::Busy => tr(self.lang, TextKey::TipStartBusy),
            StartBlockReason::NeedBoth => tr(self.lang, TextKey::TipStartNeedBoth),
            StartBlockReason::NeedLogin => tr(self.lang, TextKey::TipStartNeedLogin),
            StartBlockReason::NeedFile => tr(self.lang, TextKey::TipStartNeedFile),
            StartBlockReason::NeedFacility => tr(self.lang, TextKey::TipStartNeedFacility),
        }
    }

    fn render_data_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let mode = b.batch_mode();
        let caps = b.active_module().capabilities();
        let input_path = b.input_path().cloned();
        let has_file = input_path.is_some();
        let active_label = input_path
            .as_ref()
            .map(|p| elide_middle(&p.display().to_string(), 56).into());

        let recent_files: Vec<String> = self
            .services
            .ui_settings
            .lock()
            .map(|u| u.recent_files.clone())
            .unwrap_or_default();
        let ws = cx.entity().downgrade();

        let recent_btn = Button::new("ws-recent-files")
            .secondary()
            .compact()
            .dropdown_caret(true)
            .disabled(busy)
            .label(tr(lang, TextKey::BtnRecentFiles))
            .dropdown_menu(move |mut menu, _, _| {
                if recent_files.is_empty() {
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, TextKey::MenuRecentEmpty)).disabled(true),
                    );
                } else {
                    for p in &recent_files {
                        let p_owned = p.clone();
                        let label = elide_middle(p, 54);
                        let ws_click = ws.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let _ = ws_click.update(cx, |v, cx| {
                                v.open_recent_file(p_owned.clone(), cx);
                            });
                        }));
                    }
                }
                menu
            });

        let show_autofill =
            caps.supports_autofill && matches!(mode, BatchMode::Update | BatchMode::Delete);

        let drop_zone = DropZone::new("ws-excel-dropzone", tr(lang, TextKey::LblNoFile))
            .active_file(active_label)
            .disabled(busy)
            .on_click({
                let ws_click = cx.entity().downgrade();
                move |_, cx| {
                    let _ = ws_click.update(cx, |v, cx| v.choose_excel(cx));
                }
            })
            .on_drop({
                let ws_drop = cx.entity().downgrade();
                move |paths, _, cx| {
                    let _ = ws_drop.update(cx, |v, cx| v.handle_dropped_paths(paths, cx));
                }
            });

        v_flex()
            .p(px(12.0))
            .gap(px(8.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::GroupData)),
                    )
                    .when(!has_file, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr(lang, TextKey::DropZonePrompt)),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Button::new("ws-choose-excel")
                            .primary()
                            .compact()
                            .icon(IconName::FolderOpen)
                            .label(tr(lang, TextKey::BtnChooseExcel))
                            .tooltip(tr(lang, TextKey::TipChooseExcel))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.choose_excel(cx);
                            })),
                    )
                    .child(recent_btn)
                    .child(drop_zone)
                    .child(
                        Button::new("ws-make-template")
                            .secondary()
                            .compact()
                            .icon(IconName::FileSpreadsheet)
                            .label(tr(lang, TextKey::BtnTemplate))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.make_excel_template(cx);
                            })),
                    )
                    .child(
                        Button::new("ws-open-mapping")
                            .secondary()
                            .compact()
                            .icon(IconName::FileText)
                            .label(tr(lang, TextKey::BtnOpenMapping))
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.open_mapping_file(cx);
                            })),
                    )
                    .when(show_autofill, |this| {
                        this.child(
                            Button::new("ws-autofill-record-id")
                                .secondary()
                                .compact()
                                .icon(IconName::RefreshCw)
                                .label(tr(lang, TextKey::BtnAutofillRecordId))
                                .tooltip(tr(lang, TextKey::TipAutofillRecordId))
                                .disabled(!has_file || busy)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.run_autofill(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("ws-validate")
                            .secondary()
                            .compact()
                            .icon(IconName::Check)
                            .label(tr(lang, TextKey::BtnValidate))
                            .tooltip(tr(lang, TextKey::TipValidate))
                            .disabled(!has_file || busy)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.start_validate(cx);
                            })),
                    ),
            )
            .when_some(self.autofill_summary.clone(), |this, summary| {
                let open_path = summary.output_path.clone();
                let load_path = summary.output_path.clone();
                let load_label = match lang {
                    Language::Vi => "Nạp file đã điền vào bảng",
                    Language::En => "Load autofilled file",
                };
                this.child(
                    v_flex()
                        .gap(px(8.0))
                        .pt(px(4.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.primary)
                                        .child(format!(
                                            "{}: {}",
                                            tr(lang, TextKey::MsgAutofillSummary),
                                            elide_middle(
                                                &summary.output_path.display().to_string(),
                                                54
                                            )
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            Button::new("ws-load-autofilled")
                                                .primary()
                                                .compact()
                                                .small()
                                                .icon(IconName::FileSpreadsheet)
                                                .label(load_label)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.set_excel_path(load_path.clone(), cx);
                                                })),
                                        )
                                        .child(
                                            Button::new("ws-open-autofilled")
                                                .secondary()
                                                .compact()
                                                .small()
                                                .icon(IconName::ExternalLink)
                                                .label(tr(lang, TextKey::BtnOpenAutofilled))
                                                .on_click(move |_, _, _| {
                                                    let _ = open::that(&open_path);
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            KeyValueGrid::new(vec![
                                KeyValueItem::new(
                                    tr(lang, TextKey::LblAutofillMatched),
                                    summary.matched.to_string(),
                                ),
                                KeyValueItem::new(
                                    tr(lang, TextKey::LblAutofillAlreadyFilled),
                                    summary.already_filled.to_string(),
                                ),
                                KeyValueItem::new(
                                    tr(lang, TextKey::LblAutofillUnmatched),
                                    summary.unmatched.to_string(),
                                )
                                .muted(summary.unmatched == 0),
                            ])
                            .columns(3),
                        ),
                )
            })
    }

    fn render_run_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let mode = b.batch_mode();
        let dry_run = b.dry_run();
        let retry_pending = b.retry_pending();
        let caps = b.active_module().capabilities();
        let readiness = self.start_readiness(cx);
        let start_enabled = readiness == StartBlockReason::Ready;
        let start_tooltip = self.start_tooltip(cx);
        let is_live = !dry_run;

        let start_label = if dry_run {
            tr(lang, TextKey::BtnStartDryRun)
        } else {
            match mode {
                BatchMode::Create => tr(lang, TextKey::BtnStartCreateLive),
                BatchMode::Update => tr(lang, TextKey::BtnStartUpdateLive),
                BatchMode::Delete => tr(lang, TextKey::BtnStartDeleteLive),
            }
        };

        let prod_banner_text = match mode {
            BatchMode::Create => tr(lang, TextKey::BannerProductionCreate),
            BatchMode::Update => tr(lang, TextKey::BannerProductionUpdate),
            BatchMode::Delete => tr(lang, TextKey::BannerProductionDelete),
        };
        let (prod_bg, prod_fg, prod_border) = production_banner_colors(theme);

        let mode_btn =
            |id: &'static str, target: BatchMode, label_key: TextKey, supported: bool| {
                let active = mode == target;
                Button::new(id)
                    .compact()
                    .small()
                    .disabled(busy || !supported)
                    .tooltip(tr(lang, TextKey::TipMode))
                    .when(active, |b| b.primary())
                    .when(!active, |b| b.secondary())
                    .label(tr(lang, label_key))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.batch.update(cx, |b, cx| b.set_batch_mode(target, cx));
                        this.autofill_summary = None;
                        cx.notify();
                    }))
            };

        let show_facility_prompt =
            self.has_valid_token(cx) && mode == BatchMode::Create && !self.has_facility_id(cx);

        v_flex()
            .p(px(12.0))
            .gap(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(if is_live { prod_border } else { theme.border })
            .bg(theme.popover)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(tr(lang, TextKey::GroupRun)),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(tr(lang, TextKey::LblMode)),
                                    )
                                    .child(mode_btn(
                                        "mode-create",
                                        BatchMode::Create,
                                        TextKey::ModeCreate,
                                        caps.supports_create,
                                    ))
                                    .child(mode_btn(
                                        "mode-update",
                                        BatchMode::Update,
                                        TextKey::ModeUpdate,
                                        caps.supports_update,
                                    ))
                                    .child(mode_btn(
                                        "mode-delete",
                                        BatchMode::Delete,
                                        TextKey::ModeDelete,
                                        caps.supports_delete,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("ws-delay-label")
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tr(lang, TextKey::TipDelay))
                                                    .build(window, cx)
                                            })
                                            .child(tr(lang, TextKey::LblDelay)),
                                    )
                                    .child(
                                        div().w(px(64.0)).child(
                                            Input::new(&self.delay_input)
                                                .with_size(Size::Small)
                                                .disabled(busy),
                                        ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("ws-limit-label")
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(tr(lang, TextKey::TipLimit))
                                                    .build(window, cx)
                                            })
                                            .child(tr(lang, TextKey::LblLimit)),
                                    )
                                    .child(
                                        div().w(px(72.0)).child(
                                            Input::new(&self.limit_input)
                                                .with_size(Size::Small)
                                                .disabled(busy),
                                        ),
                                    ),
                            )
                            .child(
                                Checkbox::new("ws-dry-run")
                                    .label(tr(lang, TextKey::ChkDryRun))
                                    .tooltip(tr(lang, TextKey::TipDryRun))
                                    .checked(dry_run)
                                    .disabled(busy)
                                    .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                        this.batch.update(cx, |b, cx| b.set_dry_run(*checked, cx));
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Button::new("ws-start-run")
                                    .compact()
                                    .when(dry_run, |b| b.primary().icon(IconName::Play))
                                    .when(!dry_run, |b| b.danger().icon(IconName::TriangleAlert))
                                    .label(start_label)
                                    .tooltip(start_tooltip)
                                    .disabled(!start_enabled)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.request_start_run(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("ws-stop-run")
                                    .secondary()
                                    .compact()
                                    .icon(IconName::Square)
                                    .label(tr(lang, TextKey::BtnStop))
                                    .tooltip(tr(lang, TextKey::TipStop))
                                    .disabled(!busy)
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.stop_active_job(cx);
                                    })),
                            ),
                    ),
            )
            .when(mode == BatchMode::Create, |this| {
                this.child(
                    h_flex().items_center().gap(px(8.0)).child(
                        Checkbox::new("ws-retry-pending")
                            .label(tr(lang, TextKey::ChkRetryPending))
                            .tooltip(tr(lang, TextKey::TipRetryPending))
                            .checked(retry_pending)
                            .disabled(busy)
                            .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                this.batch
                                    .update(cx, |b, cx| b.set_retry_pending(*checked, cx));
                                cx.notify();
                            })),
                    ),
                )
            })
            .when(show_facility_prompt, |this| {
                let ws_reload = cx.entity().downgrade();
                this.child(
                    ErrorBanner::new(
                        ErrorBannerKind::Warning,
                        tr(lang, TextKey::InlineFacilityMissing),
                    )
                    .action(BannerAction {
                        id: gpui_kit::ElementId::Name("ws-reload-mapping-facility".into()),
                        label: tr(lang, TextKey::BtnReloadMapping).into(),
                        icon: Some(IconName::RefreshCw),
                        on_click: std::rc::Rc::new(move |_, cx| {
                            let _ = ws_reload.update(cx, |v, cx| {
                                v.refresh_facility_from_mapping(cx);
                            });
                        }),
                    }),
                )
            })
            .when(is_live, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(prod_border)
                        .bg(prod_bg)
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(prod_fg)
                        .child(prod_banner_text),
                )
            })
    }
}

impl Render for BatchWorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice_el = self.notice.clone().map(|(kind, text)| {
            let ws = cx.entity().downgrade();
            ErrorBanner::new(kind, text).on_dismiss("bw-notice-dismiss", move |_, cx| {
                let _ = ws.update(cx, |v, cx| {
                    v.notice = None;
                    cx.notify();
                });
            })
        });

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(px(10.0))
            .when_some(notice_el, |this, el| this.child(el))
            .child(self.render_data_card(cx))
            .child(self.render_run_card(cx))
            .child(self.results_panel.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elide_middle_preserves_short_strings_and_truncates_long_paths() {
        assert_eq!(elide_middle("short.xlsx", 20), "short.xlsx");
        let long = "/Users/clinic/Documents/2026/Q4/kham_suc_khoe_dinh_ky_benh_nhan.xlsx";
        let elided = elide_middle(long, 30);
        assert!(elided.chars().count() <= 30);
        assert!(elided.contains('…'));
        assert!(elided.ends_with(".xlsx"));
    }

    #[test]
    fn first_excel_path_accepts_xlsx_xlsm_and_rejects_others() {
        let non_excel = vec![
            PathBuf::from("/tmp/report.pdf"),
            PathBuf::from("/tmp/a.csv"),
        ];
        assert_eq!(first_excel_path(&non_excel), None);

        let mixed = vec![
            PathBuf::from("/tmp/notes.txt"),
            PathBuf::from("/tmp/patients.XLSM"),
        ];
        assert_eq!(
            first_excel_path(&mixed),
            Some(PathBuf::from("/tmp/patients.XLSM"))
        );
    }

    #[test]
    fn start_readiness_enforces_create_mode_facility_guard() {
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Create, false),
            StartBlockReason::NeedFacility
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Update, false),
            StartBlockReason::Ready
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Delete, false),
            StartBlockReason::Ready
        );
        assert_eq!(
            evaluate_start_readiness(true, true, true, BatchMode::Create, true),
            StartBlockReason::Busy
        );
        assert_eq!(
            evaluate_start_readiness(false, false, false, BatchMode::Create, true),
            StartBlockReason::NeedBoth
        );
        assert_eq!(
            evaluate_start_readiness(false, false, true, BatchMode::Create, true),
            StartBlockReason::NeedLogin
        );
        assert_eq!(
            evaluate_start_readiness(false, true, false, BatchMode::Create, true),
            StartBlockReason::NeedFile
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Create, true),
            StartBlockReason::Ready
        );
    }
}
