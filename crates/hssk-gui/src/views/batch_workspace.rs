use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};
use hssk_app::{
    AutofillSummary, BatchMode, ExecutionMode, RunOutcome, TemplateMode, ValidationReport,
    has_resolved_facility_id,
};
use hssk_platform::events::{Language, LogLevel, MessageCode, RowStatus};
use hssk_platform::ui_settings::{RunMode, UiSettings};
use zeroize::Zeroizing;

use crate::app::actions::{ChooseExcel, StartRun, StopRun, ValidateFile};
use crate::app::root::{AppServices, NavTarget};
use crate::app::theme::{SemanticTone, production_banner_colors, recessed_bg, surface_tint};
use crate::components::{
    BannerAction, DropZone, ErrorBanner, ErrorBannerKind, KeyValueGrid, KeyValueItem, PillTabBar,
    PillTabItem, SafetyStep, SafetyStepper, SegmentedControl, SegmentedOption,
};
use crate::controllers::{BatchJobController, BatchJobEvent, SessionController, SessionEvent};
use crate::dialogs::confirm_production::{build_confirm_message, open_confirm_production_dialog};
use crate::i18n::{TextKey, format_mapping_error, render_log, tr};
use crate::views::module_config_panel::{
    ModuleConfigEvent, ModuleConfigPanel, PendingConfigDiscard,
};
use crate::views::results_panel::{CounterBadge, ResultsPanel, ValidationProblem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab {
    Mode(BatchMode),
    Config,
}

#[derive(Debug, Clone)]
pub enum BatchWorkspaceEvent {
    RunCompleted,
    OpenModuleGuide(String),
    DiscardConfigAndNavigate(NavTarget),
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

/// Clinical batch workflow workspace rendered as Linear's flat edge-to-edge hairline bands:
/// module header + file tools, mode/config pill tabs + safety stepper, inline workbook drop strip,
/// safety switch + focal CTA, and edge-to-edge results panel with right row inspector (or per-module Config panel).
pub struct BatchWorkspaceView {
    lang: Language,
    services: AppServices,
    session: Entity<SessionController>,
    batch: Entity<BatchJobController>,
    active_tab: WorkspaceTab,
    config_panel: Entity<ModuleConfigPanel>,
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

        let results_panel = cx.new(|cx| {
            ResultsPanel::new(
                lang,
                initial_ui.splitter_ratio,
                initial_ui.results_split_view,
                window,
                cx,
            )
        });

        let active_tab = WorkspaceTab::Mode(batch.read(cx).batch_mode());
        let initial_module_id = batch.read(cx).module_id().to_string();
        let config_panel = cx.new(|cx| {
            ModuleConfigPanel::new(lang, services.clone(), &initial_module_id, window, cx)
        });
        let obs_config = cx.observe(&config_panel, |_, _, cx| cx.notify());
        let sub_config = cx.subscribe_in(
            &config_panel,
            window,
            |this, _, ev: &ModuleConfigEvent, window, cx| match ev {
                ModuleConfigEvent::MappingUpdated => {
                    this.refresh_facility_from_mapping(cx);
                }
                ModuleConfigEvent::DiscardConfirmed(pending) => match pending {
                    PendingConfigDiscard::Mode(target) => {
                        this.active_tab = WorkspaceTab::Mode(*target);
                        this.batch.update(cx, |b, cx| b.set_batch_mode(*target, cx));
                        this.autofill_summary = None;
                        cx.notify();
                    }
                    PendingConfigDiscard::Nav(target) => {
                        this.config_panel
                            .update(cx, |c, cx| c.discard_edits(window, cx));
                        cx.emit(BatchWorkspaceEvent::DiscardConfigAndNavigate(
                            target.clone(),
                        ));
                    }
                },
            },
        );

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
                let mut has_warning = false;
                let rendered: Vec<String> = logs
                    .iter()
                    .map(|ev| {
                        let line = render_log(ev, lang);
                        if ev.level == LogLevel::Warning {
                            has_warning = true;
                        }
                        if matches!(
                            ev.code,
                            Some(MessageCode::LogTokenShort | MessageCode::LogDrift)
                        ) {
                            has_warning = true;
                            warn_text = Some(line.clone());
                        }
                        line
                    })
                    .collect();
                this.results_panel.update(cx, |p, cx| {
                    for line in &rendered {
                        p.append_log(line, cx);
                    }
                    if has_warning {
                        p.mark_log_warning(cx);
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
                    p.mark_log_warning(cx);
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
            active_tab,
            config_panel,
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
                obs_config,
                sub_config,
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

    pub fn is_config_dirty(&self, cx: &App) -> bool {
        self.config_panel.read(cx).is_dirty(cx)
    }

    pub fn prompt_discard_config_for(&mut self, target: NavTarget, cx: &mut Context<Self>) {
        self.active_tab = WorkspaceTab::Config;
        self.config_panel.update(cx, |c, cx| {
            c.prompt_discard_for(PendingConfigDiscard::Nav(target), cx)
        });
        cx.notify();
    }

    #[allow(dead_code)]
    pub fn discard_config_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config_panel
            .update(cx, |c, cx| c.discard_edits(window, cx));
    }

    pub fn set_module_id(
        &mut self,
        module_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.batch
            .update(cx, |b, cx| b.set_module_id(module_id.clone(), cx));
        self.config_panel
            .update(cx, |c, cx| c.set_module(&module_id, window, cx));
        self.active_tab = WorkspaceTab::Mode(self.batch.read(cx).batch_mode());
        self.autofill_summary = None;
        self.refresh_facility_from_mapping(cx);
        cx.notify();
    }

    pub fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            self.results_panel.update(cx, |p, cx| {
                p.set_language(lang, window, cx);
            });
            self.config_panel.update(cx, |c, cx| {
                c.set_language(lang, cx);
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
        let split_view = self.results_panel.read(cx).is_split_view();
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.delay = self.parsed_delay(cx);
            ui.limit = self.parsed_limit(cx);
            ui.dry_run = b.dry_run();
            ui.mode = run_mode;
            ui.last_module_id = b.module_id().to_string();
            ui.splitter_ratio = self.splitter_ratio(cx);
            ui.results_split_view = split_view;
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
        if self.is_busy(cx) || self.active_tab == WorkspaceTab::Config {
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
        if self.active_tab == WorkspaceTab::Config {
            if self.is_config_dirty(cx) {
                return;
            }
            if let Some(excel) = first_excel_path(paths.paths()) {
                let mode = self.batch.read(cx).batch_mode();
                self.active_tab = WorkspaceTab::Mode(mode);
                self.set_excel_path(excel, cx);
            }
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

    pub fn make_excel_template(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.active_tab == WorkspaceTab::Config {
            return;
        }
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

    pub fn start_validate(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !self.has_file(cx) || self.active_tab == WorkspaceTab::Config {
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
        if self.active_tab == WorkspaceTab::Config
            || self.start_readiness(cx) != StartBlockReason::Ready
        {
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
                mode,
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
            if summary.aborted {
                p.mark_log_warning(cx);
            }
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

    /// Band 1 (`40px`, `border_b_1`): active module title + id tag on left;
    /// `Chọn file Excel…` + `Mẫu Excel…` (in mode tabs) + `?` guide button on right.
    fn render_band1_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let module = b.active_module();
        let module_title = module.display_name(lang);
        let module_id = module.id();
        let field_count = module.schema().fields().len();
        let meta_tag = match lang {
            Language::Vi => format!("{field_count} trường · {module_id}"),
            Language::En => format!("{field_count} fields · {module_id}"),
        };
        let show_file_actions = matches!(self.active_tab, WorkspaceTab::Mode(_));

        h_flex()
            .h_10()
            .flex_shrink_0()
            .px_4()
            .items_center()
            .justify_between()
            .gap_2p5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .truncate()
                            .child(module_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(theme.radius_tokens().sm)
                            .border_1()
                            .border_color(theme.border)
                            .bg(recessed_bg(theme))
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .whitespace_nowrap()
                            .child(meta_tag),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when(show_file_actions, |this| {
                        this.child(
                            Button::new("ws-choose-excel")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::FolderOpen)
                                .label(tr(lang, TextKey::BtnChooseExcel))
                                .tooltip_with_action(
                                    tr(lang, TextKey::TipChooseExcel),
                                    &ChooseExcel,
                                    Some("HsskWorkspace"),
                                )
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.choose_excel(cx);
                                })),
                        )
                        .child(
                            Button::new("ws-template")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::FileSpreadsheet)
                                .label(tr(lang, TextKey::BtnTemplate))
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.make_excel_template(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("ws-module-guide")
                            .ghost()
                            .compact()
                            .small()
                            .icon(IconName::CircleQuestionMark)
                            .label(tr(lang, TextKey::NavGuide))
                            .tooltip(tr(lang, TextKey::TooltipModuleGuide))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(BatchWorkspaceEvent::OpenModuleGuide(
                                    module_id.to_string(),
                                ));
                            })),
                    ),
            )
    }

    /// Band 2 (`40px`, `border_b_1`): `PillTabBar` (`Tạo mới` / `Cập nhật` / `Xoá` / `Cấu hình`)
    /// on left; compact `SafetyStepper` on right (hidden in `Cấu hình`).
    fn render_band2_mode_and_stepper(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let active_tab = self.active_tab;
        let caps = b.active_module().capabilities();
        let logged_in = self.has_valid_token(cx);
        let has_file = b.input_path().is_some();
        let validated = b.is_validated();
        let dry_run = b.dry_run();
        let show_stepper = matches!(active_tab, WorkspaceTab::Mode(_));

        let make_tab =
            |id: &'static str, target: BatchMode, label_key: TextKey, icon: IconName, ok: bool| {
                let ws = cx.entity().downgrade();
                let is_active = matches!(active_tab, WorkspaceTab::Mode(m) if m == target);
                PillTabItem::new(id, tr(lang, label_key), is_active, move |_, cx| {
                    let _ = ws.update(cx, |this, cx| {
                        if this.active_tab == WorkspaceTab::Config && this.is_config_dirty(cx) {
                            this.config_panel.update(cx, |c, cx| {
                                c.prompt_discard_for(PendingConfigDiscard::Mode(target), cx);
                            });
                        } else {
                            this.active_tab = WorkspaceTab::Mode(target);
                            this.batch.update(cx, |b, cx| b.set_batch_mode(target, cx));
                            this.autofill_summary = None;
                            cx.notify();
                        }
                    });
                })
                .icon(icon)
                .disabled(busy || !ok)
            };

        let ws_cfg = cx.entity().downgrade();
        let config_tab = PillTabItem::new(
            "mode-config",
            tr(lang, TextKey::TabModuleConfig),
            active_tab == WorkspaceTab::Config,
            move |_, cx| {
                let _ = ws_cfg.update(cx, |this, cx| {
                    if this.active_tab != WorkspaceTab::Config {
                        this.active_tab = WorkspaceTab::Config;
                        cx.notify();
                    }
                });
            },
        )
        .icon(IconName::SlidersHorizontal)
        .disabled(busy);

        let mode_tabs = PillTabBar::new(vec![
            make_tab(
                "mode-create",
                BatchMode::Create,
                TextKey::ModeCreate,
                IconName::FilePlus,
                caps.supports_create,
            ),
            make_tab(
                "mode-update",
                BatchMode::Update,
                TextKey::ModeUpdate,
                IconName::Pencil,
                caps.supports_update,
            ),
            make_tab(
                "mode-delete",
                BatchMode::Delete,
                TextKey::ModeDelete,
                IconName::Trash,
                caps.supports_delete,
            ),
            config_tab,
        ]);

        let stepper = SafetyStepper::new(vec![
            SafetyStep::new(tr(lang, TextKey::StepperLogin), logged_in, false),
            SafetyStep::new(tr(lang, TextKey::StepperFile), has_file, false),
            SafetyStep::new(tr(lang, TextKey::StepperValidated), validated, false),
            SafetyStep::new(
                if dry_run {
                    tr(lang, TextKey::StepperDryRun)
                } else {
                    tr(lang, TextKey::StepperCommit)
                },
                false,
                !dry_run,
            ),
        ]);

        h_flex()
            .h_10()
            .flex_shrink_0()
            .px_4()
            .items_center()
            .justify_between()
            .gap_3()
            .border_b_1()
            .border_color(theme.border)
            .child(mode_tabs)
            .when(show_stepper, |this| this.child(stepper))
    }

    /// Band 3 (`min_h 42px`, `border_b_1`, `recessed_bg`): inline `DropZone` + `Gần đây ▾` on left;
    /// conditional `Tự điền Mã hồ sơ` + `Kiểm tra` / `Đã kiểm tra` on right.
    fn render_band3_workbook_strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let mode = b.batch_mode();
        let caps = b.active_module().capabilities();
        let input_path = b.input_path().cloned();
        let has_file = input_path.is_some();
        let validated = b.is_validated();

        let (file_label, parent_label) = match input_path.as_ref() {
            Some(path) => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| elide_middle(n, 42))
                    .unwrap_or_else(|| elide_middle(&path.display().to_string(), 42));
                let parent = path
                    .parent()
                    .map(|p| p.display().to_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| elide_middle(&s, 48).into());
                (Some(name.into()), parent)
            }
            None => (None, None),
        };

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
            .small()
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

        let drop_zone = DropZone::new("ws-excel-dropzone", tr(lang, TextKey::LblNoFile))
            .active_file(file_label)
            .secondary_text(parent_label)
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

        let show_autofill =
            caps.supports_autofill && matches!(mode, BatchMode::Update | BatchMode::Delete);

        let validate_disabled = !has_file || busy;
        let validate_icon = if validated {
            IconName::CircleCheck
        } else {
            IconName::FileCheck
        };
        let validate_label = if validated {
            tr(lang, TextKey::LblValidatedBadge)
        } else {
            tr(lang, TextKey::BtnValidate)
        };

        let validate_btn = Button::new("ws-validate")
            .secondary()
            .compact()
            .small()
            .icon(validate_icon)
            .label(validate_label)
            .tooltip_with_action(
                tr(lang, TextKey::TipValidate),
                &ValidateFile,
                Some("HsskWorkspace"),
            )
            .disabled(validate_disabled)
            .on_click(cx.listener(|this, _, _window, cx| {
                this.start_validate(cx);
            }));

        h_flex()
            .min_h(rems(2.625))
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_1p5()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(recessed_bg(theme))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(rems(15.0))
                    .items_center()
                    .gap_1p5()
                    .child(drop_zone)
                    .child(recent_btn),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when(show_autofill, |this| {
                        this.child(
                            Button::new("ws-autofill-record-id")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::WandSparkles)
                                .label(tr(lang, TextKey::BtnAutofillRecordId))
                                .tooltip(tr(lang, TextKey::TipAutofillRecordId))
                                .disabled(!has_file || busy)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.run_autofill(cx);
                                })),
                        )
                    })
                    .child(validate_btn),
            )
    }

    /// Conditional inline strip displaying offline `Mã hồ sơ` autofill summary & actions.
    fn render_autofill_strip(
        &self,
        summary: AutofillSummary,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let open_path = summary.output_path.clone();
        let load_path = summary.output_path.clone();

        v_flex()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(surface_tint(theme.primary, theme.is_dark()))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.primary)
                            .child(format!(
                                "{}: {}",
                                tr(lang, TextKey::MsgAutofillSummary),
                                elide_middle(&summary.output_path.display().to_string(), 54)
                            )),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .child(
                                Button::new("ws-load-autofilled")
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::FileSpreadsheet)
                                    .label(tr(lang, TextKey::BtnLoadAutofilled))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_excel_path(load_path.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("ws-open-autofilled")
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::ExternalLink)
                                    .label(tr(lang, TextKey::BtnOpenAutofilled))
                                    .on_click(move |_, _, _| {
                                        let _ = open::that(&open_path);
                                    }),
                            )
                            .child(
                                Button::new("ws-dismiss-autofill")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .accessibility_label("Dismiss autofill summary")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.autofill_summary = None;
                                        cx.notify();
                                    })),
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
            )
    }

    /// Band 4 (`min_h 44px`, `border_b_1`): `SegmentedControl` safety toggle + delay/limit +
    /// create-only `--retry-pending` on left; ONE focal CTA + `Dừng` on right.
    fn render_band4_execution_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let mode = b.batch_mode();
        let dry_run = b.dry_run();
        let retry_pending = b.retry_pending();
        let readiness = self.start_readiness(cx);
        let start_enabled = readiness == StartBlockReason::Ready;
        let start_tooltip = self.start_tooltip(cx);

        let start_label = if dry_run {
            tr(lang, TextKey::BtnStartDryRun)
        } else {
            match mode {
                BatchMode::Create => tr(lang, TextKey::BtnStartCreateLive),
                BatchMode::Update => tr(lang, TextKey::BtnStartUpdateLive),
                BatchMode::Delete => tr(lang, TextKey::BtnStartDeleteLive),
            }
        };

        let ws_dry = cx.entity().downgrade();
        let ws_live = cx.entity().downgrade();
        let safety_switch = SegmentedControl::new(vec![
            SegmentedOption::new(
                "ws-safety-dryrun",
                tr(lang, TextKey::SafetyModeDryRun),
                dry_run,
                move |_, cx| {
                    let _ = ws_dry.update(cx, |this, cx| {
                        this.batch.update(cx, |b, cx| b.set_dry_run(true, cx));
                        cx.notify();
                    });
                },
            )
            .icon(IconName::ShieldCheck)
            .primary_accent(),
            SegmentedOption::new(
                "ws-safety-live",
                tr(lang, TextKey::SafetyModeLive),
                !dry_run,
                move |_, cx| {
                    let _ = ws_live.update(cx, |this, cx| {
                        this.batch.update(cx, |b, cx| b.set_dry_run(false, cx));
                        cx.notify();
                    });
                },
            )
            .icon(IconName::TriangleAlert)
            .tone(SemanticTone::Danger),
        ])
        .disabled(busy);

        h_flex()
            .min_h_11()
            .flex_shrink_0()
            .px_4()
            .py_1p5()
            .items_center()
            .justify_between()
            .gap_2p5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(safety_switch)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("ws-delay-label")
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tr(lang, TextKey::TipDelay)).build(window, cx)
                                    })
                                    .child(tr(lang, TextKey::LblDelay)),
                            )
                            .child(
                                div().w(rems(3.25)).child(
                                    Input::new(&self.delay_input)
                                        .with_size(Size::Small)
                                        .disabled(busy),
                                ),
                            ),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("ws-limit-label")
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(tr(lang, TextKey::TipLimit)).build(window, cx)
                                    })
                                    .child(tr(lang, TextKey::LblLimit)),
                            )
                            .child(
                                div().w(rems(3.25)).child(
                                    Input::new(&self.limit_input)
                                        .with_size(Size::Small)
                                        .disabled(busy),
                                ),
                            ),
                    )
                    .when(mode == BatchMode::Create, |this| {
                        this.child(
                            Checkbox::new("ws-retry-pending")
                                .xsmall()
                                .label(tr(lang, TextKey::ChkRetryPending))
                                .tooltip(tr(lang, TextKey::TipRetryPending))
                                .checked(retry_pending)
                                .disabled(busy)
                                .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                    this.batch
                                        .update(cx, |b, cx| b.set_retry_pending(*checked, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .child(
                        Button::new("ws-start-run")
                            .compact()
                            .small()
                            .when(dry_run, |b| b.primary().icon(IconName::Play))
                            .when(!dry_run, |b| b.danger().icon(IconName::TriangleAlert))
                            .label(start_label)
                            .tooltip_with_action(start_tooltip, &StartRun, Some("HsskWorkspace"))
                            .disabled(!start_enabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_start_run(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ws-stop-run")
                            .secondary()
                            .compact()
                            .small()
                            .icon(IconName::Square)
                            .label(tr(lang, TextKey::BtnStop))
                            .tooltip_with_action(
                                tr(lang, TextKey::TipStop),
                                &StopRun,
                                Some("HsskWorkspace"),
                            )
                            .disabled(!busy)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.stop_active_job(cx);
                            })),
                    ),
            )
    }
}

impl Render for BatchWorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let is_live = !b.dry_run();

        let show_facility_prompt =
            self.has_valid_token(cx) && mode == BatchMode::Create && !self.has_facility_id(cx);

        let prod_banner_text = match mode {
            BatchMode::Create => tr(lang, TextKey::BannerProductionCreate),
            BatchMode::Update => tr(lang, TextKey::BannerProductionUpdate),
            BatchMode::Delete => tr(lang, TextKey::BannerProductionDelete),
        };
        let (border_color, popover_bg, prod_bg, prod_fg, prod_border) = {
            let theme = cx.theme();
            let (pb, pf, pbd) = production_banner_colors(theme);
            (theme.border, theme.popover, pb, pf, pbd)
        };

        let autofill_strip = self
            .autofill_summary
            .clone()
            .map(|summary| self.render_autofill_strip(summary, cx));

        let facility_strip = show_facility_prompt.then(|| {
            let ws_reload = cx.entity().downgrade();
            div()
                .flex_shrink_0()
                .px_4()
                .py_1p5()
                .border_b_1()
                .border_color(border_color)
                .child(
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
        });

        let notice_strip = self.notice.clone().map(|(kind, text)| {
            let ws = cx.entity().downgrade();
            div()
                .flex_shrink_0()
                .px_4()
                .py_1p5()
                .border_b_1()
                .border_color(border_color)
                .child(ErrorBanner::new(kind, text).on_dismiss(
                    "bw-notice-dismiss",
                    move |_, cx| {
                        let _ = ws.update(cx, |v, cx| {
                            v.notice = None;
                            cx.notify();
                        });
                    },
                ))
        });

        let in_mode_tab = matches!(self.active_tab, WorkspaceTab::Mode(_));

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(popover_bg)
            .child(self.render_band1_header(cx))
            .child(self.render_band2_mode_and_stepper(cx))
            .when(in_mode_tab, |this| {
                this.child(self.render_band3_workbook_strip(cx))
                    .when_some(autofill_strip, |this, el| this.child(el))
                    .child(self.render_band4_execution_bar(cx))
                    .when(is_live, |this| {
                        this.child(
                            h_flex()
                                .h(rems(1.875))
                                .flex_shrink_0()
                                .w_full()
                                .items_center()
                                .justify_center()
                                .gap_2()
                                .px_4()
                                .border_b_1()
                                .border_color(prod_border)
                                .bg(prod_bg)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(prod_fg)
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .with_size(Size::XSmall)
                                        .text_color(prod_fg),
                                )
                                .child(div().truncate().child(prod_banner_text)),
                        )
                    })
                    .when_some(facility_strip, |this, el| this.child(el))
                    .when_some(notice_strip, |this, el| this.child(el))
                    .child(self.results_panel.clone())
            })
            .when(!in_mode_tab, |this| {
                this.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(self.config_panel.clone()),
                )
            })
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
