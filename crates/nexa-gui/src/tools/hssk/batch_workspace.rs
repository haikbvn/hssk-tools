use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};
use nexa_platform::events::{Language, LogLevel, MessageCode, RowStatus};
use nexa_platform::ui_settings::{RunMode, UiSettings};
use nexa_sdk::NexaTool;
use nexa_tool_hssk::{
    AutofillSummary, BatchMode, CatalogSyncStatus, ClinicalModule, ExecutionMode, GuideSection,
    HSSK_TOOL_ID, HsskTool, HsskUiSettings, ModuleCapabilities, ProfileData, RunOutcome,
    TemplateCatalogOptions, TemplateGenerationResult, TemplateMode, TemplateOptions,
    ValidationReport, has_resolved_facility_id,
};
use zeroize::Zeroizing;

use crate::i18n::{TextKey, format_mapping_error, render_log, tr};
use crate::shared::actions::{StartAction, StopAction, ValidateAction, WORKSPACE_KEY_CONTEXT};
use crate::shared::async_bridge::spawn_tokio_once_in;
use crate::shared::components::{
    BannerAction, DropZone, ErrorBanner, ErrorBannerKind, KeyValueGrid, KeyValueItem, PageHeader,
    SafetyStep, SafetyStepper, SegmentedControl, SegmentedOption, render_guide_sections,
};
use crate::shared::theme::{SemanticTone, production_banner_colors, recessed_bg, surface_tint};
use crate::shell::root::AppServices;
use crate::tools::NavTarget;
use crate::tools::hssk::account_switcher::{
    AccountSwitcherCallbacks, render_hssk_account_switcher,
};
use crate::tools::hssk::confirm_production::{LiveConfirmContext, open_confirm_production_dialog};
use crate::tools::hssk::controllers::batch_job::{ValidationSummary, effective_row_count};
use crate::tools::hssk::controllers::{
    BatchJobController, BatchJobEvent, HsskSessionController, SessionEvent,
};
use crate::tools::hssk::module_config_panel::{
    ModuleConfigEvent, ModuleConfigPanel, PendingConfigDiscard,
};
use crate::tools::hssk::pending_review_dialog::open_pending_review_dialog;
use crate::tools::hssk::results_panel::{
    CounterBadge, ResultsPanel, ResultsPanelEvent, ValidationProblem,
};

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

fn resolve_mode_switch_transition(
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

pub fn facility_banner_actions(dry_run: bool) -> [FacilityBannerActionKind; 2] {
    if dry_run {
        [
            FacilityBannerActionKind::RetryProfile,
            FacilityBannerActionKind::OpenConfig,
        ]
    } else {
        [
            FacilityBannerActionKind::RetryProfile,
            FacilityBannerActionKind::SignIn,
        ]
    }
}

pub fn has_account_facility_id(profile: Option<&ProfileData>) -> bool {
    profile
        .and_then(|p| p.healthfacilities_id.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
}

pub fn has_facility_id_for_run(
    dry_run: bool,
    profile: Option<&ProfileData>,
    mapping_default_facility: Option<&str>,
) -> bool {
    if dry_run {
        has_resolved_facility_id(profile, mapping_default_facility)
    } else {
        has_account_facility_id(profile)
    }
}

pub fn evaluate_start_readiness(
    busy: bool,
    has_valid_token: bool,
    has_file: bool,
    mode: BatchMode,
    has_facility_id: bool,
    limit_valid: bool,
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
    if !limit_valid {
        return StartBlockReason::InvalidLimit;
    }
    StartBlockReason::Ready
}

/// Parse the Advanced Options row-limit field.
///
/// Empty input means `0` (all rows). Otherwise only ASCII digits parsing to `<= 1_000_000`
/// are accepted; malformed text or overflow returns `Err(())` so it never degrades to `0`.
pub(crate) fn parse_limit_input(raw: &str) -> Result<u32, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    let val = trimmed.parse::<u32>().map_err(|_| ())?;
    if val <= 1_000_000 { Ok(val) } else { Err(()) }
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

fn format_advanced_options_label_for_input(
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
    lang: Language,
    services: AppServices,
    session: Entity<HsskSessionController>,
    batch: Entity<BatchJobController>,
    active_tab: WorkspaceTab,
    config_panel: Entity<ModuleConfigPanel>,
    results_panel: Entity<ResultsPanel>,
    delay_input: Entity<InputState>,
    limit_input: Entity<InputState>,
    mapping_default_facility: Option<String>,
    mapping_changed_in_config: bool,
    session_changed_in_config: bool,
    notice: Option<(ErrorBannerKind, String)>,
    autofill_summary: Option<AutofillSummary>,
    advanced_open: bool,
    workflow_banner_dismissed: bool,
    retry_count_loading: bool,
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

    pub fn choose_excel(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !matches!(self.active_tab, WorkspaceTab::Mode(_)) {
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
            && let Some(ref last) = ui
                .get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                .last_file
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
        self.workflow_banner_dismissed = false;
        self.batch
            .update(cx, |b, cx| b.set_input_path(Some(path), cx));
        self.start_validate(cx);
    }

    pub fn handle_dropped_paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) -> bool {
        if self.is_busy(cx) {
            return false;
        }
        if self.active_tab == WorkspaceTab::Config {
            if self.is_config_dirty(cx) {
                return false;
            }
            if let Some(excel) = first_excel_path(paths.paths()) {
                let mode = self.batch.read(cx).batch_mode();
                self.active_tab = WorkspaceTab::Mode(mode);
                self.set_excel_path(excel, cx);
                return true;
            }
            return false;
        }
        if self.active_tab == WorkspaceTab::Guide {
            if let Some(excel) = first_excel_path(paths.paths()) {
                let mode = self.batch.read(cx).batch_mode();
                self.active_tab = WorkspaceTab::Mode(mode);
                self.set_excel_path(excel, cx);
                return true;
            }
            return false;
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
        true
    }

    fn open_recent_file(&mut self, path_str: String, cx: &mut Context<Self>) {
        let p = PathBuf::from(&path_str);
        if p.exists() {
            self.set_excel_path(p, cx);
            return;
        }
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            let mut hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
            hssk_ui.recent_files.retain(|x| x != &path_str);
            let _ = ui.set_tool_settings(HSSK_TOOL_ID, &hssk_ui);
            let _ = ui.save(&self.services.settings);
        }
        let msg = match self.lang {
            Language::Vi => format!("File không còn tồn tại: {path_str}"),
            Language::En => format!("File no longer exists: {path_str}"),
        };
        self.set_notice(ErrorBannerKind::Warning, msg, cx);
    }

    pub fn make_excel_template(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || !matches!(self.active_tab, WorkspaceTab::Mode(_)) {
            return;
        }
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let module_id = b.module_id().to_string();
        let current_input = b.input_path().cloned();
        let lang = self.lang;
        let hssk_rt = self.services.runtime.hssk();
        let batch_service = hssk_rt.batch_service().clone();
        let skew = hssk_rt.config().token_exp_skew;
        let tokio_rt = self.services.tokio_rt.clone();
        let active_token = self
            .session
            .read(cx)
            .token()
            .filter(|t| t.is_valid(skew))
            .map(|t| Zeroizing::new(t.token.clone()));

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
                    let module = batch_service.registry().resolve(&module_id)?;
                    let mapping = batch_service
                        .mapping_service()
                        .load_for_template_mode(&*module, tpl_mode, None)?;
                    tokio_rt.block_on(batch_service.generate_template_async(
                        &module_id,
                        &dest,
                        &mapping,
                        TemplateOptions {
                            mode: tpl_mode,
                            examples: true,
                            protect: true,
                            brand_label: Some("HSSK"),
                        },
                        TemplateCatalogOptions::default(),
                        active_token.as_deref().map(|z| z.as_str()),
                    ))
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(gen_res) => {
                    let _ = open::that_detached(&gen_res.path);
                    let msg = format_template_saved_notice(view.lang, &gen_res);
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

    fn switch_to_mode(&mut self, target: BatchMode, cx: &mut Context<Self>) {
        if self.active_tab == WorkspaceTab::Mode(target) {
            return;
        }
        let prev_mode = self.batch.read(cx).batch_mode();
        if prev_mode != target {
            self.batch.update(cx, |b, cx| b.set_batch_mode(target, cx));
        }
        let actual_mode = self.batch.read(cx).batch_mode();
        let (next_tab, mode_changed, should_validate) = resolve_mode_switch_transition(
            prev_mode,
            actual_mode,
            self.mapping_changed_in_config,
            self.session_changed_in_config,
        );
        self.active_tab = next_tab;
        if mode_changed {
            self.autofill_summary = None;
            self.workflow_banner_dismissed = false;
        }
        if should_validate && self.has_file(cx) {
            self.start_validate(cx);
        }
        cx.notify();
    }

    pub fn start_validate(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx)
            || !self.has_file(cx)
            || !matches!(self.active_tab, WorkspaceTab::Mode(_))
        {
            return;
        }
        self.mapping_changed_in_config = false;
        self.session_changed_in_config = false;
        let expected_facility_id = self
            .session
            .read(cx)
            .profile()
            .and_then(|p| p.healthfacilities_id.clone());
        self.batch
            .update(cx, |b, cx| b.validate_current(expected_facility_id, cx));
    }

    fn run_autofill(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.batch.read(cx).is_validating() || !self.has_file(cx) {
            return;
        }
        self.notice = None;
        self.autofill_summary = None;
        self.batch.update(cx, |b, cx| b.run_autofill(None, cx));
    }

    fn run_autofill_online(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.batch.read(cx).is_validating() || !self.has_file(cx) {
            return;
        }
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        let (token, profile) = {
            let sess = self.session.read(cx);
            let Some(token_data) = sess.token().filter(|t| t.is_valid(skew)) else {
                return;
            };
            (
                Zeroizing::new(token_data.token.clone()),
                sess.profile().cloned(),
            )
        };
        let delay = self.parsed_delay(cx);
        self.notice = None;
        self.batch.update(cx, |b, cx| {
            b.set_delay_secs(delay, cx);
            b.run_autofill_online(token, profile, None, cx);
        });
    }

    fn handle_validation_finished(
        &mut self,
        report: &ValidationReport,
        preserve_view_state: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let mut problems = Vec::new();
        for w in &report.header_warnings {
            problems.push(ValidationProblem {
                row_index: 1,
                identifier: String::new(),
                errors: vec![],
                warnings: vec![w.clone()],
            });
        }
        for row in &report.rows {
            if !row.ok() || !row.warnings.is_empty() {
                problems.push(ValidationProblem {
                    row_index: row.row_index,
                    identifier: row.identifier().unwrap_or_default(),
                    errors: row.errors.clone(),
                    warnings: row.warnings.clone(),
                });
            }
        }
        let is_clean = report.invalid_rows == 0
            && report.warning_count == 0
            && report.header_warnings.is_empty();
        let timestamp = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
        let status_text = format_validation_status(lang, report.total_rows, is_clean, &timestamp);
        let counters = vec![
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
        ];
        self.results_panel.update(cx, |p, cx| {
            p.replace_validation_results(
                problems,
                report.total_rows,
                is_clean,
                status_text,
                counters,
                preserve_view_state,
                window,
                cx,
            );
        });
        cx.notify();
    }

    pub fn request_start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_start_run_with_pending_count(None, window, cx);
    }

    fn request_start_run_with_pending_count(
        &mut self,
        pending_count: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.active_tab, WorkspaceTab::Mode(_))
            || self.retry_count_loading
            || window.has_active_dialog(cx)
        {
            return;
        }
        let readiness = self.actual_start_readiness(cx);
        if readiness == StartBlockReason::InvalidLimit {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartInvalidLimit),
                cx,
            );
            return;
        }
        if readiness != StartBlockReason::Ready {
            return;
        }
        let Ok(limit) = self.parsed_limit(cx) else {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartInvalidLimit),
                cx,
            );
            return;
        };
        self.notice = None;
        let b = self.batch.read(cx);
        let dry_run = b.dry_run();
        let mode = b.batch_mode();
        let last_validation = b.last_validation();
        let validation_ran = last_validation.is_some();
        let invalid_rows = last_validation.map_or(0, |v| v.invalid_rows);
        let limit = limit as usize;
        let file_name = b
            .input_path()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_default();
        let total_rows = last_validation
            .map(|v| v.total_rows)
            .or_else(|| b.last_outcome().map(|o| o.summary.total));
        let rows_to_process = total_rows.map(|total| effective_row_count(total, limit));
        let dry_run_passed = b.last_dry_run_passed();
        let retry_pending = mode == BatchMode::Create && b.retry_pending();
        if !dry_run && retry_pending && pending_count.is_none() {
            let module_id = b.module_id().to_owned();
            let input = b.input_path().cloned();
            let service = self.services.runtime.hssk().batch_service().clone();
            let count_module = module_id.clone();
            self.retry_count_loading = true;
            spawn_tokio_once_in(
                self.services.tokio_rt.clone(),
                window,
                cx,
                async move { service.pending_ledger_count(&count_module) },
                move |view, result, window, cx| {
                    view.retry_count_loading = false;
                    let batch = view.batch.read(cx);
                    let still_current = batch.module_id() == module_id
                        && batch.input_path() == input.as_ref()
                        && batch.batch_mode() == BatchMode::Create
                        && !batch.dry_run()
                        && batch.retry_pending();
                    if still_current {
                        match result {
                            Ok(count) => {
                                view.request_start_run_with_pending_count(Some(count), window, cx)
                            }
                            Err(_) => view.set_notice(
                                ErrorBannerKind::Error,
                                tr(view.lang, TextKey::PendingLoadError),
                                cx,
                            ),
                        }
                    }
                    cx.notify();
                },
            );
            cx.notify();
            return;
        }
        let facility_label = self
            .session
            .read(cx)
            .profile()
            .map(|p| p.identity_label())
            .or_else(|| {
                self.mapping_default_facility
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|id| format!("CSYT {id}"))
            });

        if !dry_run {
            let ctx = LiveConfirmContext {
                file_name,
                rows_to_process,
                total_rows,
                facility_label,
                validated: validation_ran,
                invalid_rows,
                dry_run_passed,
                retry_pending,
                pending_count: pending_count.unwrap_or_default(),
            };
            let ws = cx.entity().downgrade();
            open_confirm_production_dialog(
                self.lang,
                mode,
                ctx,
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

    fn review_pending(&self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.batch.read(cx);
        if batch.batch_mode() != BatchMode::Create || batch.is_busy() {
            return;
        }
        let workspace = cx.entity().downgrade();
        open_pending_review_dialog(
            self.services.clone(),
            self.batch.clone(),
            self.session.clone(),
            move |cx| {
                let _ = workspace.update(cx, |_, cx| cx.emit(BatchWorkspaceEvent::RequestSignIn));
            },
            window,
            cx,
        );
    }

    fn launch_batch_run(&mut self, execution_mode: ExecutionMode, cx: &mut Context<Self>) {
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        let sess = self.session.read(cx);
        let Some(token_data) = sess.token().filter(|t| t.is_valid(skew)) else {
            return;
        };
        let token_str = Some(Zeroizing::new(token_data.token.clone()));
        let token_exp = token_data.exp;
        let profile = sess.profile().cloned();

        let (module, mode) = {
            let b = self.batch.read(cx);
            (b.active_module(), b.batch_mode())
        };
        if mode == BatchMode::Create
            && !execution_mode.is_dry_run()
            && !has_account_facility_id(profile.as_ref())
        {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartNeedAccountFacility),
                cx,
            );
            return;
        }
        if matches!(mode, BatchMode::Update | BatchMode::Delete) {
            match self
                .services
                .runtime
                .hssk()
                .mapping_service()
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

        let Ok(limit) = self.parsed_limit(cx) else {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartInvalidLimit),
                cx,
            );
            return;
        };
        let delay = self.parsed_delay(cx);
        let limit = limit as usize;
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

    fn parsed_limit(&self, cx: &App) -> Result<u32, ()> {
        parse_limit_input(&self.limit_input.read(cx).value())
    }

    fn has_valid_token(&self, cx: &App) -> bool {
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        self.session
            .read(cx)
            .token()
            .is_some_and(|t| t.is_valid(skew))
    }

    fn has_facility_id_for_run(&self, dry_run: bool, cx: &App) -> bool {
        has_facility_id_for_run(
            dry_run,
            self.session.read(cx).profile(),
            self.mapping_default_facility.as_deref(),
        )
    }

    fn start_readiness_with_busy(&self, busy: bool, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        evaluate_start_readiness(
            busy,
            self.has_valid_token(cx),
            b.input_path().is_some(),
            b.batch_mode(),
            self.has_facility_id_for_run(b.dry_run(), cx),
            self.parsed_limit(cx).is_ok(),
        )
    }

    fn actual_start_readiness(&self, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        self.start_readiness_with_busy(b.is_busy() || b.is_validating(), cx)
    }

    fn visual_start_readiness(&self, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        self.start_readiness_with_busy(b.is_busy() || b.is_validation_indicator_visible(), cx)
    }

    fn start_tooltip_for(lang: Language, reason: StartBlockReason, dry_run: bool) -> &'static str {
        match reason {
            StartBlockReason::Ready => tr(lang, TextKey::TipStartReady),
            StartBlockReason::Busy => tr(lang, TextKey::TipStartBusy),
            StartBlockReason::NeedBoth => tr(lang, TextKey::TipStartNeedBoth),
            StartBlockReason::NeedLogin => tr(lang, TextKey::TipStartNeedLogin),
            StartBlockReason::NeedFile => tr(lang, TextKey::TipStartNeedFile),
            StartBlockReason::NeedFacility => {
                if dry_run {
                    tr(lang, TextKey::TipStartNeedFacility)
                } else {
                    tr(lang, TextKey::TipStartNeedAccountFacility)
                }
            }
            StartBlockReason::InvalidLimit => tr(lang, TextKey::TipStartInvalidLimit),
        }
    }

    fn render_band1_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let has_file = b.input_path().is_some();
        let module = b.active_module();
        let module_title = module.display_name(lang);
        let show_file_actions = has_file && matches!(self.active_tab, WorkspaceTab::Mode(_));

        let ws_signin = cx.entity().downgrade();
        let ws_switch = cx.entity().downgrade();
        let ws_retry = cx.entity().downgrade();
        let ws_signout = cx.entity().downgrade();
        let account_pill = render_hssk_account_switcher(
            lang,
            busy,
            self.services.runtime.hssk().config().login_url.clone(),
            &self.session,
            AccountSwitcherCallbacks {
                on_sign_in: Rc::new(move |_window, cx| {
                    let _ = ws_signin.update(cx, |_, cx| {
                        cx.emit(BatchWorkspaceEvent::RequestSignIn);
                    });
                }),
                on_switch_account: Rc::new(move |_window, cx| {
                    let _ = ws_switch.update(cx, |_, cx| {
                        cx.emit(BatchWorkspaceEvent::RequestSignIn);
                    });
                }),
                on_retry_profile: Rc::new(move |cx| {
                    let _ = ws_retry.update(cx, |_, cx| {
                        cx.emit(BatchWorkspaceEvent::RetryProfile);
                    });
                }),
                on_sign_out: Rc::new(move |_window, cx| {
                    let _ = ws_signout.update(cx, |this, cx| {
                        this.session.update(cx, |s, cx| s.sign_out(cx));
                    });
                }),
            },
            cx,
        );

        let trailing_cluster = h_flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .when(show_file_actions, |this| {
                this.child(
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
                .child(Separator::vertical().h_4())
            })
            .child(account_pill);

        PageHeader::new(IconName::Stethoscope, module_title).trailing(trailing_cluster)
    }

    fn render_band2_mode_and_stepper(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let active_tab = self.active_tab;
        let caps = b.active_module().capabilities();
        let logged_in = self.has_valid_token(cx);
        let has_file = b.input_path().is_some();
        let validated = b.display_validated();
        let dry_run = b.dry_run();
        let show_stepper = matches!(active_tab, WorkspaceTab::Mode(_));

        let tabs = visible_workspace_tabs(&caps);
        let selected_ix = tabs.iter().position(|t| *t == active_tab).unwrap_or(0);

        let mut tab_bar = TabBar::new("ws-mode-tabs")
            .underline()
            .with_size(Size::Small)
            .w_full()
            .px_4()
            .selected_index(selected_ix);

        for tab in &tabs {
            let (label_key, icon) = match tab {
                WorkspaceTab::Mode(BatchMode::Create) => (TextKey::ModeCreate, IconName::FilePlus),
                WorkspaceTab::Mode(BatchMode::Update) => (TextKey::ModeUpdate, IconName::Pencil),
                WorkspaceTab::Mode(BatchMode::Delete) => (TextKey::ModeDelete, IconName::Trash),
                WorkspaceTab::Config => (TextKey::TabModuleConfig, IconName::SlidersHorizontal),
                WorkspaceTab::Guide => (TextKey::NavGuide, IconName::BookOpen),
            };
            tab_bar = tab_bar.child(
                Tab::new()
                    .prefix(Icon::new(icon).with_size(Size::XSmall))
                    .label(tr(lang, label_key))
                    .disabled(busy),
            );
        }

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

        tab_bar
            .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                let Some(&target) = tabs.get(*ix) else {
                    return;
                };
                if this.active_tab == target || this.is_busy(cx) {
                    return;
                }
                if this.active_tab == WorkspaceTab::Config && this.is_config_dirty(cx) {
                    match target {
                        WorkspaceTab::Mode(m) => {
                            this.config_panel.update(cx, |c, cx| {
                                c.prompt_discard_for(PendingConfigDiscard::Mode(m), cx);
                            });
                        }
                        WorkspaceTab::Guide => {
                            this.config_panel.update(cx, |c, cx| {
                                c.prompt_discard_for(PendingConfigDiscard::Guide, cx);
                            });
                        }
                        WorkspaceTab::Config => {}
                    }
                    return;
                }
                match target {
                    WorkspaceTab::Mode(m) => this.switch_to_mode(m, cx),
                    WorkspaceTab::Config => {
                        this.active_tab = WorkspaceTab::Config;
                        this.config_panel
                            .update(cx, |c, cx| c.on_opened(window, cx));
                        cx.notify();
                    }
                    WorkspaceTab::Guide => {
                        this.active_tab = WorkspaceTab::Guide;
                        cx.notify();
                    }
                }
            }))
            .when(show_stepper, |tb| {
                tb.suffix(div().flex_shrink_0().pr_2().child(stepper))
            })
    }

    fn render_hero_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let mode = b.batch_mode();
        let radius = theme.radius_tokens();
        let drag_bg = theme.drop_target;
        let drag_border = theme.drag_border;

        let mode_note = match mode {
            BatchMode::Create => None,
            BatchMode::Update => Some(tr(lang, TextKey::MsgUpdateNeedsRecordId)),
            BatchMode::Delete => Some(tr(lang, TextKey::MsgDeleteNeedsRecordId)),
        };

        let recent_files: Vec<String> = self
            .services
            .ui_settings
            .lock()
            .map(|u| {
                u.get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                    .recent_files
                    .into_iter()
                    .take(4)
                    .collect()
            })
            .unwrap_or_default();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .id("ws-hero-drop-card")
                    .w_full()
                    .max_w(rems(36.0))
                    .p_6()
                    .gap_4()
                    .items_center()
                    .rounded(radius.lg)
                    .border_1()
                    .border_dashed()
                    .border_color(theme.input)
                    .bg(recessed_bg(theme))
                    .when(!busy, |this| {
                        this.drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
                            style.border_color(drag_border).bg(drag_bg)
                        })
                        .on_drop::<ExternalPaths>(cx.listener(|this, paths, _, cx| {
                            let _ = this.handle_dropped_paths(paths, cx);
                        }))
                    })
                    .child(
                        v_flex()
                            .id("ws-hero-drop-target")
                            .w_full()
                            .items_center()
                            .gap_2()
                            .text_center()
                            .child(
                                div()
                                    .size_10()
                                    .rounded(radius.lg)
                                    .border_1()
                                    .border_color(theme.primary.alpha(0.28))
                                    .bg(surface_tint(theme.primary, theme.is_dark()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(IconName::FileSpreadsheet)
                                            .with_size(Size::Small)
                                            .text_color(theme.primary),
                                    ),
                            )
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::HeroDropTitle)),
                            )
                            .child(
                                div()
                                    .max_w(rems(30.0))
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr(lang, TextKey::HeroDropSubtitle)),
                            )
                            .when_some(mode_note, |this, note| {
                                this.child(
                                    div()
                                        .max_w(rems(30.0))
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(note),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("ws-hero-choose-excel")
                                    .primary()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(tr(lang, TextKey::BtnChooseExcel))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.choose_excel(cx);
                                    })),
                            )
                            .child(
                                Button::new("ws-hero-download-template")
                                    .secondary()
                                    .small()
                                    .icon(IconName::FileSpreadsheet)
                                    .label(tr(lang, TextKey::BtnDownloadTemplate))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.make_excel_template(cx);
                                    })),
                            ),
                    )
                    .when(!recent_files.is_empty(), |this| {
                        this.child(Separator::horizontal()).child(
                            v_flex()
                                .w_full()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.muted_foreground)
                                        .child(tr(lang, TextKey::HeroRecentHeading)),
                                )
                                .children(recent_files.into_iter().map(|path_str| {
                                    let label = elide_middle(&path_str, 58);
                                    Button::new(gpui_kit::ElementId::Name(
                                        format!("ws-hero-recent-{path_str}").into(),
                                    ))
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::Clock)
                                    .label(label)
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.open_recent_file(path_str.clone(), cx);
                                        },
                                    ))
                                })),
                        )
                    }),
            )
    }

    fn render_band3_workbook_strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let show_validating = b.is_validation_indicator_visible();
        let mode = b.batch_mode();
        let caps = b.active_module().capabilities();
        let input_path = b.input_path().cloned();
        let has_file = input_path.is_some();
        let validated = b.display_validated();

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
            .map(|u| {
                u.get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                    .recent_files
            })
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
            .tooltip(tr(lang, TextKey::TipDropZoneSwitch))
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
                    let _ = ws_drop.update(cx, |v, cx| {
                        let _ = v.handle_dropped_paths(paths, cx);
                    });
                }
            });

        let show_autofill =
            caps.supports_autofill && matches!(mode, BatchMode::Update | BatchMode::Delete);

        let validate_disabled = !has_file || busy || show_validating;
        let validate_icon = if validated {
            IconName::CircleCheck
        } else {
            IconName::FileCheck
        };

        let validate_btn = Button::new("ws-validate")
            .secondary()
            .compact()
            .small()
            .icon(validate_icon)
            .label(tr(lang, TextKey::BtnRevalidate))
            .loading(show_validating)
            .tooltip_with_action(
                tr(lang, TextKey::TipValidate),
                &ValidateAction,
                Some(WORKSPACE_KEY_CONTEXT),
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
                    .when_some(input_path, |this, path_to_open| {
                        this.child(
                            Button::new("ws-open-excel-file")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::ExternalLink)
                                .label(tr(lang, TextKey::BtnOpenExcelFile))
                                .disabled(busy)
                                .on_click(move |_, _, _| {
                                    let _ = open::that_detached(&path_to_open);
                                }),
                        )
                    })
                    .when(show_autofill, |this| {
                        this.child(
                            Button::new("ws-autofill-record-id")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::WandSparkles)
                                .label(tr(lang, TextKey::BtnAutofillRecordId))
                                .tooltip(tr(lang, TextKey::TipAutofillRecordId))
                                .disabled(!has_file || busy || show_validating)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.run_autofill(cx);
                                })),
                        )
                    })
                    .child(validate_btn),
            )
    }

    fn render_autofill_strip(
        &self,
        summary: AutofillSummary,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let show_validating = b.is_validation_indicator_visible();
        let can_lookup_online = summary.unmatched > 0 && self.has_valid_token(cx);
        let heading_key = if summary.matched_online > 0 {
            TextKey::MsgAutofillOnlineSummary
        } else {
            TextKey::MsgAutofillSummary
        };
        let matched_value = format_autofill_matched_value(lang, &summary);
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
                                tr(lang, heading_key),
                                elide_middle(&summary.output_path.display().to_string(), 54)
                            )),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .when(can_lookup_online, |this| {
                                this.child(
                                    Button::new("ws-autofill-online")
                                        .secondary()
                                        .compact()
                                        .xsmall()
                                        .icon(IconName::Globe)
                                        .label(tr(lang, TextKey::BtnAutofillOnline))
                                        .tooltip(tr(lang, TextKey::TipAutofillOnline))
                                        .disabled(busy || show_validating)
                                        .on_click(cx.listener(|this, _, _window, cx| {
                                            this.run_autofill_online(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("ws-load-autofilled")
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::FileSpreadsheet)
                                    .label(tr(lang, TextKey::BtnLoadAutofilled))
                                    .disabled(busy)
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
                                    .disabled(busy)
                                    .on_click(move |_, _, _| {
                                        let _ = open::that_detached(&open_path);
                                    }),
                            )
                            .child(
                                Button::new("ws-dismiss-autofill")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .accessibility_label("Dismiss autofill summary")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.autofill_summary = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                KeyValueGrid::new(vec![
                    KeyValueItem::new(tr(lang, TextKey::LblAutofillMatched), matched_value),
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

    fn render_band4_execution_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let can_cancel = b.can_cancel();
        let mode = b.batch_mode();
        let dry_run = b.dry_run();
        let retry_pending = b.retry_pending();
        let show_retry_pending =
            mode == BatchMode::Create && (b.has_pending_verify() || retry_pending);
        let pending_count = b.pending_count();
        let parsed_limit = self.parsed_limit(cx);
        let delay_secs = self.parsed_delay(cx);
        let adv_label = format_advanced_options_label_for_input(lang, parsed_limit, delay_secs);
        let start_label = format_start_cta_label(
            lang,
            dry_run,
            mode,
            parsed_limit.ok().and_then(|_| b.display_validation()),
            parsed_limit.unwrap_or(0) as usize,
        );
        let visual_readiness = self.visual_start_readiness(cx);
        let start_tooltip = Self::start_tooltip_for(lang, visual_readiness, dry_run);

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

        let adv_btn = Button::new("ws-advanced-options")
            .compact()
            .small()
            .icon(IconName::SlidersHorizontal)
            .label(adv_label)
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced_open = !this.advanced_open;
                cx.notify();
            }));
        let adv_btn = if self.advanced_open {
            adv_btn.secondary()
        } else {
            adv_btn.outline()
        };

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
                    .child(adv_btn)
                    .when(mode == BatchMode::Create && pending_count > 0, |this| {
                        this.child(
                            Button::new("ws-review-pending")
                                .compact()
                                .small()
                                .outline()
                                .label(
                                    tr(lang, TextKey::PendingReviewButton)
                                        .replace("{count}", &pending_count.to_string()),
                                )
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.review_pending(window, cx)
                                })),
                        )
                    })
                    .when(show_retry_pending, |this| {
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
                            .tooltip_with_action(
                                start_tooltip,
                                &StartAction,
                                Some(WORKSPACE_KEY_CONTEXT),
                            )
                            .loading(self.retry_count_loading)
                            .disabled(
                                visual_readiness != StartBlockReason::Ready
                                    || self.retry_count_loading,
                            )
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
                                &StopAction,
                                Some(WORKSPACE_KEY_CONTEXT),
                            )
                            .disabled(!can_cancel)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.stop_active_job(cx);
                            })),
                    ),
            )
    }

    fn render_advanced_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let busy = self.batch.read(cx).is_busy();
        let parsed_limit = self.parsed_limit(cx);
        let limit = parsed_limit.ok().map(|v| v as usize);

        let make_preset = |id: &'static str, key: TextKey, val: &'static str| {
            let target = val.parse::<usize>().unwrap_or(0);
            let active = limit == Some(target);
            let btn = Button::new(id)
                .compact()
                .xsmall()
                .label(tr(lang, key))
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.limit_input.update(cx, |st, cx| {
                        st.set_value(val, window, cx);
                    });
                    this.batch.update(cx, |b, cx| b.set_limit(target, cx));
                    cx.notify();
                }));
            if active {
                btn.secondary()
            } else {
                btn.outline()
            }
        };

        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_2()
            .items_center()
            .gap_4()
            .border_b_1()
            .border_color(theme.border)
            .bg(recessed_bg(theme))
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::LblCanaryPresets)),
                    )
                    .child(make_preset("ws-preset-all", TextKey::PresetAllRows, "0"))
                    .child(make_preset("ws-preset-1", TextKey::PresetOneRow, "1"))
                    .child(make_preset("ws-preset-5", TextKey::PresetFiveRows, "5")),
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
                        div().w(rems(3.75)).child(
                            Input::new(&self.limit_input)
                                .with_size(Size::Small)
                                .disabled(busy),
                        ),
                    )
                    .when(parsed_limit.is_err(), |this| {
                        this.child(div().text_xs().text_color(theme.danger).child(match lang {
                            Language::Vi => "Không hợp lệ (0–1.000.000)",
                            Language::En => "Invalid (0–1,000,000)",
                        }))
                    }),
            )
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
                        div().w(rems(3.75)).child(
                            Input::new(&self.delay_input)
                                .with_size(Size::Small)
                                .disabled(busy),
                        ),
                    ),
            )
    }

    fn render_unified_contextual_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let border_color = theme.border;
        let lang = self.lang;
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let dry_run = b.dry_run();
        let has_valid_token = self.has_valid_token(cx);
        let show_facility_prompt = has_valid_token
            && mode == BatchMode::Create
            && !self.has_facility_id_for_run(dry_run, cx);
        let ws = cx.entity().downgrade();
        let pending_count = b.pending_count();
        let can_review = mode == BatchMode::Create && pending_count > 0 && !b.is_busy();
        let with_review_action = |banner: ErrorBanner| {
            if !can_review {
                return banner;
            }
            let view = ws.clone();
            banner.action(BannerAction {
                id: "bw-review-pending".into(),
                label: tr(lang, TextKey::BtnReviewPending).into(),
                icon: None,
                on_click: Rc::new(move |window, cx| {
                    let _ = view.update(cx, |view, cx| view.review_pending(window, cx));
                }),
            })
        };

        let wrap_banner = |banner: ErrorBanner| {
            div()
                .flex_shrink_0()
                .px_4()
                .py_1p5()
                .border_b_1()
                .border_color(border_color)
                .child(banner)
                .into_any_element()
        };
        let pending_banner = || {
            can_review.then(|| {
                wrap_banner(with_review_action(ErrorBanner::new(
                    ErrorBannerKind::Warning,
                    tr(lang, TextKey::PendingReviewBanner)
                        .replace("{count}", &pending_count.to_string()),
                )))
            })
        };

        // 1) Explicit transient notice
        if let Some((kind, text)) = self.notice.clone() {
            let ws_dismiss = ws.clone();
            return Some(wrap_banner(ErrorBanner::new(kind, text).on_dismiss(
                "bw-notice-dismiss",
                move |_, cx| {
                    let _ = ws_dismiss.update(cx, |v, cx| {
                        v.notice = None;
                        cx.notify();
                    });
                },
            )));
        }

        // 2) Offline blocker
        if !has_valid_token {
            let ws_signin = ws.clone();
            return Some(wrap_banner(
                ErrorBanner::new(
                    ErrorBannerKind::Info,
                    tr(lang, TextKey::BannerOfflineBlocker),
                )
                .primary_action(BannerAction {
                    id: gpui_kit::ElementId::Name("bw-offline-signin".into()),
                    label: tr(lang, TextKey::BtnSignInNow).into(),
                    icon: Some(IconName::User),
                    on_click: Rc::new(move |_, cx| {
                        let _ = ws_signin.update(cx, |_, cx| {
                            cx.emit(BatchWorkspaceEvent::RequestSignIn);
                        });
                    }),
                }),
            ));
        }

        // 3) Missing facility blocker (Create mode)
        if show_facility_prompt {
            let facility_banner_text = if dry_run {
                tr(lang, TextKey::InlineFacilityMissing)
            } else {
                tr(lang, TextKey::InlineAccountFacilityMissing)
            };
            let mut banner = ErrorBanner::new(ErrorBannerKind::Warning, facility_banner_text);
            for action_kind in facility_banner_actions(dry_run) {
                let ws_action = ws.clone();
                let action = match action_kind {
                    FacilityBannerActionKind::RetryProfile => BannerAction {
                        id: gpui_kit::ElementId::Name("bw-retry-profile".into()),
                        label: tr(lang, TextKey::RetryProfileCta).into(),
                        icon: Some(IconName::RefreshCw),
                        on_click: Rc::new(move |_, cx| {
                            let _ = ws_action.update(cx, |_, cx| {
                                cx.emit(BatchWorkspaceEvent::RetryProfile);
                            });
                        }),
                    },
                    FacilityBannerActionKind::OpenConfig => BannerAction {
                        id: gpui_kit::ElementId::Name("bw-open-config".into()),
                        label: tr(lang, TextKey::BtnOpenConfig).into(),
                        icon: Some(IconName::SlidersHorizontal),
                        on_click: Rc::new(move |window, cx| {
                            let _ = ws_action.update(cx, |v, cx| {
                                v.active_tab = WorkspaceTab::Config;
                                v.config_panel.update(cx, |c, cx| c.on_opened(window, cx));
                                cx.notify();
                            });
                        }),
                    },
                    FacilityBannerActionKind::SignIn => BannerAction {
                        id: gpui_kit::ElementId::Name("bw-re-signin".into()),
                        label: tr(lang, TextKey::BtnSignInNow).into(),
                        icon: Some(IconName::User),
                        on_click: Rc::new(move |_, cx| {
                            let _ = ws_action.update(cx, |_, cx| {
                                cx.emit(BatchWorkspaceEvent::RequestSignIn);
                            });
                        }),
                    },
                };
                banner = banner.action(action);
            }
            return Some(wrap_banner(banner));
        }

        // 4) Autofill summary strip
        if let Some(summary) = self.autofill_summary.clone() {
            return Some(self.render_autofill_strip(summary, cx).into_any_element());
        }

        if self.workflow_banner_dismissed {
            return pending_banner();
        }

        // 5) Post-run summary banner
        if let Some(outcome) = b.last_outcome() {
            let summary = &outcome.summary;
            let failed_count = summary.failed_count();
            let ok_count = summary.ok_count();
            let skipped_count = summary.skipped_count();
            let ws_dismiss = ws.clone();

            if b.last_dry_run_passed() {
                let msg = match lang {
                    Language::Vi => format!(
                        "Chạy thử đạt ({ok_count} / {} dòng thành công) — sẵn sàng gửi thật.",
                        summary.total
                    ),
                    Language::En => format!(
                        "Dry-run passed ({ok_count} of {} rows succeeded) — ready for live submission.",
                        summary.total
                    ),
                };
                let ws_live = ws.clone();
                return Some(wrap_banner(with_review_action(
                    ErrorBanner::new(ErrorBannerKind::Success, msg)
                        .action(BannerAction {
                            id: gpui_kit::ElementId::Name("bw-switch-to-live".into()),
                            label: tr(lang, TextKey::BtnSwitchToLive).into(),
                            icon: Some(IconName::TriangleAlert),
                            on_click: Rc::new(move |window, cx| {
                                let _ = ws_live.update(cx, |v, cx| {
                                    v.batch.update(cx, |b, cx| b.set_dry_run(false, cx));
                                    v.request_start_run(window, cx);
                                });
                            }),
                        })
                        .on_dismiss("bw-workflow-dismiss", move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        }),
                )));
            }

            if failed_count > 0 {
                let kind = if summary.aborted {
                    ErrorBannerKind::Error
                } else {
                    ErrorBannerKind::Warning
                };
                let msg = match lang {
                    Language::Vi => format!(
                        "Có {failed_count} dòng gặp lỗi ({ok_count} thành công, {skipped_count} bỏ qua). Sửa file dòng lỗi rồi nạp lại để chạy lại."
                    ),
                    Language::En => format!(
                        "{failed_count} row(s) failed ({ok_count} succeeded, {skipped_count} skipped). Edit failed_rows.xlsx and reload it to retry."
                    ),
                };
                return Some(wrap_banner(with_review_action(
                    ErrorBanner::new(kind, msg).on_dismiss("bw-workflow-dismiss", move |_, cx| {
                        let _ = ws_dismiss.update(cx, |v, cx| {
                            v.workflow_banner_dismissed = true;
                            cx.notify();
                        });
                    }),
                )));
            }

            if !outcome.dry_run && !summary.aborted {
                let msg = match lang {
                    Language::Vi => format!(
                        "Đã gửi thật thành công {ok_count} dòng ({skipped_count} dòng đã gửi trước đó được bỏ qua)."
                    ),
                    Language::En => format!(
                        "Live run completed: {ok_count} succeeded ({skipped_count} already-sent skipped)."
                    ),
                };
                return Some(wrap_banner(with_review_action(
                    ErrorBanner::new(ErrorBannerKind::Success, msg).on_dismiss(
                        "bw-workflow-dismiss",
                        move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        },
                    ),
                )));
            }
        }

        // 6) Post-validation banner
        if let Some(val) = b.display_validation() {
            let ws_dismiss = ws.clone();
            if val.invalid_rows > 0 {
                let msg = match lang {
                    Language::Vi => format!(
                        "Kiểm tra phát hiện {} / {} dòng không hợp lệ ({} cảnh báo). Sửa trong file Excel rồi bấm Kiểm tra lại.",
                        val.invalid_rows, val.total_rows, val.warning_count
                    ),
                    Language::En => format!(
                        "Validation found {} of {} invalid row(s) ({} warning(s)). Fix the Excel file and click Re-validate.",
                        val.invalid_rows, val.total_rows, val.warning_count
                    ),
                };
                return Some(wrap_banner(
                    ErrorBanner::new(ErrorBannerKind::Error, msg).on_dismiss(
                        "bw-workflow-dismiss",
                        move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        },
                    ),
                ));
            }

            if val.warning_count > 0 {
                let msg = match lang {
                    Language::Vi => format!(
                        "Dữ liệu hợp lệ nhưng có {} cảnh báo ở {} dòng. Hãy rà soát trong bảng trước khi chạy thử.",
                        val.warning_count, val.rows_with_warnings
                    ),
                    Language::En => format!(
                        "Valid with {} warning(s) across {} row(s). Review them in the table before starting a dry-run.",
                        val.warning_count, val.rows_with_warnings
                    ),
                };
                return Some(wrap_banner(
                    ErrorBanner::new(ErrorBannerKind::Warning, msg).on_dismiss(
                        "bw-workflow-dismiss",
                        move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        },
                    ),
                ));
            }
        }

        pending_banner()
    }
}

impl Render for BatchWorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let has_file = b.input_path().is_some();
        let is_live = !b.dry_run();

        let prod_banner_text = match mode {
            BatchMode::Create => tr(lang, TextKey::BannerProductionCreate),
            BatchMode::Update => tr(lang, TextKey::BannerProductionUpdate),
            BatchMode::Delete => tr(lang, TextKey::BannerProductionDelete),
        };
        let (popover_bg, prod_bg, prod_fg, prod_border) = {
            let theme = cx.theme();
            let (pb, pf, pbd) = production_banner_colors(theme);
            (theme.popover, pb, pf, pbd)
        };

        let in_mode_tab = matches!(self.active_tab, WorkspaceTab::Mode(_));
        let unified_banner = in_mode_tab
            .then(|| self.render_unified_contextual_banner(cx))
            .flatten();

        let root = v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(popover_bg)
            .child(self.render_band1_header(cx))
            .child(self.render_band2_mode_and_stepper(cx));

        match self.active_tab {
            WorkspaceTab::Config => root.child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.config_panel.clone()),
            ),
            WorkspaceTab::Guide => {
                let module = self.batch.read(cx).active_module();
                let sections = hssk_inline_guide_sections(module.as_ref(), lang);
                root.child(
                    div()
                        .id("ws-inline-guide-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(div().px_6().py_5().child(render_guide_sections(
                            &sections,
                            tr(lang, TextKey::GuideEmptyTool),
                            cx,
                        ))),
                )
            }
            WorkspaceTab::Mode(_) if !has_file => root
                .when_some(unified_banner, |this, el| this.child(el))
                .child(self.render_hero_empty_state(cx)),
            WorkspaceTab::Mode(_) => root
                .child(self.render_band3_workbook_strip(cx))
                .child(self.render_band4_execution_bar(cx))
                .when(self.advanced_open, |this| {
                    this.child(self.render_advanced_drawer(cx))
                })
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
                .when_some(unified_banner, |this, el| this.child(el))
                .child(self.results_panel.clone()),
        }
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
            evaluate_start_readiness(false, true, true, BatchMode::Create, false, true),
            StartBlockReason::NeedFacility
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Update, false, true),
            StartBlockReason::Ready
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Delete, false, true),
            StartBlockReason::Ready
        );
        assert_eq!(
            evaluate_start_readiness(true, true, true, BatchMode::Create, true, true),
            StartBlockReason::Busy
        );
        assert_eq!(
            evaluate_start_readiness(false, false, false, BatchMode::Create, true, true),
            StartBlockReason::NeedBoth
        );
        assert_eq!(
            evaluate_start_readiness(false, false, true, BatchMode::Create, true, true),
            StartBlockReason::NeedLogin
        );
        assert_eq!(
            evaluate_start_readiness(false, true, false, BatchMode::Create, true, true),
            StartBlockReason::NeedFile
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Create, true, false),
            StartBlockReason::InvalidLimit
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Create, false, false),
            StartBlockReason::NeedFacility
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, BatchMode::Create, true, true),
            StartBlockReason::Ready
        );
    }

    #[test]
    fn parse_limit_input_rejects_malformed_and_overflow() {
        assert_eq!(parse_limit_input(""), Ok(0));
        assert_eq!(parse_limit_input("   "), Ok(0));
        assert_eq!(parse_limit_input("0"), Ok(0));
        assert_eq!(parse_limit_input("25"), Ok(25));
        assert_eq!(parse_limit_input(" 25 "), Ok(25));
        assert_eq!(parse_limit_input("1000000"), Ok(1_000_000));

        assert_eq!(parse_limit_input("10a"), Err(()));
        assert_eq!(parse_limit_input("1,000"), Err(()));
        assert_eq!(parse_limit_input("-1"), Err(()));
        assert_eq!(parse_limit_input("+5"), Err(()));
        assert_eq!(parse_limit_input("1000001"), Err(()));
        assert_eq!(parse_limit_input("99999999999999"), Err(()));
    }

    #[test]
    fn persist_run_controls_never_mutates_global_batch_defaults() {
        let mut ui = UiSettings::default();
        ui.batch_defaults.delay = 2.5;
        ui.batch_defaults.limit = 17;
        ui.batch_defaults.dry_run = true;

        apply_hssk_run_controls(&mut ui, RunMode::Delete, "custom-module", 0.42, false);

        assert_eq!(ui.batch_defaults.delay, 2.5);
        assert_eq!(ui.batch_defaults.limit, 17);
        assert!(ui.batch_defaults.dry_run);

        let hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
        assert_eq!(hssk_ui.mode, RunMode::Delete);
        assert_eq!(hssk_ui.last_module_id, "custom-module");
        assert!((hssk_ui.splitter_ratio - 0.42).abs() < f32::EPSILON);
        assert!(!hssk_ui.results_split_view);
    }

    #[test]
    fn facility_readiness_requires_account_profile_for_live_mode_even_with_mapping_default() {
        let profile_with_id = ProfileData {
            username: "yt_27084_u".into(),
            healthfacilities_id: Some("27084".into()),
            ..Default::default()
        };
        let profile_blank_id = ProfileData {
            username: "yt_u".into(),
            healthfacilities_id: Some("  ".into()),
            ..Default::default()
        };

        // Dry-run allows mapping_default fallback when account profile is missing/blank.
        assert!(has_facility_id_for_run(true, None, Some("27084")));
        assert!(has_facility_id_for_run(
            true,
            Some(&profile_blank_id),
            Some("27084")
        ));
        assert!(!has_facility_id_for_run(true, None, None));

        // Live mode MUST require account profile facility ID so Column DC guard cannot be bypassed.
        assert!(!has_facility_id_for_run(false, None, Some("27084")));
        assert!(!has_facility_id_for_run(
            false,
            Some(&profile_blank_id),
            Some("27084")
        ));
        assert_eq!(
            evaluate_start_readiness(
                false,
                true,
                true,
                BatchMode::Create,
                has_facility_id_for_run(false, None, Some("27084")),
                true,
            ),
            StartBlockReason::NeedFacility
        );

        assert!(has_facility_id_for_run(
            false,
            Some(&profile_with_id),
            Some("27084")
        ));
        assert!(has_facility_id_for_run(false, Some(&profile_with_id), None));
    }

    #[test]
    fn format_advanced_options_label_summarizes_active_overrides() {
        assert_eq!(
            format_advanced_options_label(Language::Vi, 0, 1.0),
            tr(Language::Vi, TextKey::BtnAdvancedOptions)
        );
        assert_eq!(
            format_advanced_options_label(Language::En, 0, 1.0),
            tr(Language::En, TextKey::BtnAdvancedOptions)
        );
        assert_eq!(
            format_advanced_options_label(Language::Vi, 5, 1.0),
            "Tuỳ chọn nâng cao · Giới hạn 5"
        );
        assert_eq!(
            format_advanced_options_label(Language::En, 5, 2.5),
            "Advanced options · Limit 5 · 2.5s"
        );
        assert_eq!(
            format_advanced_options_label(Language::Vi, 0, 2.0),
            "Tuỳ chọn nâng cao · 2.0s"
        );
    }

    #[test]
    fn format_start_cta_label_appends_effective_row_count_when_validated() {
        assert_eq!(
            format_start_cta_label(Language::Vi, true, BatchMode::Create, None, 0),
            tr(Language::Vi, TextKey::BtnStartDryRun)
        );
        let summary = ValidationSummary {
            total_rows: 120,
            valid_rows: 120,
            invalid_rows: 0,
            warning_count: 0,
            rows_with_warnings: 0,
            blank_record_id_rows: 0,
        };
        assert_eq!(
            format_start_cta_label(Language::Vi, true, BatchMode::Create, Some(summary), 0),
            "Bắt đầu chạy thử (120 dòng)"
        );
        assert_eq!(
            format_start_cta_label(Language::En, true, BatchMode::Create, Some(summary), 1),
            "Start dry-run (1 row)"
        );
        assert_eq!(
            format_start_cta_label(Language::En, false, BatchMode::Update, Some(summary), 5),
            "Update live records (5 rows)"
        );
    }

    #[test]
    fn confirm_message_with_validation_ran_surfaces_invalid_row_warning() {
        let with_errors = ValidationSummary {
            total_rows: 10,
            valid_rows: 7,
            invalid_rows: 3,
            warning_count: 0,
            rows_with_warnings: 0,
            blank_record_id_rows: 0,
        };
        let validation_ran = Some(with_errors).is_some();
        let msg = crate::tools::hssk::confirm_production::build_confirm_message(
            Language::En,
            BatchMode::Create,
            validation_ran,
            with_errors.invalid_rows,
        );
        assert!(msg.contains("3 invalid row(s)"));
        assert!(!msg.contains("not been validated"));
    }

    #[test]
    fn format_autofill_matched_value_shows_breakdown_only_when_online_matched() {
        let offline_only = AutofillSummary {
            total_rows: 10,
            matched: 6,
            matched_offline: 6,
            matched_online: 0,
            already_filled: 2,
            unmatched: 2,
            output_path: PathBuf::from("/tmp/out_autofilled.xlsx"),
        };
        assert_eq!(
            format_autofill_matched_value(Language::Vi, &offline_only),
            "6"
        );
        assert_eq!(
            format_autofill_matched_value(Language::En, &offline_only),
            "6"
        );

        let mixed = AutofillSummary {
            total_rows: 10,
            matched: 8,
            matched_offline: 6,
            matched_online: 2,
            already_filled: 1,
            unmatched: 1,
            output_path: PathBuf::from("/tmp/out_autofilled.xlsx"),
        };
        assert_eq!(
            format_autofill_matched_value(Language::Vi, &mixed),
            "8 (6 ngoại tuyến · 2 trực tuyến)"
        );
        assert_eq!(
            format_autofill_matched_value(Language::En, &mixed),
            "8 (6 offline · 2 online)"
        );
    }

    #[test]
    fn format_validation_status_formats_clean_and_issues_with_timestamp() {
        assert_eq!(
            format_validation_status(Language::Vi, 42, true, "10:15:30"),
            "Không có lỗi · 10:15:30"
        );
        assert_eq!(
            format_validation_status(Language::En, 42, true, "10:15:30"),
            "No issues found · 10:15:30"
        );
        assert_eq!(
            format_validation_status(Language::Vi, 42, false, "10:15:30"),
            "Kiểm tra xong (42 hàng) · 10:15:30"
        );
        assert_eq!(
            format_validation_status(Language::En, 42, false, "10:15:30"),
            "Validation finished (42 rows) · 10:15:30"
        );
    }

    #[test]
    fn format_template_saved_notice_includes_localized_catalog_status() {
        let base = |catalog_status| TemplateGenerationResult {
            path: PathBuf::from("/tmp/tpl.xlsx"),
            catalog_status,
        };
        assert_eq!(
            format_template_saved_notice(Language::Vi, &base(CatalogSyncStatus::NotApplicable)),
            "Đã tạo mẫu Excel: /tmp/tpl.xlsx"
        );
        assert_eq!(
            format_template_saved_notice(
                Language::En,
                &base(CatalogSyncStatus::SyncedLive {
                    fetched_at: "2026-12-03T06:00:00Z".into()
                })
            ),
            "Template saved to: /tmp/tpl.xlsx · Catalogs synced live from HSSK"
        );
        assert_eq!(
            format_template_saved_notice(
                Language::Vi,
                &base(CatalogSyncStatus::CachedFresh {
                    fetched_at: "2026-12-03T06:00:00Z".into()
                })
            ),
            "Đã tạo mẫu Excel: /tmp/tpl.xlsx · Dùng danh mục đệm (< 24h)"
        );
        assert_eq!(
            format_template_saved_notice(
                Language::En,
                &base(CatalogSyncStatus::OfflineSeedFallback { reason: None })
            ),
            "Template saved to: /tmp/tpl.xlsx · Using built-in 2025 seed catalogs"
        );
    }

    #[test]
    fn visible_workspace_tabs_hides_unsupported_modes_and_appends_config_guide() {
        let caps_no_update = ModuleCapabilities {
            supports_create: true,
            supports_update: false,
            supports_delete: true,
            supports_export: false,
            supports_autofill: true,
        };
        assert_eq!(
            visible_workspace_tabs(&caps_no_update),
            vec![
                WorkspaceTab::Mode(BatchMode::Create),
                WorkspaceTab::Mode(BatchMode::Delete),
                WorkspaceTab::Config,
                WorkspaceTab::Guide,
            ]
        );

        let caps_all_modes = ModuleCapabilities {
            supports_create: true,
            supports_update: true,
            supports_delete: true,
            supports_export: true,
            supports_autofill: true,
        };
        assert_eq!(
            visible_workspace_tabs(&caps_all_modes),
            vec![
                WorkspaceTab::Mode(BatchMode::Create),
                WorkspaceTab::Mode(BatchMode::Update),
                WorkspaceTab::Mode(BatchMode::Delete),
                WorkspaceTab::Config,
                WorkspaceTab::Guide,
            ]
        );
    }

    #[test]
    fn hssk_inline_guide_combines_tool_and_module_sections() {
        use nexa_tool_hssk::HealthCheckupModule;

        let tool = HsskTool::new();
        let module = HealthCheckupModule;
        for lang in [Language::Vi, Language::En] {
            let tool_sections = tool.user_guide(lang);
            let module_sections = module.user_guide(lang);
            let combined = hssk_inline_guide_sections(&module, lang);
            assert!(!tool_sections.is_empty());
            assert!(!module_sections.is_empty());
            assert_eq!(combined.len(), tool_sections.len() + module_sections.len());
            assert_eq!(combined[0], tool_sections[0]);
            assert_eq!(combined[tool_sections.len()], module_sections[0]);
        }
    }

    #[test]
    fn facility_banner_actions_offers_config_only_in_dry_run_and_signin_in_live() {
        let dry_actions = facility_banner_actions(true);
        assert!(dry_actions.contains(&FacilityBannerActionKind::RetryProfile));
        assert!(dry_actions.contains(&FacilityBannerActionKind::OpenConfig));
        assert!(!dry_actions.contains(&FacilityBannerActionKind::SignIn));

        let live_actions = facility_banner_actions(false);
        assert!(live_actions.contains(&FacilityBannerActionKind::RetryProfile));
        assert!(live_actions.contains(&FacilityBannerActionKind::SignIn));
        assert!(!live_actions.contains(&FacilityBannerActionKind::OpenConfig));
    }

    #[test]
    fn resolve_mode_switch_transition_uses_clamped_actual_mode() {
        // Unsupported Update clamped back to Create: active tab stays Create and no mode change.
        assert_eq!(
            resolve_mode_switch_transition(BatchMode::Create, BatchMode::Create, false, false),
            (WorkspaceTab::Mode(BatchMode::Create), false, false)
        );
        assert_eq!(
            resolve_mode_switch_transition(BatchMode::Create, BatchMode::Create, true, false),
            (WorkspaceTab::Mode(BatchMode::Create), false, true)
        );
        assert_eq!(
            resolve_mode_switch_transition(BatchMode::Create, BatchMode::Create, false, true),
            (WorkspaceTab::Mode(BatchMode::Create), false, true)
        );

        // Supported Create -> Delete transition updates tab, marks mode_changed, and validates.
        assert_eq!(
            resolve_mode_switch_transition(BatchMode::Create, BatchMode::Delete, false, false),
            (WorkspaceTab::Mode(BatchMode::Delete), true, true)
        );
    }
}
