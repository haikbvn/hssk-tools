mod actions;
mod banners;
mod preflight;
mod render;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use preflight::parse_limit_input;
#[allow(unused_imports)]
pub use preflight::{
    evaluate_start_readiness, facility_banner_actions, has_account_facility_id,
    has_facility_id_for_run,
};

use std::path::PathBuf;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Subscription, Window};
use nexa_platform::events::{Language, LogLevel, MessageCode};
use nexa_platform::ui_settings::{RunMode, UiSettings};
use nexa_sdk::NexaTool;
use nexa_tool_hssk::{
    AutofillSummary, BatchMode, CatalogSyncStatus, ClinicalModule, GuideSection, HSSK_TOOL_ID,
    HsskTool, HsskUiSettings, ModuleCapabilities, TemplateGenerationResult,
};

use crate::i18n::{TextKey, render_log, tr};
use crate::shared::components::ErrorBannerKind;
use crate::shell::root::AppServices;
use crate::tools::NavTarget;
use crate::tools::hssk::controllers::batch_job::ValidationSummary;
use crate::tools::hssk::controllers::batch_job::effective_row_count;
use crate::tools::hssk::controllers::{
    BatchJobController, BatchJobEvent, HsskSessionController, SessionEvent,
};
use crate::tools::hssk::module_config_panel::{
    ModuleConfigEvent, ModuleConfigPanel, PendingConfigDiscard,
};
use crate::tools::hssk::results_panel::{ResultsPanel, ResultsPanelEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceTab {
    Mode(BatchMode),
    Config,
    Guide,
}

/// Build the ordered list of visible tabs in Band 2, hiding unsupported batch modes.
pub fn visible_workspace_tabs(caps: &ModuleCapabilities) -> Vec<WorkspaceTab> {
    let mut tabs = Vec::with_capacity(5);
    if caps.supports_create {
        tabs.push(WorkspaceTab::Mode(BatchMode::Create));
    }
    if caps.supports_update {
        tabs.push(WorkspaceTab::Mode(BatchMode::Update));
    }
    if caps.supports_delete {
        tabs.push(WorkspaceTab::Mode(BatchMode::Delete));
    }
    tabs.push(WorkspaceTab::Config);
    tabs.push(WorkspaceTab::Guide);
    tabs
}

pub(super) fn resolve_mode_switch_transition(
    prev_mode: BatchMode,
    actual_mode: BatchMode,
    mapping_changed_in_config: bool,
    session_changed_in_config: bool,
) -> (WorkspaceTab, bool, bool) {
    let mode_changed = actual_mode != prev_mode;
    let should_validate = mode_changed || mapping_changed_in_config || session_changed_in_config;
    (
        WorkspaceTab::Mode(actual_mode),
        mode_changed,
        should_validate,
    )
}

/// Combine tool-level HSSK guide sections with the active clinical module's sections.
pub fn hssk_inline_guide_sections(
    module: &dyn ClinicalModule,
    lang: Language,
) -> Vec<GuideSection> {
    let tool = HsskTool::new();
    let tool_sections = tool.user_guide(lang);
    let module_sections = module.user_guide(lang);
    let mut combined = Vec::with_capacity(tool_sections.len() + module_sections.len());
    combined.extend_from_slice(tool_sections);
    combined.extend_from_slice(module_sections);
    combined
}

#[derive(Debug, Clone)]
pub enum BatchWorkspaceEvent {
    RunCompleted,
    DiscardConfigAndNavigate(NavTarget),
    RequestSignIn,
    RetryProfile,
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
    InvalidLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FacilityBannerActionKind {
    RetryProfile,
    OpenConfig,
    SignIn,
}

/// Apply HSSK-scoped run controls into `UiSettings` without touching global `batch_defaults`.
pub(crate) fn apply_hssk_run_controls(
    ui: &mut UiSettings,
    run_mode: RunMode,
    module_id: &str,
    splitter_ratio: f32,
    results_split_view: bool,
) {
    let mut hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
    hssk_ui.mode = run_mode;
    hssk_ui.last_module_id = module_id.to_string();
    hssk_ui.splitter_ratio = splitter_ratio;
    hssk_ui.results_split_view = results_split_view;
    let _ = ui.set_tool_settings(HSSK_TOOL_ID, &hssk_ui);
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

/// Format the Band 4 Advanced Options button label with an inline summary of active overrides.
pub fn format_advanced_options_label(lang: Language, limit: usize, delay_secs: f64) -> String {
    let base = tr(lang, TextKey::BtnAdvancedOptions);
    let has_custom_delay = (delay_secs - 1.0).abs() > 0.05;
    match (limit > 0, has_custom_delay, lang) {
        (true, true, Language::Vi) => format!("{base} · Giới hạn {limit} · {delay_secs:.1}s"),
        (true, true, Language::En) => format!("{base} · Limit {limit} · {delay_secs:.1}s"),
        (true, false, Language::Vi) => format!("{base} · Giới hạn {limit}"),
        (true, false, Language::En) => format!("{base} · Limit {limit}"),
        (false, true, _) => format!("{base} · {delay_secs:.1}s"),
        (false, false, _) => base.to_string(),
    }
}

pub(super) fn format_advanced_options_label_for_input(
    lang: Language,
    limit: Result<u32, ()>,
    delay_secs: f64,
) -> String {
    match limit {
        Ok(l) => format_advanced_options_label(lang, l as usize, delay_secs),
        Err(()) => {
            let base = tr(lang, TextKey::BtnAdvancedOptions);
            let has_custom_delay = (delay_secs - 1.0).abs() > 0.05;
            let invalid = match lang {
                Language::Vi => "Giới hạn không hợp lệ",
                Language::En => "Invalid limit",
            };
            if has_custom_delay {
                format!("{base} · {invalid} · {delay_secs:.1}s")
            } else {
                format!("{base} · {invalid}")
            }
        }
    }
}

/// Format the Band 4 focal Start CTA label, appending effective row count when validated.
pub fn format_start_cta_label(
    lang: Language,
    dry_run: bool,
    mode: BatchMode,
    last_validation: Option<ValidationSummary>,
    limit: usize,
) -> String {
    let base = if dry_run {
        tr(lang, TextKey::BtnStartDryRun)
    } else {
        match mode {
            BatchMode::Create => tr(lang, TextKey::BtnStartCreateLive),
            BatchMode::Update => tr(lang, TextKey::BtnStartUpdateLive),
            BatchMode::Delete => tr(lang, TextKey::BtnStartDeleteLive),
        }
    };
    let Some(val) = last_validation else {
        return base.to_string();
    };
    let count = effective_row_count(val.total_rows, limit);
    match lang {
        Language::Vi => format!("{base} ({count} dòng)"),
        Language::En => {
            if count == 1 {
                format!("{base} (1 row)")
            } else {
                format!("{base} ({count} rows)")
            }
        }
    }
}

/// Format the matched cell count in the autofill summary strip, appending an
/// offline + online breakdown whenever online lookup matched one or more rows.
pub fn format_autofill_matched_value(lang: Language, summary: &AutofillSummary) -> String {
    if summary.matched_online > 0 {
        format!(
            "{} ({} {} · {} {})",
            summary.matched,
            summary.matched_offline,
            tr(lang, TextKey::LblAutofillOfflineTag),
            summary.matched_online,
            tr(lang, TextKey::LblAutofillOnlineTag),
        )
    } else {
        summary.matched.to_string()
    }
}

/// Format the template saved banner message with localized catalog sync status.
pub fn format_template_saved_notice(lang: Language, res: &TemplateGenerationResult) -> String {
    let prefix = tr(lang, TextKey::MsgTemplateSavedPrefix);
    let path_disp = res.path.display();
    match &res.catalog_status {
        CatalogSyncStatus::NotApplicable => format!("{prefix} {path_disp}"),
        CatalogSyncStatus::SyncedLive { .. } => {
            format!(
                "{prefix} {path_disp} · {}",
                tr(lang, TextKey::CatalogStatusSyncedLive)
            )
        }
        CatalogSyncStatus::CachedFresh { .. } => {
            format!(
                "{prefix} {path_disp} · {}",
                tr(lang, TextKey::CatalogStatusCachedFresh)
            )
        }
        CatalogSyncStatus::OfflineSeedFallback { .. } => {
            format!(
                "{prefix} {path_disp} · {}",
                tr(lang, TextKey::CatalogStatusOfflineSeed)
            )
        }
    }
}

/// Format the results panel validation status line with a `HH:MM:SS` timestamp.
pub fn format_validation_status(
    lang: Language,
    total_rows: usize,
    is_clean: bool,
    timestamp: &str,
) -> String {
    if is_clean {
        format!(
            "{} · {timestamp}",
            tr(lang, TextKey::MsgNoIssues).trim_end_matches('.')
        )
    } else {
        match lang {
            Language::Vi => format!("Kiểm tra xong ({total_rows} hàng) · {timestamp}"),
            Language::En => format!("Validation finished ({total_rows} rows) · {timestamp}"),
        }
    }
}

/// Clinical batch workflow workspace rendered as Linear's flat edge-to-edge hairline bands:
/// module header + file tools, mode/config pill tabs + safety stepper, inline workbook drop strip,
/// safety switch + focal CTA, and edge-to-edge results panel with right row inspector (or per-module Config panel).
pub struct BatchWorkspaceView {
    pub(super) lang: Language,
    pub(super) services: AppServices,
    pub(super) session: Entity<HsskSessionController>,
    pub(super) batch: Entity<BatchJobController>,
    pub(super) active_tab: WorkspaceTab,
    pub(super) config_panel: Entity<ModuleConfigPanel>,
    pub(super) results_panel: Entity<ResultsPanel>,
    pub(super) delay_input: Entity<InputState>,
    pub(super) limit_input: Entity<InputState>,
    pub(super) mapping_default_facility: Option<String>,
    pub(super) mapping_changed_in_config: bool,
    pub(super) session_changed_in_config: bool,
    pub(super) notice: Option<(ErrorBannerKind, String)>,
    pub(super) autofill_summary: Option<AutofillSummary>,
    pub(super) advanced_open: bool,
    pub(super) workflow_banner_dismissed: bool,
    pub(super) retry_count_loading: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<BatchWorkspaceEvent> for BatchWorkspaceView {}

impl BatchWorkspaceView {
    pub fn new(
        lang: Language,
        services: AppServices,
        session: Entity<HsskSessionController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let batch = cx.new(|cx| {
            let mut controller = BatchJobController::new(services.clone());
            controller.refresh_pending_count(cx);
            controller
        });
        let initial_hssk_ui = services
            .ui_settings
            .lock()
            .map(|u| {
                u.get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                    .normalized()
            })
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
                if let Ok(l) = this.parsed_limit(cx) {
                    this.batch.update(cx, |b, cx| b.set_limit(l as usize, cx));
                }
                cx.notify();
            }
        });

        let results_panel = cx.new(|cx| {
            ResultsPanel::new(
                lang,
                initial_hssk_ui.splitter_ratio,
                initial_hssk_ui.results_split_view,
                window,
                cx,
            )
        });
        let sub_results = cx.subscribe_in(
            &results_panel,
            window,
            |this, _, ev: &ResultsPanelEvent, _window, cx| match ev {
                ResultsPanelEvent::LoadFailedRowsRequested(path) => {
                    this.set_excel_path(path.clone(), cx);
                }
            },
        );

        let active_tab = WorkspaceTab::Mode(batch.read(cx).batch_mode());
        let initial_module_id = batch.read(cx).module_id().to_string();
        let config_panel = cx.new(|cx| {
            ModuleConfigPanel::new(
                lang,
                services.clone(),
                session.clone(),
                &initial_module_id,
                window,
                cx,
            )
        });
        let obs_config = cx.observe(&config_panel, |_, _, cx| cx.notify());
        let sub_config = cx.subscribe_in(
            &config_panel,
            window,
            |this, _, ev: &ModuleConfigEvent, window, cx| match ev {
                ModuleConfigEvent::MappingUpdated => {
                    this.mapping_changed_in_config = true;
                    this.refresh_facility_from_mapping(cx);
                }
                ModuleConfigEvent::DiscardConfirmed(pending) => match pending {
                    PendingConfigDiscard::Mode(target) => {
                        this.switch_to_mode(*target, cx);
                    }
                    PendingConfigDiscard::Guide => {
                        this.active_tab = WorkspaceTab::Guide;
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
            .runtime
            .hssk()
            .mapping_service()
            .extract_default_facility(active_module.as_ref(), None);

        let sub_batch = cx.subscribe_in(
            &batch,
            window,
            |this, _, ev: &BatchJobEvent, window, cx| match ev {
                BatchJobEvent::InputChanged => {
                    this.autofill_summary = None;
                    cx.notify();
                }
                BatchJobEvent::Validated {
                    report,
                    preserve_view_state,
                } => {
                    this.notice = None;
                    this.workflow_banner_dismissed = false;
                    this.handle_validation_finished(report, *preserve_view_state, window, cx);
                }
                BatchJobEvent::ValidationFailed(msg) => {
                    this.results_panel.update(cx, |p, cx| {
                        p.set_validation_failed(tr(this.lang, TextKey::LblError), window, cx)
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
                    this.workflow_banner_dismissed = false;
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
                    this.workflow_banner_dismissed = false;
                    this.handle_run_finished(outcome, cx);
                    cx.emit(BatchWorkspaceEvent::RunCompleted);
                }
                BatchJobEvent::RunFailed(msg) => {
                    this.workflow_banner_dismissed = false;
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
            },
        );

        let obs_batch = cx.observe(&batch, |_, _, cx| cx.notify());
        let obs_session = cx.observe(&session, |_, _, cx| cx.notify());
        let sub_session = cx.subscribe(&session, |this, _, ev: &SessionEvent, cx| {
            if matches!(
                ev,
                SessionEvent::Authenticated { .. }
                    | SessionEvent::ProfileRefreshed(_)
                    | SessionEvent::SignedOut
            ) {
                if !matches!(this.active_tab, WorkspaceTab::Mode(_)) {
                    this.session_changed_in_config = true;
                } else if this.has_file(cx) && !this.is_busy(cx) {
                    this.start_validate(cx);
                }
                cx.notify();
            }
        });

        if batch.read(cx).input_path().is_some() {
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |view, cx| view.start_validate(cx));
            })
            .detach();
        }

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
            mapping_changed_in_config: false,
            session_changed_in_config: false,
            notice: None,
            autofill_summary: None,
            advanced_open: false,
            workflow_banner_dismissed: false,
            retry_count_loading: false,
            _subs: vec![
                sub_delay,
                sub_limit,
                sub_batch,
                sub_results,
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

    pub fn active_batch_mode(&self, cx: &App) -> BatchMode {
        self.batch.read(cx).batch_mode()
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

    fn clamped_mode_tab(&self, cx: &App) -> WorkspaceTab {
        WorkspaceTab::Mode(self.batch.read(cx).batch_mode())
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
        self.active_tab = self.clamped_mode_tab(cx);
        self.autofill_summary = None;
        self.workflow_banner_dismissed = false;
        self.refresh_facility_from_mapping(cx);
        cx.notify();
    }

    pub fn load_workbook_for_mode(
        &mut self,
        module_id: String,
        mode: BatchMode,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            return;
        }
        if self.active_module_id(cx) != module_id {
            self.set_module_id(module_id, window, cx);
        }
        self.batch.update(cx, |b, cx| b.set_batch_mode(mode, cx));
        self.active_tab = self.clamped_mode_tab(cx);
        self.autofill_summary = None;
        self.workflow_banner_dismissed = false;
        self.set_excel_path(path, cx);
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
        let delay_s = format!("{:.1}", ui.batch_defaults.delay);
        let limit_s = ui.batch_defaults.limit.to_string();
        self.delay_input.update(cx, |st, cx| {
            st.set_value(delay_s, window, cx);
        });
        self.limit_input.update(cx, |st, cx| {
            st.set_value(limit_s, window, cx);
        });
        self.batch.update(cx, |b, cx| {
            b.set_delay_secs(ui.batch_defaults.delay, cx);
            b.set_limit(ui.batch_defaults.limit as usize, cx);
            b.set_dry_run(ui.batch_defaults.dry_run, cx);
        });
        self.refresh_facility_from_mapping(cx);
    }

    /// Reload workspace state from updated `UiSettings` after a non-destructive tool reset.
    pub fn reload_from_reset(
        &mut self,
        ui: &UiSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy(cx) {
            return;
        }
        self.batch
            .update(cx, |b, cx| b.reload_from_ui_settings(ui, cx));
        let delay_s = format!("{:.1}", ui.batch_defaults.delay);
        let limit_s = ui.batch_defaults.limit.to_string();
        self.delay_input.update(cx, |st, cx| {
            st.set_value(delay_s, window, cx);
        });
        self.limit_input.update(cx, |st, cx| {
            st.set_value(limit_s, window, cx);
        });
        let mode = self.batch.read(cx).batch_mode();
        let module_id = self.batch.read(cx).module_id().to_string();
        self.active_tab = WorkspaceTab::Mode(mode);
        self.notice = None;
        self.autofill_summary = None;
        self.advanced_open = false;
        self.workflow_banner_dismissed = false;
        self.results_panel.update(cx, |p, cx| p.reset(false, cx));
        self.config_panel.update(cx, |c, cx| {
            c.set_module(&module_id, window, cx);
            c.reload_after_reset(window, cx);
        });
        self.refresh_facility_from_mapping(cx);
        cx.notify();
    }

    pub fn splitter_ratio(&self, cx: &App) -> f32 {
        self.results_panel.read(cx).splitter_ratio()
    }

    pub fn is_results_split_view(&self, cx: &App) -> bool {
        self.results_panel.read(cx).is_split_view()
    }

    pub fn persist_run_controls(&self, cx: &App) {
        let b = self.batch.read(cx);
        let run_mode = match b.batch_mode() {
            BatchMode::Create => RunMode::Create,
            BatchMode::Update => RunMode::Update,
            BatchMode::Delete => RunMode::Delete,
        };
        let module_id = b.module_id().to_string();
        let splitter_ratio = self.splitter_ratio(cx);
        let split_view = self.results_panel.read(cx).is_split_view();
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            apply_hssk_run_controls(&mut ui, run_mode, &module_id, splitter_ratio, split_view);
            let _ = ui.save(&self.services.settings);
        }
    }

    pub fn refresh_facility_from_mapping(&mut self, cx: &mut Context<Self>) {
        let module = self.batch.read(cx).active_module();
        self.mapping_default_facility = self
            .services
            .runtime
            .hssk()
            .mapping_service()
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
}
