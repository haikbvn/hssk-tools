use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use hssk_core::auth::{AuthClient, ProfileData, ProfileOutcome, TokenData, mask};
use hssk_core::config::Settings;
use hssk_core::errors::HsskError;
use hssk_core::events::{LogEvent, MessageCode, Msg, RowStatus};
use hssk_core::excel::coerce::coerce_row;
use hssk_core::excel::reader::{self, CellValue};
use hssk_core::excel::template::make_template;
use hssk_core::maintenance::{find_old_runs, purge_runs};
use hssk_core::mapping::{MappingConfig, filter_for_delete, load_mapping};
use hssk_core::payload::builder;
use hssk_core::pipeline::results::{RowOutcome, RunSummary};
use hssk_core::pipeline::runner::{self, Callbacks, RunOptions};
use hssk_core::ui_settings::{Language, RunMode, UiSettings};
use hssk_core::updater::{self, Asset, ReleaseInfo, UpdateDownloadError};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::dialogs::{
    about::open_about_dialog,
    confirm_production::{build_confirm_message, open_confirm_production_dialog},
    guide::open_guide_dialog,
    legal::open_legal_dialog,
    preferences::open_preferences_dialog,
    sponsor::open_sponsor_dialog,
    support::open_support_dialog,
};
use crate::i18n::{TextKey, format_ttl, render_log, render_msg, tr};
use crate::theme::{SemanticTone, production_banner_colors, surface_tint};
use crate::views::results_panel::{
    CounterBadge, ResultsPanel, ValidationProblem, ValidationSummary,
};
use crate::{
    ChooseExcel, CopySelection, ExportSupportBundle, OpenAbout, OpenPreferences, OpenPrivacy,
    OpenReportsRoot, OpenSecurity, OpenSponsor, OpenTerms, OpenUserGuide, PurgeOldReports,
    StartRun, StopRun, ValidateFile,
};

#[derive(Debug, Clone)]
pub enum WorkspaceSession {
    Authenticated {
        token: TokenData,
        profile: Option<ProfileData>,
    },
    Offline,
}

#[derive(Debug, Clone)]
pub enum WorkspaceEvent {
    SwitchAccountRequested(WorkspaceSession),
    SignOutRequested,
    SignInRequested,
    LanguageChanged(Language),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeSeverity {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
struct NoticeMessage {
    severity: NoticeSeverity,
    text: String,
}

#[derive(Debug, Clone)]
enum UpdateBannerState {
    Hidden,
    AvailableLink {
        version: String,
        html_url: String,
    },
    AvailableDownload {
        version: String,
        asset: Asset,
        html_url: String,
    },
    Downloading {
        version: String,
        pct: u32,
    },
    Notice {
        severity: NoticeSeverity,
        text: String,
        link_url: Option<String>,
    },
}

enum ValidateMsg {
    Progress(usize, usize),
    Problem(ValidationProblem),
    Finished(ValidationSummary),
    Failed { message: String, msg: Option<Msg> },
}

enum RunMsg {
    Progress(usize, usize),
    Row(RowOutcome),
    Log(LogEvent),
    Finished(RunSummary),
    Failed { message: String, msg: Option<Msg> },
}

enum DownloadMsg {
    Progress(u64, u64),
    Finished(PathBuf),
    Cancelled,
    Failed { verify_error: bool },
}

/// Middle-elide a long path to at most `max_chars` Unicode characters.
pub fn elide_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 5 {
        return text.to_string();
    }
    let keep = max_chars - 1; // 1 char for '…'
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

/// Check whether a facility ID is available from either the signed-in profile or mapping defaults.
pub fn has_resolved_facility_id(
    profile: Option<&ProfileData>,
    mapping_default_facility: Option<&str>,
) -> bool {
    let from_profile = profile
        .and_then(|p| p.healthfacilities_id.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let from_mapping = mapping_default_facility
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    from_profile || from_mapping
}

fn extract_mapping_default_facility(settings: &Settings) -> Option<String> {
    let path = settings.ensure_mapping_file().ok()?;
    let mapping = load_mapping(&path, None).ok()?;
    match mapping
        .defaults
        .medical_record_info
        .get("healthfacilitiesId")
    {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn cell_to_identifier_str(cell: Option<&CellValue>) -> String {
    match cell {
        None | Some(CellValue::Empty) => String::new(),
        Some(CellValue::String(s)) => s.trim().to_string(),
        Some(CellValue::Int(i)) => i.to_string(),
        Some(CellValue::Float(f)) => {
            if f.is_finite() && f.fract() == 0.0 {
                format!("{}", *f as i64)
            } else {
                f.to_string()
            }
        }
        Some(CellValue::Bool(b)) => b.to_string(),
        Some(CellValue::DateTime(dt)) => dt.to_string(),
    }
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
    mode: RunMode,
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
    if mode == RunMode::Create && !has_facility_id {
        return StartBlockReason::NeedFacility;
    }
    StartBlockReason::Ready
}

pub struct WorkspaceShellView {
    lang: Language,
    settings: Settings,
    ui_settings: Arc<Mutex<UiSettings>>,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    session: WorkspaceSession,
    focus_handle: FocusHandle,

    // Session & facility tracking
    retrying_profile: bool,
    profile_error: Option<String>,
    mapping_default_facility: Option<String>,
    token_low_warned: bool,
    token_expired_logged: bool,

    // Data & run controls
    excel_path: Option<PathBuf>,
    validated_path: Option<PathBuf>,
    validated_invalid: usize,
    mode: RunMode,
    delay_input: Entity<InputState>,
    limit_input: Entity<InputState>,
    dry_run: bool,
    retry_pending: bool,

    // Active job tokens (Some(_) <=> job running)
    validate_cancel: Option<CancellationToken>,
    run_cancel: Option<CancellationToken>,
    update_check_cancel: Option<CancellationToken>,
    download_cancel: Option<CancellationToken>,
    profile_cancel: Option<CancellationToken>,

    // Banners & results panel
    error_banner: Option<NoticeMessage>,
    update_banner: UpdateBannerState,
    results_panel: Entity<ResultsPanel>,

    _subs: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceShellView {}

impl Drop for WorkspaceShellView {
    fn drop(&mut self) {
        self.cancel_all_tokens();
    }
}

impl Focusable for WorkspaceShellView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WorkspaceShellView {
    pub fn new(
        lang: Language,
        settings: Settings,
        ui_settings: Arc<Mutex<UiSettings>>,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        session: WorkspaceSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_ui = ui_settings.lock().map(|u| u.clone()).unwrap_or_default();
        let initial_excel = initial_ui
            .last_file
            .as_deref()
            .map(PathBuf::from)
            .filter(|p| p.exists());

        let delay_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("1.0");
            st.set_value(format!("{:.1}", initial_ui.delay), window, cx);
            st
        });
        let limit_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("0");
            st.set_value(initial_ui.limit.to_string(), window, cx);
            st
        });

        let sub_delay = cx.subscribe_in(&delay_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_limit = cx.subscribe_in(&limit_input, window, |_, _, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });

        let results_panel =
            cx.new(|cx| ResultsPanel::new(lang, initial_ui.splitter_ratio, window, cx));

        let needs_profile_fetch = matches!(
            &session,
            WorkspaceSession::Authenticated { profile: None, .. }
        );
        let mapping_default_facility = extract_mapping_default_facility(&settings);

        let mut view = Self {
            lang,
            settings,
            ui_settings,
            tokio_rt,
            session,
            focus_handle: cx.focus_handle(),
            retrying_profile: false,
            profile_error: None,
            mapping_default_facility,
            token_low_warned: false,
            token_expired_logged: false,
            excel_path: initial_excel,
            validated_path: None,
            validated_invalid: 0,
            mode: initial_ui.mode,
            delay_input,
            limit_input,
            dry_run: initial_ui.dry_run,
            retry_pending: false,
            validate_cancel: None,
            run_cancel: None,
            update_check_cancel: None,
            download_cancel: None,
            profile_cancel: None,
            error_banner: None,
            update_banner: UpdateBannerState::Hidden,
            results_panel,
            _subs: vec![sub_delay, sub_limit],
        };

        view.focus_handle.focus(window, cx);
        view.start_ttl_ticker(cx);
        if needs_profile_fetch {
            view.retry_profile(cx);
        }
        if initial_ui.auto_purge {
            view.run_auto_purge_on_launch();
        }
        if initial_ui.check_updates {
            view.start_update_check(cx);
        }
        view
    }

    /// True if any foreground-blocking worker (validate, batch run, or update download) is active.
    pub fn is_busy(&self) -> bool {
        self.validate_cancel.is_some()
            || self.run_cancel.is_some()
            || self.download_cancel.is_some()
    }

    fn is_pipeline_busy(&self) -> bool {
        self.validate_cancel.is_some() || self.run_cancel.is_some()
    }

    fn cancel_all_tokens(&self) {
        for token in [
            self.run_cancel.as_ref(),
            self.validate_cancel.as_ref(),
            self.download_cancel.as_ref(),
            self.update_check_cancel.as_ref(),
            self.profile_cancel.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            token.cancel();
        }
    }

    /// Cancel all active workers when the user attempts to close the window mid-run.
    pub fn cancel_all_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_all_tokens();
        let lang = self.lang;
        let msg = tr(lang, TextKey::MsgStillStopping).to_string();
        self.error_banner = Some(NoticeMessage {
            severity: NoticeSeverity::Warning,
            text: msg.clone(),
        });
        if !window.has_active_dialog(cx) {
            window.open_dialog(cx, move |dialog, _window, _cx| {
                dialog
                    .title(tr(lang, TextKey::DlgStillStopping))
                    .width(px(420.0))
                    .centered()
                    .child(div().text_sm().line_height(px(20.0)).child(msg.clone()))
                    .footer(
                        DialogFooter::new().child(
                            Button::new("close-guard-ok")
                                .primary()
                                .label(tr(lang, TextKey::BtnOk))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        ),
                    )
            });
        }
        cx.notify();
    }

    pub fn splitter_ratio(&self, cx: &App) -> f32 {
        self.results_panel.read(cx).splitter_ratio()
    }

    pub fn persist_run_controls(&self, cx: &App) {
        if let Ok(mut ui) = self.ui_settings.lock() {
            ui.delay = self.parsed_delay(cx);
            ui.limit = self.parsed_limit(cx);
            ui.dry_run = self.dry_run;
            ui.mode = self.mode;
            ui.splitter_ratio = self.splitter_ratio(cx);
            let _ = ui.save(&self.settings);
        }
    }

    fn valid_token(&self) -> Option<&TokenData> {
        match &self.session {
            WorkspaceSession::Authenticated { token, .. }
                if token.is_valid(self.settings.token_exp_skew) =>
            {
                Some(token)
            }
            _ => None,
        }
    }

    fn current_profile(&self) -> Option<&ProfileData> {
        match &self.session {
            WorkspaceSession::Authenticated { profile, .. } => profile.as_ref(),
            WorkspaceSession::Offline => None,
        }
    }

    fn has_facility_id(&self) -> bool {
        has_resolved_facility_id(
            self.current_profile(),
            self.mapping_default_facility.as_deref(),
        )
    }

    fn start_readiness(&self) -> StartBlockReason {
        evaluate_start_readiness(
            self.is_pipeline_busy(),
            self.valid_token().is_some(),
            self.excel_path.is_some(),
            self.mode,
            self.has_facility_id(),
        )
    }

    fn start_tooltip(&self) -> &'static str {
        match self.start_readiness() {
            StartBlockReason::Ready => tr(self.lang, TextKey::TipStartReady),
            StartBlockReason::Busy => tr(self.lang, TextKey::TipStartBusy),
            StartBlockReason::NeedBoth => tr(self.lang, TextKey::TipStartNeedBoth),
            StartBlockReason::NeedLogin => tr(self.lang, TextKey::TipStartNeedLogin),
            StartBlockReason::NeedFile => tr(self.lang, TextKey::TipStartNeedFile),
            StartBlockReason::NeedFacility => tr(self.lang, TextKey::TipStartNeedFacility),
        }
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

    fn set_notice(
        &mut self,
        severity: NoticeSeverity,
        text: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.error_banner = Some(NoticeMessage {
            severity,
            text: text.into(),
        });
        cx.notify();
    }

    fn set_language_live(
        &mut self,
        new_lang: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lang != new_lang {
            self.lang = new_lang;
            self.results_panel.update(cx, |panel, cx| {
                panel.set_language(new_lang, window, cx);
            });
            cx.emit(WorkspaceEvent::LanguageChanged(new_lang));
            cx.notify();
        }
    }

    fn toggle_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.lang.toggled();
        self.set_language_live(next, window, cx);
    }

    // ── Startup tasks: TTL ticker, auto-purge, update check ──────────────────

    fn start_ttl_ticker(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_alive = this.update(cx, |view, cx| {
                    if let WorkspaceSession::Authenticated { ref token, .. } = view.session {
                        let valid = token.is_valid(view.settings.token_exp_skew);
                        let rem = token.seconds_remaining();
                        if !valid {
                            if !view.token_expired_logged {
                                view.token_expired_logged = true;
                                let msg = tr(view.lang, TextKey::LogTokenExpired).to_string();
                                view.results_panel
                                    .update(cx, |p, cx| p.append_log(&msg, cx));
                            }
                        } else if let Some(s) = rem
                            && s < 300
                            && !view.token_low_warned
                        {
                            view.token_low_warned = true;
                            let msg = tr(view.lang, TextKey::LogTokenLow).to_string();
                            view.results_panel
                                .update(cx, |p, cx| p.append_log(&msg, cx));
                        }
                        cx.notify();
                    }
                });
                if keep_alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn run_auto_purge_on_launch(&mut self) {
        let Ok(base) = self.settings.output_dir() else {
            return;
        };
        let old = find_old_runs(&base, self.settings.output_retention_days, None);
        if old.is_empty() {
            return;
        }
        let removed = purge_runs(&old);
        if removed > 0 {
            let msg = match self.lang {
                Language::Vi => format!("Đã xoá {removed} thư mục báo cáo cũ khi khởi động."),
                Language::En => format!("Removed {removed} old report folder(s) on launch."),
            };
            self.error_banner = Some(NoticeMessage {
                severity: NoticeSeverity::Info,
                text: msg,
            });
        }
    }

    fn start_update_check(&mut self, cx: &mut Context<Self>) {
        let cancel = CancellationToken::new();
        self.update_check_cancel = Some(cancel.clone());
        let (tx, mut rx) = mpsc::unbounded_channel::<Option<ReleaseInfo>>();
        let rt = self.tokio_rt.clone();

        rt.spawn(async move {
            let res = tokio::select! {
                biased;
                _ = cancel.cancelled() => None,
                info = updater::fetch_release_info(None) => info,
            };
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.flatten();
            let _ = this.update(cx, |view, cx| {
                view.update_check_cancel = None;
                let Some(info) = result else {
                    return;
                };
                if !updater::is_newer(&info.tag, hssk_core::crate_version()) {
                    return;
                }
                let version = info.tag.trim_start_matches(['v', 'V']).to_string();
                let asset = updater::select_asset(
                    &info.assets,
                    std::env::consts::OS,
                    std::env::consts::ARCH,
                )
                .cloned();
                view.update_banner = match asset {
                    Some(a) if a.sha256.is_some() => UpdateBannerState::AvailableDownload {
                        version,
                        asset: a,
                        html_url: info.html_url,
                    },
                    _ => UpdateBannerState::AvailableLink {
                        version,
                        html_url: info.html_url,
                    },
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn start_update_download(
        &mut self,
        version: String,
        asset: Asset,
        html_url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.download_cancel.is_some() {
            return;
        }
        let cancel = CancellationToken::new();
        self.download_cancel = Some(cancel.clone());
        self.update_banner = UpdateBannerState::Downloading {
            version: version.clone(),
            pct: 0,
        };
        cx.notify();

        let (tx, mut rx) = mpsc::unbounded_channel::<DownloadMsg>();
        let settings = self.settings.clone();
        let rt = self.tokio_rt.clone();

        rt.spawn(async move {
            let tx_prog = tx.clone();
            let res = updater::download_asset(
                &asset,
                &settings,
                None,
                move |done, total| {
                    let _ = tx_prog.send(DownloadMsg::Progress(done, total));
                },
                cancel,
            )
            .await;

            match res {
                Ok(path) => {
                    let _ = tx.send(DownloadMsg::Finished(path));
                }
                Err(UpdateDownloadError::Cancelled) => {
                    let _ = tx.send(DownloadMsg::Cancelled);
                }
                Err(
                    UpdateDownloadError::ChecksumMismatch
                    | UpdateDownloadError::SizeMismatch { .. }
                    | UpdateDownloadError::MissingDigest,
                ) => {
                    let _ = tx.send(DownloadMsg::Failed { verify_error: true });
                }
                Err(_) => {
                    let _ = tx.send(DownloadMsg::Failed {
                        verify_error: false,
                    });
                }
            }
        });

        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let html_clone = html_url.clone();
                let ver_clone = version.clone();
                let res = cx.update_window(win_handle, |_, window, cx| {
                    let _ = this.update(cx, |view, cx| match msg {
                        DownloadMsg::Progress(done, total) => {
                            let pct = done
                                .saturating_mul(100)
                                .checked_div(total)
                                .unwrap_or(0)
                                .min(100) as u32;
                            view.update_banner = UpdateBannerState::Downloading {
                                version: ver_clone,
                                pct,
                            };
                            cx.notify();
                        }
                        DownloadMsg::Finished(path) => {
                            view.download_cancel = None;
                            view.handle_downloaded_update(path, html_clone, window, cx);
                        }
                        DownloadMsg::Cancelled => {
                            view.download_cancel = None;
                            view.update_banner = UpdateBannerState::Hidden;
                            cx.notify();
                        }
                        DownloadMsg::Failed { verify_error } => {
                            view.download_cancel = None;
                            let text = tr(
                                view.lang,
                                if verify_error {
                                    TextKey::UpdateVerifyFailed
                                } else {
                                    TextKey::UpdateDownloadFailed
                                },
                            )
                            .to_string();
                            view.update_banner = UpdateBannerState::Notice {
                                severity: NoticeSeverity::Warning,
                                text,
                                link_url: Some(html_clone),
                            };
                            cx.notify();
                        }
                    });
                });
                if res.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if let Some(ref cancel) = self.download_cancel {
            cancel.cancel();
        }
        cx.notify();
    }

    fn handle_downloaded_update(
        &mut self,
        path: PathBuf,
        html_url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_banner = UpdateBannerState::Hidden;

        #[cfg(target_os = "windows")]
        {
            let lang = self.lang;
            let cancel_focus = cx.focus_handle().tab_stop(true);
            let initial_focus = std::rc::Rc::new(std::cell::Cell::new(true));
            window.open_dialog(cx, move |dialog, window, cx| {
                if initial_focus.replace(false) {
                    cancel_focus.focus(window, cx);
                }
                let path_launch = path.clone();
                let focus_no = cancel_focus.clone();
                dialog
                    .title(tr(lang, TextKey::UpdateInstallWinTitle))
                    .width(px(440.0))
                    .centered()
                    .overlay_closable(false)
                    .child(
                        div()
                            .text_sm()
                            .line_height(px(20.0))
                            .child(tr(lang, TextKey::UpdateInstallWinConfirm)),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("win-upd-no")
                                    .secondary()
                                    .track_focus(&focus_no)
                                    .label(tr(lang, TextKey::BtnNo))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("win-upd-yes")
                                    .primary()
                                    .label(tr(lang, TextKey::BtnYes))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let _ = open::that(&path_launch);
                                        cx.quit();
                                    }),
                            ),
                    )
            });
            let _ = html_url;
        }

        #[cfg(target_os = "macos")]
        {
            let _ = (window, html_url);
            let _ = open::that(&path);
            self.update_banner = UpdateBannerState::Notice {
                severity: NoticeSeverity::Success,
                text: tr(self.lang, TextKey::UpdateInstallMacHint).to_string(),
                link_url: None,
            };
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (window, path);
            self.update_banner = UpdateBannerState::Notice {
                severity: NoticeSeverity::Info,
                text: tr(self.lang, TextKey::UpdateDownloaded).to_string(),
                link_url: Some(html_url),
            };
        }

        cx.notify();
    }

    // ── Profile refresh (direct Tokio channel bridge) ────────────────────────

    fn reload_mapping_facility(&mut self, cx: &mut Context<Self>) {
        self.mapping_default_facility = extract_mapping_default_facility(&self.settings);
        cx.notify();
    }

    fn retry_profile(&mut self, cx: &mut Context<Self>) {
        // Also reload mapping.yaml defaults so external edits to healthfacilitiesId take effect.
        self.mapping_default_facility = extract_mapping_default_facility(&self.settings);

        let token_str = match &self.session {
            WorkspaceSession::Authenticated { token, .. } => token.token.clone(),
            WorkspaceSession::Offline => {
                cx.notify();
                return;
            }
        };
        if self.retrying_profile {
            cx.notify();
            return;
        }
        self.retrying_profile = true;
        self.profile_error = None;
        let cancel = CancellationToken::new();
        self.profile_cancel = Some(cancel.clone());
        let settings = self.settings.clone();
        let rt = self.tokio_rt.clone();
        cx.notify();

        let (tx, mut rx) = mpsc::unbounded_channel::<Result<ProfileOutcome, String>>();
        rt.spawn(async move {
            let res = tokio::select! {
                biased;
                _ = cancel.cancelled() => return,
                out = async move {
                    let client = AuthClient::new(settings.clone()).map_err(|e| e.to_string())?;
                    client
                        .refresh_profile(&settings, &token_str)
                        .await
                        .map_err(|e| e.to_string())
                } => out,
            };
            let _ = tx.send(res);
        });

        cx.spawn(async move |this, cx| {
            let res = rx.recv().await;
            let _ = this.update(cx, |view, cx| {
                view.retrying_profile = false;
                view.profile_cancel = None;
                let Some(outcome) = res else {
                    return;
                };
                if let WorkspaceSession::Authenticated {
                    ref mut profile, ..
                } = view.session
                {
                    match outcome {
                        Ok(ProfileOutcome::Loaded(p)) => {
                            *profile = Some(p);
                            view.profile_error = None;
                        }
                        Ok(ProfileOutcome::Unavailable { reason }) => {
                            view.profile_error = Some(reason);
                        }
                        Err(err) => {
                            view.profile_error = Some(err);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── File picking, recent files, template, mapping ────────────────────────

    fn choose_excel(&mut self, cx: &mut Context<Self>) {
        if self.is_pipeline_busy() {
            return;
        }
        let mut dlg = rfd::AsyncFileDialog::new()
            .set_title(tr(self.lang, TextKey::BtnChooseExcel))
            .add_filter("Excel (*.xlsx, *.xlsm)", &["xlsx", "xlsm"]);

        if let Some(ref cur) = self.excel_path {
            if let Some(parent) = cur.parent()
                && parent.exists()
            {
                dlg = dlg.set_directory(parent);
            }
        } else if let Ok(ui) = self.ui_settings.lock()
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

    fn set_excel_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.excel_path = Some(path.clone());
        self.validated_path = None;
        self.validated_invalid = 0;
        if let Ok(mut ui) = self.ui_settings.lock() {
            ui.last_file = Some(path.to_string_lossy().into_owned());
            ui.push_recent_file(&path);
            let _ = ui.save(&self.settings);
        }
        cx.notify();
    }

    fn open_recent_file(&mut self, path_str: String, cx: &mut Context<Self>) {
        let p = PathBuf::from(&path_str);
        if p.exists() {
            self.set_excel_path(p, cx);
            return;
        }
        if let Ok(mut ui) = self.ui_settings.lock() {
            ui.recent_files.retain(|x| x != &path_str);
            let _ = ui.save(&self.settings);
        }
        let msg = match self.lang {
            Language::Vi => format!("File không còn tồn tại: {path_str}"),
            Language::En => format!("File no longer exists: {path_str}"),
        };
        self.set_notice(NoticeSeverity::Warning, msg, cx);
    }

    fn load_mapping_for_mode(&self, mode: RunMode) -> Result<MappingConfig, HsskError> {
        let base = self.settings.ensure_mapping_file()?;
        let overlay = match mode {
            RunMode::Create => None,
            RunMode::Update | RunMode::Delete => Some(self.settings.ensure_update_overlay_file()?),
        };
        load_mapping(&base, overlay.as_deref())
    }

    fn make_excel_template(&mut self, cx: &mut Context<Self>) {
        let mode = self.mode;
        let lang = self.lang;
        let settings = self.settings.clone();
        let default_name = match mode {
            RunMode::Create => "hssk_template.xlsx",
            RunMode::Update => "hssk_update_template.xlsx",
            RunMode::Delete => "hssk_delete_template.xlsx",
        };
        let mut dlg = rfd::AsyncFileDialog::new()
            .set_title(tr(lang, TextKey::BtnTemplate))
            .set_file_name(default_name)
            .add_filter("Excel (*.xlsx)", &["xlsx"]);
        if let Some(ref cur) = self.excel_path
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
                    let base = settings.ensure_mapping_file()?;
                    let overlay = match mode {
                        RunMode::Create => None,
                        RunMode::Update | RunMode::Delete => {
                            Some(settings.ensure_update_overlay_file()?)
                        }
                    };
                    let mut mapping = load_mapping(&base, overlay.as_deref())?;
                    if mode == RunMode::Delete {
                        mapping = filter_for_delete(&mapping)?;
                    }
                    make_template(&mapping, &dest, true, true)
                })
                .await;

            let _ = this.update(cx, |view, cx| match res {
                Ok(saved) => {
                    let _ = open::that(&saved);
                    let msg = match view.lang {
                        Language::Vi => format!("Đã tạo mẫu Excel: {}", saved.display()),
                        Language::En => format!("Template saved to: {}", saved.display()),
                    };
                    view.set_notice(NoticeSeverity::Success, msg, cx);
                }
                Err(err) => {
                    view.set_notice(
                        NoticeSeverity::Error,
                        format!("{}: {err}", tr(view.lang, TextKey::DlgTemplateError)),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn open_mapping_file(&mut self, cx: &mut Context<Self>) {
        match self.settings.ensure_mapping_file() {
            Ok(path) => {
                let _ = open::that(&path);
            }
            Err(err) => {
                self.set_notice(
                    NoticeSeverity::Error,
                    format!("{}: {err}", tr(self.lang, TextKey::DlgMappingError)),
                    cx,
                );
            }
        }
    }

    fn open_reports_root(&mut self, cx: &mut Context<Self>) {
        match self.settings.output_dir() {
            Ok(dir) => {
                let _ = std::fs::create_dir_all(&dir);
                let _ = open::that(&dir);
            }
            Err(err) => {
                self.set_notice(NoticeSeverity::Error, err.to_string(), cx);
            }
        }
    }

    fn purge_old_reports_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(base) = self.settings.output_dir() else {
            return;
        };
        let days = self.settings.output_retention_days;
        let old = find_old_runs(&base, days, None);
        if old.is_empty() {
            let msg = match self.lang {
                Language::Vi => format!("Không có thư mục báo cáo nào cũ hơn {days} ngày."),
                Language::En => format!("No report folders are older than {days} days."),
            };
            self.set_notice(NoticeSeverity::Info, msg, cx);
            return;
        }

        let count = old.len();
        let lang = self.lang;
        let prompt = match lang {
            Language::Vi => format!(
                "Xoá {count} thư mục báo cáo cũ hơn {days} ngày?\nThao tác này không thể hoàn tác."
            ),
            Language::En => format!(
                "Delete {count} report folder(s) older than {days} days?\nThis cannot be undone."
            ),
        };
        let ws = cx.entity().downgrade();
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let initial_focus = std::rc::Rc::new(std::cell::Cell::new(true));

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let old_paths = old.clone();
            let ws_weak = ws.clone();
            let no_focus = cancel_focus.clone();

            dialog
                .title(tr(lang, TextKey::DlgPurgeTitle))
                .width(px(440.0))
                .centered()
                .overlay_closable(false)
                .child(div().text_sm().line_height(px(20.0)).child(prompt.clone()))
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("purge-no")
                                .secondary()
                                .track_focus(&no_focus)
                                .label(tr(lang, TextKey::BtnNo))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("purge-yes")
                                .danger()
                                .label(tr(lang, TextKey::BtnYes))
                                .on_click(move |_, window, cx| {
                                    let removed = purge_runs(&old_paths);
                                    window.close_dialog(cx);
                                    let _ = ws_weak.update(cx, |view, cx| {
                                        let msg = match view.lang {
                                            Language::Vi => {
                                                format!("Đã xoá {removed} thư mục báo cáo cũ.")
                                            }
                                            Language::En => {
                                                format!("Deleted {removed} old report folder(s).")
                                            }
                                        };
                                        view.set_notice(NoticeSeverity::Info, msg, cx);
                                    });
                                }),
                        ),
                )
        });
    }

    // ── Offline Validation (Tokio task + channel bridge) ─────────────────────

    fn start_validate(&mut self, cx: &mut Context<Self>) {
        if self.is_pipeline_busy() {
            return;
        }
        let Some(input_path) = self.excel_path.clone() else {
            return;
        };
        self.error_banner = None;

        let mut mapping = match self.load_mapping_for_mode(self.mode) {
            Ok(m) => m,
            Err(err) => {
                self.set_notice(
                    NoticeSeverity::Error,
                    format!("{}: {err}", tr(self.lang, TextKey::DlgValidation)),
                    cx,
                );
                return;
            }
        };
        if self.mode == RunMode::Delete {
            match filter_for_delete(&mapping) {
                Ok(m) => mapping = m,
                Err(err) => {
                    self.set_notice(
                        NoticeSeverity::Error,
                        format!("{}: {err}", tr(self.lang, TextKey::DlgValidation)),
                        cx,
                    );
                    return;
                }
            }
        }
        let bad_targets = builder::validate_targets(&mapping);
        if !bad_targets.is_empty() {
            let msg = match self.lang {
                Language::Vi => format!(
                    "{}: Mapping chứa trường API không hợp lệ: {:?}",
                    tr(self.lang, TextKey::DlgValidation),
                    bad_targets
                ),
                Language::En => format!(
                    "{}: Mapping contains unknown API target(s): {:?}",
                    tr(self.lang, TextKey::DlgValidation),
                    bad_targets
                ),
            };
            self.set_notice(NoticeSeverity::Error, msg, cx);
            return;
        }

        self.validated_path = None;
        self.validated_invalid = 0;
        self.results_panel.update(cx, |panel, cx| {
            panel.reset(true, cx);
        });

        let cancel = CancellationToken::new();
        self.validate_cancel = Some(cancel.clone());
        let (tx, mut rx) = mpsc::unbounded_channel::<ValidateMsg>();
        let rt = self.tokio_rt.clone();
        let validated_target_path = input_path.clone();

        rt.spawn(async move {
            let join = tokio::task::spawn_blocking(move || {
                let mut header_warnings = Vec::new();
                let rows = match reader::read_rows(
                    &input_path,
                    &mapping,
                    Some(|w: Msg| header_warnings.push(w)),
                ) {
                    Ok(r) => r,
                    Err(err) => {
                        let attached = err.msg().cloned();
                        let synth_msg = attached.clone().unwrap_or_else(|| {
                            Msg::new(MessageCode::Passthrough).with_detail(err.to_string())
                        });
                        let _ = tx.send(ValidateMsg::Problem(ValidationProblem {
                            row_index: mapping.header_row,
                            identifier: String::new(),
                            errors: vec![synth_msg],
                            warnings: vec![],
                        }));
                        let _ = tx.send(ValidateMsg::Failed {
                            message: err.to_string(),
                            msg: attached,
                        });
                        return;
                    }
                };

                for w in &header_warnings {
                    let _ = tx.send(ValidateMsg::Problem(ValidationProblem {
                        row_index: mapping.header_row,
                        identifier: String::new(),
                        errors: vec![],
                        warnings: vec![w.clone()],
                    }));
                }

                let total = rows.len();
                let mut valid = 0usize;
                let mut invalid = 0usize;
                let mut warns = header_warnings.len();
                let mut cancelled = false;
                let mut last_prog = std::time::Instant::now() - Duration::from_secs(1);

                for (i, row) in rows.iter().enumerate() {
                    if cancel.is_cancelled() {
                        cancelled = true;
                        break;
                    }
                    if last_prog.elapsed() >= Duration::from_millis(100) {
                        last_prog = std::time::Instant::now();
                        let _ = tx.send(ValidateMsg::Progress(i, total));
                    }
                    let res = coerce_row(&row.raw, &mapping, row.row_index);
                    if res.ok() {
                        valid += 1;
                    } else {
                        invalid += 1;
                    }
                    warns += res.warnings.len();
                    if !(res.ok() && res.warnings.is_empty()) {
                        let id_cell = row.raw.get(&mapping.identifier.column);
                        let identifier = cell_to_identifier_str(id_cell);
                        let _ = tx.send(ValidateMsg::Problem(ValidationProblem {
                            row_index: row.row_index,
                            identifier,
                            errors: res.errors,
                            warnings: res.warnings,
                        }));
                    }
                }

                let _ = tx.send(ValidateMsg::Progress(valid + invalid, total));
                let _ = tx.send(ValidateMsg::Finished(ValidationSummary {
                    valid,
                    invalid,
                    warns,
                    total,
                    cancelled,
                }));
            });
            let _ = join.await;
        });

        cx.notify();

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let res = this.update(cx, |view, cx| match msg {
                    ValidateMsg::Progress(done, total) => {
                        view.results_panel.update(cx, |p, cx| {
                            p.set_progress(done, total, cx);
                        });
                    }
                    ValidateMsg::Problem(problem) => {
                        view.results_panel.update(cx, |p, cx| {
                            p.add_validation_row(problem, cx);
                        });
                    }
                    ValidateMsg::Finished(summary) => {
                        view.results_panel.update(cx, |p, cx| {
                            p.flush_now(cx);
                            if summary.invalid == 0 && summary.warns == 0 {
                                p.set_status(tr(view.lang, TextKey::MsgNoIssues), cx);
                            } else {
                                let st = match view.lang {
                                    Language::Vi => {
                                        format!("Kiểm tra xong ({} hàng).", summary.total)
                                    }
                                    Language::En => {
                                        format!("Validation finished ({} rows).", summary.total)
                                    }
                                };
                                p.set_status(st, cx);
                            }
                            p.set_counters(
                                vec![
                                    CounterBadge {
                                        label_key: TextKey::CounterValid,
                                        count: summary.valid,
                                        tone: SemanticTone::Success,
                                    },
                                    CounterBadge {
                                        label_key: TextKey::CounterWarns,
                                        count: summary.warns,
                                        tone: SemanticTone::Warning,
                                    },
                                    CounterBadge {
                                        label_key: TextKey::CounterInvalid,
                                        count: summary.invalid,
                                        tone: SemanticTone::Danger,
                                    },
                                ],
                                cx,
                            );
                        });
                        if !summary.cancelled {
                            view.validated_path = Some(validated_target_path.clone());
                            view.validated_invalid = summary.invalid;
                        }
                        cx.notify();
                    }
                    ValidateMsg::Failed { message, msg } => {
                        view.results_panel.update(cx, |p, cx| {
                            p.flush_now(cx);
                            p.set_status(tr(view.lang, TextKey::LblError), cx);
                        });
                        let is_file_err = msg.as_ref().is_some_and(|m| {
                            matches!(
                                m.code,
                                MessageCode::FileMissingColumns | MessageCode::FileDuplicateColumns
                            )
                        });
                        if !is_file_err {
                            let rendered = msg
                                .as_ref()
                                .map(|m| render_msg(m, view.lang))
                                .unwrap_or(message);
                            view.set_notice(
                                NoticeSeverity::Error,
                                format!("{}: {rendered}", tr(view.lang, TextKey::DlgValidation)),
                                cx,
                            );
                        }
                    }
                });
                if res.is_err() {
                    break;
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.validate_cancel = None;
                cx.notify();
            });
        })
        .detach();
    }

    // ── Batch Run (Tokio task + channel bridge + ConfirmProduction guard) ────

    fn request_start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.start_readiness() != StartBlockReason::Ready {
            return;
        }
        self.error_banner = None;

        if !self.dry_run {
            let validated_cur =
                self.validated_path.is_some() && self.validated_path == self.excel_path;
            let msg =
                build_confirm_message(self.lang, self.mode, validated_cur, self.validated_invalid);
            let ws = cx.entity().downgrade();
            open_confirm_production_dialog(
                self.lang,
                msg,
                move |_window, cx| {
                    let _ = ws.update(cx, |view, cx| {
                        view.launch_batch_run(cx);
                    });
                },
                window,
                cx,
            );
        } else {
            self.launch_batch_run(cx);
        }
    }

    fn launch_batch_run(&mut self, cx: &mut Context<Self>) {
        let Some(input_path) = self.excel_path.clone() else {
            return;
        };
        let Some(token_data) = self.valid_token() else {
            return;
        };
        let token_str = Zeroizing::new(token_data.token.clone());
        let mode = self.mode;

        let mut mapping = match self.load_mapping_for_mode(mode) {
            Ok(m) => m,
            Err(err) => {
                self.set_notice(
                    NoticeSeverity::Error,
                    format!("{}: {err}", tr(self.lang, TextKey::DlgMappingError)),
                    cx,
                );
                return;
            }
        };

        if matches!(mode, RunMode::Update | RunMode::Delete)
            && !mapping
                .columns
                .values()
                .any(|spec| spec.target == "medicalRecordId" && spec.required)
        {
            let key = if mode == RunMode::Update {
                TextKey::MsgUpdateNeedsRecordId
            } else {
                TextKey::MsgDeleteNeedsRecordId
            };
            self.set_notice(NoticeSeverity::Error, tr(self.lang, key), cx);
            return;
        }

        if mode == RunMode::Delete {
            match filter_for_delete(&mapping) {
                Ok(m) => mapping = m,
                Err(err) => {
                    self.set_notice(
                        NoticeSeverity::Error,
                        format!("{}: {err}", tr(self.lang, TextKey::DlgMappingError)),
                        cx,
                    );
                    return;
                }
            }
        }

        let delay = self.parsed_delay(cx);
        let limit_val = self.parsed_limit(cx);
        let limit = (limit_val > 0).then_some(limit_val as usize);
        let dry_run = self.dry_run;
        let retry_pending = mode == RunMode::Create && self.retry_pending;

        // Persist run preferences
        self.persist_run_controls(cx);

        let mut run_settings = self.settings.clone();
        run_settings.request_delay = delay;

        self.results_panel.update(cx, |p, cx| {
            p.reset(false, cx);
        });

        let cancel = CancellationToken::new();
        self.run_cancel = Some(cancel.clone());
        let (tx, mut rx) = mpsc::unbounded_channel::<RunMsg>();
        let rt = self.tokio_rt.clone();

        let tx_prog = tx.clone();
        let tx_row = tx.clone();
        let tx_log = tx.clone();
        let callbacks = Callbacks {
            on_progress: Arc::new(move |done, total| {
                let _ = tx_prog.send(RunMsg::Progress(done, total));
            }),
            on_row: Arc::new(move |outcome| {
                let _ = tx_row.send(RunMsg::Row(outcome));
            }),
            on_log: Arc::new(move |ev| {
                let _ = tx_log.send(RunMsg::Log(ev));
            }),
        };

        let opts = RunOptions {
            input_path,
            mapping,
            token: token_str,
            dry_run,
            limit,
            settings: run_settings,
            ledger_override: None,
            retry_pending,
            cancel,
        };

        rt.spawn(async move {
            let res = match mode {
                RunMode::Create => runner::run(opts, callbacks).await,
                RunMode::Update => runner::run_update(opts, callbacks).await,
                RunMode::Delete => runner::run_delete(opts, callbacks).await,
            };
            match res {
                Ok(summary) => {
                    let _ = tx.send(RunMsg::Finished(summary));
                }
                Err(err) => {
                    let msg = err.msg().cloned();
                    let _ = tx.send(RunMsg::Failed {
                        message: err.to_string(),
                        msg,
                    });
                }
            }
        });

        cx.notify();

        cx.spawn(async move |this, cx| {
            while let Some(msg) = rx.recv().await {
                let res = this.update(cx, |view, cx| match msg {
                    RunMsg::Progress(done, total) => {
                        view.results_panel.update(cx, |p, cx| {
                            p.set_progress(done, total, cx);
                        });
                    }
                    RunMsg::Row(outcome) => {
                        view.results_panel.update(cx, |p, cx| {
                            p.add_row(outcome, cx);
                        });
                    }
                    RunMsg::Log(ev) => {
                        let rendered = render_log(&ev, view.lang);
                        view.results_panel.update(cx, |p, cx| {
                            p.append_log(&rendered, cx);
                        });
                        if matches!(
                            ev.code,
                            Some(MessageCode::LogTokenShort | MessageCode::LogDrift)
                        ) {
                            view.set_notice(NoticeSeverity::Warning, rendered, cx);
                        }
                    }
                    RunMsg::Finished(summary) => {
                        view.handle_run_finished(summary, cx);
                    }
                    RunMsg::Failed { message, msg } => {
                        view.results_panel.update(cx, |p, cx| {
                            p.flush_now(cx);
                            p.set_status(tr(view.lang, TextKey::LblError), cx);
                        });
                        let text = msg
                            .as_ref()
                            .map(|m| render_msg(m, view.lang))
                            .unwrap_or(message);
                        view.set_notice(
                            NoticeSeverity::Error,
                            format!("{}: {text}", tr(view.lang, TextKey::DlgRunFailed)),
                            cx,
                        );
                    }
                });
                if res.is_err() {
                    break;
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.run_cancel = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn handle_run_finished(&mut self, summary: RunSummary, cx: &mut Context<Self>) {
        let lang = self.lang;
        let processed = summary.outcomes.len();
        let skipped = summary.count(RowStatus::SkippedAlready);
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
                Language::Vi => {
                    format!(
                        "Đã xử lý {processed}/{} hàng trước khi dừng.",
                        summary.total
                    )
                }
                Language::En => {
                    format!(
                        "Processed {processed} of {} rows before stopping.",
                        summary.total
                    )
                }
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
            Language::Vi => format!("Báo cáo: {}", summary.run_dir.display()),
            Language::En => format!("Report: {}", summary.run_dir.display()),
        });

        let summary_log = format!("\n{}", lines.join("\n"));
        self.results_panel.update(cx, |p, cx| {
            p.flush_now(cx);
            p.record_run(summary.run_dir.clone(), cx);
            p.set_status(status_line, cx);
            p.append_log(&summary_log, cx);
        });
        cx.notify();
    }

    fn stop_active_job(&mut self, cx: &mut Context<Self>) {
        if let Some(ref cancel) = self.run_cancel {
            cancel.cancel();
        }
        if let Some(ref cancel) = self.validate_cancel {
            cancel.cancel();
        }
        cx.notify();
    }

    // ── Dialog launchers ─────────────────────────────────────────────────────

    fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        open_preferences_dialog(
            self.settings.clone(),
            self.ui_settings.clone(),
            move |lang_changed, window, cx| {
                let _ = ws.update(cx, |view, cx| {
                    let ui_snapshot = view.ui_settings.lock().ok().map(|ui| ui.clone());
                    if let Some(ui) = ui_snapshot {
                        let delay_s = format!("{:.1}", ui.delay);
                        let limit_s = ui.limit.to_string();
                        let dry = ui.dry_run;
                        let new_lang = ui.language;

                        view.delay_input.update(cx, |st, cx| {
                            st.set_value(delay_s, window, cx);
                        });
                        view.limit_input.update(cx, |st, cx| {
                            st.set_value(limit_s, window, cx);
                        });
                        view.dry_run = dry;
                        if lang_changed {
                            view.set_language_live(new_lang, window, cx);
                        }
                    }
                    view.mapping_default_facility =
                        extract_mapping_default_facility(&view.settings);
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    fn ui_snapshot_json(&self) -> Value {
        let ui = self
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();
        json!({
            "language": ui.language,
            "dry_run": self.dry_run,
            "check_updates": ui.check_updates,
            "auto_purge": ui.auto_purge,
            "delay": ui.delay,
            "limit": ui.limit,
            "mode": self.mode,
        })
    }

    fn open_support_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let snapshot = self.ui_snapshot_json();
        open_support_dialog(
            self.lang,
            self.settings.clone(),
            snapshot,
            move |msg, _window, cx| {
                let _ = ws.update(cx, |view, cx| {
                    view.set_notice(NoticeSeverity::Info, msg, cx);
                });
            },
            window,
            cx,
        );
    }

    // ── Render helpers ───────────────────────────────────────────────────────

    fn render_safety_stepper(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let logged_in = self.valid_token().is_some();
        let file_chosen = self.excel_path.is_some();
        let validated = self.validated_path.is_some() && self.validated_path == self.excel_path;
        let is_live = !self.dry_run;

        let step = |label: &'static str, done: bool, danger_active: bool| {
            let color = if danger_active {
                theme.danger
            } else if done {
                theme.success
            } else {
                theme.muted_foreground
            };
            let glyph = if danger_active {
                "!"
            } else if done {
                "✓"
            } else {
                "○"
            };
            h_flex()
                .items_center()
                .gap(px(4.0))
                .text_xs()
                .text_color(color)
                .child(div().font_weight(gpui_kit::FontWeight::BOLD).child(glyph))
                .child(
                    div()
                        .font_weight(if done || danger_active {
                            gpui_kit::FontWeight::SEMIBOLD
                        } else {
                            gpui_kit::FontWeight::NORMAL
                        })
                        .child(label),
                )
        };

        let arrow = || {
            div()
                .text_xs()
                .text_color(theme.muted_foreground.alpha(0.6))
                .child("→")
        };

        h_flex()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(5.0))
            .rounded(px(999.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(step(tr(lang, TextKey::StepperLogin), logged_in, false))
            .child(arrow())
            .child(step(tr(lang, TextKey::StepperFile), file_chosen, false))
            .child(arrow())
            .child(step(tr(lang, TextKey::StepperValidated), validated, false))
            .child(arrow())
            .child(step(
                if self.dry_run {
                    tr(lang, TextKey::StepperDryRun)
                } else {
                    tr(lang, TextKey::StepperCommit)
                },
                false,
                is_live,
            ))
    }

    fn render_session_cluster(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;

        match &self.session {
            WorkspaceSession::Authenticated { token, profile } => {
                let rem = token.seconds_remaining();
                let (tone_color, state_label) = match rem {
                    Some(s) if s <= 0 => (theme.danger, tr(lang, TextKey::SessionExpired)),
                    Some(s) if s <= 300 => (theme.warning, tr(lang, TextKey::SessionExpiring)),
                    _ => (theme.success, tr(lang, TextKey::SessionOnline)),
                };
                let identity = profile
                    .as_ref()
                    .map(ProfileData::identity_label)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Token {}", mask(&token.token)));
                let ttl_text = format_ttl(lang, rem);
                let session_snapshot = self.session.clone();

                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(999.0))
                            .border_1()
                            .border_color(tone_color.alpha(0.35))
                            .bg(surface_tint(tone_color, is_dark))
                            .child(div().size(px(7.0)).rounded(px(999.0)).bg(tone_color))
                            .child(
                                div()
                                    .max_w(px(180.0))
                                    .truncate()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(identity),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(tone_color)
                                    .child(format!("· {state_label} ({ttl_text})")),
                            ),
                    )
                    .when(profile.is_none(), |this| {
                        this.child(
                            Button::new("ws-retry-profile")
                                .secondary()
                                .compact()
                                .loading(self.retrying_profile)
                                .icon(IconName::RefreshCw)
                                .label(tr(lang, TextKey::RetryProfileCta))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.retry_profile(cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("ws-switch-account")
                            .secondary()
                            .compact()
                            .label(tr(lang, TextKey::SwitchAccountCta))
                            .disabled(self.is_pipeline_busy())
                            .on_click(cx.listener(move |_this, _, _window, cx| {
                                cx.emit(WorkspaceEvent::SwitchAccountRequested(
                                    session_snapshot.clone(),
                                ));
                            })),
                    )
                    .child(
                        Button::new("ws-sign-out")
                            .ghost()
                            .compact()
                            .label(tr(lang, TextKey::SignOutCta))
                            .disabled(self.is_pipeline_busy())
                            .on_click(cx.listener(|_this, _, _window, cx| {
                                cx.emit(WorkspaceEvent::SignOutRequested);
                            })),
                    )
            }
            WorkspaceSession::Offline => h_flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(999.0))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.muted)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(Icon::new(IconName::CircleAlert).with_size(Size::XSmall))
                        .child(tr(lang, TextKey::SessionOffline)),
                )
                .child(
                    Button::new("ws-sign-in")
                        .primary()
                        .compact()
                        .icon(IconName::User)
                        .label(tr(lang, TextKey::SignInHeaderCta))
                        .disabled(self.is_pipeline_busy())
                        .on_click(cx.listener(|_this, _, _window, cx| {
                            cx.emit(WorkspaceEvent::SignInRequested);
                        })),
                ),
        }
    }

    fn render_in_window_menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let ws = cx.entity().downgrade();
        let recent_files: Vec<String> = self
            .ui_settings
            .lock()
            .map(|u| u.recent_files.clone())
            .unwrap_or_default();
        let busy = self.is_pipeline_busy();

        let ws_file = ws.clone();
        let file_btn = Button::new("toolbar-menu-file")
            .ghost()
            .compact()
            .small()
            .dropdown_caret(true)
            .label(tr(lang, TextKey::MenuFile))
            .dropdown_menu(move |mut menu, window, cx| {
                menu = menu
                    .menu_with_disabled(
                        tr(lang, TextKey::MenuOpenExcel),
                        Box::new(ChooseExcel),
                        busy,
                    )
                    .submenu(tr(lang, TextKey::MenuOpenRecent), window, cx, {
                        let recent = recent_files.clone();
                        let ws_rec = ws_file.clone();
                        move |mut sub, _, _| {
                            if recent.is_empty() {
                                sub = sub.item(
                                    PopupMenuItem::new(tr(lang, TextKey::MenuRecentEmpty))
                                        .disabled(true),
                                );
                            } else {
                                for path_str in &recent {
                                    let p_owned = path_str.clone();
                                    let label = elide_middle(path_str, 52);
                                    let ws_click = ws_rec.clone();
                                    sub = sub.item(
                                        PopupMenuItem::new(label).disabled(busy).on_click(
                                            move |_, _, cx| {
                                                let _ = ws_click.update(cx, |v, cx| {
                                                    v.open_recent_file(p_owned.clone(), cx);
                                                });
                                            },
                                        ),
                                    );
                                }
                            }
                            sub
                        }
                    })
                    .separator()
                    .menu(
                        tr(lang, TextKey::MenuOpenReportsRoot),
                        Box::new(OpenReportsRoot),
                    )
                    .menu(
                        tr(lang, TextKey::MenuPurgeReports),
                        Box::new(PurgeOldReports),
                    );
                menu
            });

        let help_btn = Button::new("toolbar-menu-help")
            .ghost()
            .compact()
            .small()
            .dropdown_caret(true)
            .label(tr(lang, TextKey::MenuHelp))
            .dropdown_menu(move |menu, _, _| {
                menu.menu_with_icon(
                    tr(lang, TextKey::MenuUserGuide),
                    Icon::new(IconName::BookOpen),
                    Box::new(OpenUserGuide),
                )
                .menu_with_icon(
                    tr(lang, TextKey::MenuSupportBundle),
                    Icon::new(IconName::Download),
                    Box::new(ExportSupportBundle),
                )
                .separator()
                .menu(tr(lang, TextKey::MenuTerms), Box::new(OpenTerms))
                .menu(tr(lang, TextKey::MenuPrivacy), Box::new(OpenPrivacy))
                .menu(tr(lang, TextKey::MenuSecurity), Box::new(OpenSecurity))
                .separator()
                .menu_with_icon(
                    tr(lang, TextKey::MenuSponsor),
                    Icon::new(IconName::Heart),
                    Box::new(OpenSponsor),
                )
                .separator()
                .menu_with_icon(
                    tr(lang, TextKey::MenuAbout),
                    Icon::new(IconName::Info),
                    Box::new(OpenAbout),
                )
            });

        h_flex()
            .items_center()
            .justify_between()
            .px(px(16.0))
            .py(px(4.0))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                h_flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(file_btn)
                    .child(
                        Button::new("toolbar-menu-settings")
                            .ghost()
                            .compact()
                            .small()
                            .icon(IconName::Settings)
                            .label(tr(lang, TextKey::MenuSettings))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_preferences(window, cx);
                            })),
                    )
                    .child(help_btn),
            )
            .child(self.render_safety_stepper(cx))
    }

    fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;

        match &self.update_banner {
            UpdateBannerState::Hidden => None,
            UpdateBannerState::AvailableLink { version, html_url } => {
                let text = match lang {
                    Language::Vi => format!("Đã có phiên bản mới: {version}"),
                    Language::En => format!("A new version is available: {version}"),
                };
                let url = html_url.clone();
                Some(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme.info.alpha(0.4))
                        .bg(surface_tint(theme.info, is_dark))
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    Icon::new(IconName::Info)
                                        .with_size(Size::Small)
                                        .text_color(theme.info),
                                )
                                .child(div().text_xs().text_color(theme.foreground).child(text)),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Button::new("upd-open-link")
                                        .primary()
                                        .compact()
                                        .small()
                                        .icon(IconName::ExternalLink)
                                        .label(tr(lang, TextKey::UpdateLink))
                                        .on_click(move |_, _, _| {
                                            let _ = open::that(&url);
                                        }),
                                )
                                .child(
                                    Button::new("upd-dismiss-link")
                                        .ghost()
                                        .compact()
                                        .small()
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.update_banner = UpdateBannerState::Hidden;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element(),
                )
            }
            UpdateBannerState::AvailableDownload {
                version,
                asset,
                html_url,
            } => {
                let text = match lang {
                    Language::Vi => format!("Đã có phiên bản mới: {version}"),
                    Language::En => format!("A new version is available: {version}"),
                };
                let ver_clone = version.clone();
                let asset_clone = asset.clone();
                let url_clone = html_url.clone();
                Some(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme.info.alpha(0.4))
                        .bg(surface_tint(theme.info, is_dark))
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    Icon::new(IconName::Download)
                                        .with_size(Size::Small)
                                        .text_color(theme.info),
                                )
                                .child(div().text_xs().text_color(theme.foreground).child(text)),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    Button::new("upd-download-install")
                                        .primary()
                                        .compact()
                                        .small()
                                        .icon(IconName::Download)
                                        .label(tr(lang, TextKey::UpdateDownloadInstall))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_update_download(
                                                ver_clone.clone(),
                                                asset_clone.clone(),
                                                url_clone.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new("upd-dismiss-dl")
                                        .ghost()
                                        .compact()
                                        .small()
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.update_banner = UpdateBannerState::Hidden;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element(),
                )
            }
            UpdateBannerState::Downloading { version, pct } => {
                let text = match lang {
                    Language::Vi => format!("Đang tải bản cập nhật {version}… {pct}%"),
                    Language::En => format!("Downloading update {version}… {pct}%"),
                };
                let pct_f = *pct as f32;
                Some(
                    h_flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme.info.alpha(0.4))
                        .bg(surface_tint(theme.info, is_dark))
                        .child(div().text_xs().text_color(theme.foreground).child(text))
                        .child(
                            div().flex_1().child(
                                Progress::new("upd-download-progress")
                                    .with_size(Size::Small)
                                    .value(pct_f)
                                    .color(theme.info),
                            ),
                        )
                        .child(
                            Button::new("upd-cancel-dl")
                                .secondary()
                                .compact()
                                .small()
                                .label(tr(lang, TextKey::UpdateCancel))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_update_download(cx);
                                })),
                        )
                        .into_any_element(),
                )
            }
            UpdateBannerState::Notice {
                severity,
                text,
                link_url,
            } => {
                let color = match severity {
                    NoticeSeverity::Success => theme.success,
                    NoticeSeverity::Warning => theme.warning,
                    NoticeSeverity::Error => theme.danger,
                    NoticeSeverity::Info => theme.info,
                };
                let text_owned = text.clone();
                let url_opt = link_url.clone();
                Some(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(color.alpha(0.4))
                        .bg(surface_tint(color, is_dark))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(text_owned),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .when_some(url_opt, |this, url| {
                                    this.child(
                                        Button::new("upd-open-browser")
                                            .secondary()
                                            .compact()
                                            .small()
                                            .icon(IconName::ExternalLink)
                                            .label(tr(lang, TextKey::UpdateOpenInBrowser))
                                            .on_click(move |_, _, _| {
                                                let _ = open::that(&url);
                                            }),
                                    )
                                })
                                .child(
                                    Button::new("upd-dismiss-notice")
                                        .ghost()
                                        .compact()
                                        .small()
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.update_banner = UpdateBannerState::Hidden;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element(),
                )
            }
        }
    }

    fn render_data_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let busy = self.is_pipeline_busy();
        let has_file = self.excel_path.is_some();
        let full_path = self.excel_path.as_ref().map(|p| p.display().to_string());
        let display_path = full_path
            .as_deref()
            .map(|p| elide_middle(p, 56))
            .unwrap_or_else(|| tr(lang, TextKey::LblNoFile).to_string());
        let recent_files: Vec<String> = self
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

        v_flex()
            .p(px(12.0))
            .gap(px(8.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(tr(lang, TextKey::GroupData)),
            )
            .child(
                h_flex()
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
                    .child(
                        div()
                            .id("ws-selected-file-path")
                            .flex_1()
                            .min_w(px(120.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .text_xs()
                            .text_color(if has_file {
                                theme.foreground
                            } else {
                                theme.muted_foreground
                            })
                            .truncate()
                            .when_some(full_path, |this, full| {
                                this.tooltip(move |window, cx| {
                                    Tooltip::new(full.clone()).build(window, cx)
                                })
                            })
                            .child(display_path),
                    )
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
    }

    fn render_run_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let busy = self.is_pipeline_busy();
        let readiness = self.start_readiness();
        let start_enabled = readiness == StartBlockReason::Ready;
        let start_tooltip = self.start_tooltip();
        let is_live = !self.dry_run;
        let mode = self.mode;

        let start_label = if self.dry_run {
            tr(lang, TextKey::BtnStartDryRun)
        } else {
            match mode {
                RunMode::Create => tr(lang, TextKey::BtnStartCreateLive),
                RunMode::Update => tr(lang, TextKey::BtnStartUpdateLive),
                RunMode::Delete => tr(lang, TextKey::BtnStartDeleteLive),
            }
        };

        let prod_banner_text = match mode {
            RunMode::Create => tr(lang, TextKey::BannerProductionCreate),
            RunMode::Update => tr(lang, TextKey::BannerProductionUpdate),
            RunMode::Delete => tr(lang, TextKey::BannerProductionDelete),
        };
        let (prod_bg, prod_fg, prod_border) = production_banner_colors(theme);

        let mode_btn = |id: &'static str, target: RunMode, label_key: TextKey| {
            let active = mode == target;
            Button::new(id)
                .compact()
                .small()
                .disabled(busy)
                .tooltip(tr(lang, TextKey::TipMode))
                .when(active, |b| b.primary())
                .when(!active, |b| b.secondary())
                .label(tr(lang, label_key))
                .on_click(cx.listener(move |this, _, _window, cx| {
                    if this.mode != target {
                        this.mode = target;
                        this.validated_path = None;
                        this.validated_invalid = 0;
                        cx.notify();
                    }
                }))
        };

        let show_facility_prompt =
            self.valid_token().is_some() && self.mode == RunMode::Create && !self.has_facility_id();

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
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(tr(lang, TextKey::GroupRun)),
            )
            // Row 1: mode + delay + limit + dry-run + start/stop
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
                                        RunMode::Create,
                                        TextKey::ModeCreate,
                                    ))
                                    .child(mode_btn(
                                        "mode-update",
                                        RunMode::Update,
                                        TextKey::ModeUpdate,
                                    ))
                                    .child(mode_btn(
                                        "mode-delete",
                                        RunMode::Delete,
                                        TextKey::ModeDelete,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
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
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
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
                                    .checked(self.dry_run)
                                    .disabled(busy)
                                    .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                        this.dry_run = *checked;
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
                                    .when(self.dry_run, |b| b.primary().icon(IconName::Play))
                                    .when(!self.dry_run, |b| {
                                        b.danger().icon(IconName::TriangleAlert)
                                    })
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
            // Conditional --retry-pending checkbox (Create mode only, Plan 011 parity)
            .when(mode == RunMode::Create, |this| {
                this.child(
                    h_flex().items_center().gap(px(8.0)).child(
                        Checkbox::new("ws-retry-pending")
                            .label(tr(lang, TextKey::ChkRetryPending))
                            .tooltip(tr(lang, TextKey::TipRetryPending))
                            .checked(self.retry_pending)
                            .disabled(busy)
                            .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                this.retry_pending = *checked;
                                cx.notify();
                            })),
                    ),
                )
            })
            // Facility-ID preflight inline prompt (Decision 2)
            .when(show_facility_prompt, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(8.0))
                        .child(div().flex_1().child(Alert::warning(
                            "ws-facility-missing-prompt",
                            tr(lang, TextKey::InlineFacilityMissing),
                        )))
                        .child(
                            Button::new("ws-reload-mapping-facility")
                                .secondary()
                                .compact()
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .label(tr(lang, TextKey::BtnReloadMapping))
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.reload_mapping_facility(cx);
                                })),
                        ),
                )
            })
            // High-contrast red PRODUCTION warning banner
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
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_color(prod_fg)
                        .child(prod_banner_text),
                )
            })
    }
}

impl Render for WorkspaceShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session_cluster = self.render_session_cluster(cx);
        let menu_bar = self.render_in_window_menu_bar(cx);
        let update_banner = self.render_update_banner(cx);
        let data_card = self.render_data_card(cx);
        let run_card = self.render_run_card(cx);

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let login_url = self.settings.login_url.clone();
        let drag_border_color = theme.info;
        let drag_bg_tint = surface_tint(theme.info, is_dark);

        let header = h_flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.popover)
            // Left clinical brand + dry-run/live pill
            .child(
                h_flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(30.0))
                            .rounded(px(8.0))
                            .bg(surface_tint(theme.primary, is_dark))
                            .text_color(theme.primary)
                            .child(Icon::new(IconName::Building2).with_size(Size::Small)),
                    )
                    .child(
                        v_flex()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(tr(lang, TextKey::AppTitle)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(if self.dry_run {
                                        theme.warning
                                    } else {
                                        theme.danger
                                    })
                                    .child(if self.dry_run {
                                        tr(lang, TextKey::DryRunSafetyPill)
                                    } else {
                                        tr(lang, TextKey::LiveModeSafetyPill)
                                    }),
                            ),
                    ),
            )
            // Right session cluster + portal link + VI/EN
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(session_cluster)
                    .child(
                        Button::new("ws-open-portal")
                            .ghost()
                            .compact()
                            .icon(IconName::ExternalLink)
                            .on_click(move |_, _, _| {
                                let _ = open::that(&login_url);
                            }),
                    )
                    .child(
                        Button::new("ws-lang-toggle")
                            .ghost()
                            .compact()
                            .icon(IconName::Globe)
                            .label(tr(lang, TextKey::LangSwitchLabel))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_language(window, cx);
                            })),
                    ),
            );

        let profile_missing_alert = match (&self.session, &self.profile_error) {
            (WorkspaceSession::Authenticated { profile: None, .. }, Some(err)) => Some(format!(
                "{}: {err}",
                tr(lang, TextKey::ProfileUnavailableBadge)
            )),
            _ => None,
        };

        let notice_el = self.error_banner.clone().map(|notice| {
            let alert = match notice.severity {
                NoticeSeverity::Info => Alert::info("ws-notice-banner", notice.text),
                NoticeSeverity::Success => Alert::success("ws-notice-banner", notice.text),
                NoticeSeverity::Warning => Alert::warning("ws-notice-banner", notice.text),
                NoticeSeverity::Error => Alert::error("ws-notice-banner", notice.text),
            };
            alert
                .with_size(Size::Small)
                .on_close(cx.listener(|this, _, _, cx| {
                    this.error_banner = None;
                    cx.notify();
                }))
        });

        let footer = h_flex().items_center().justify_center().py(px(4.0)).child(
            Button::new("ws-footer-sponsor")
                .ghost()
                .compact()
                .xsmall()
                .icon(IconName::Heart)
                .label(tr(lang, TextKey::FooterSponsor))
                .on_click(cx.listener(|this, _, window, cx| {
                    open_sponsor_dialog(this.lang, window, cx);
                })),
        );

        v_flex()
            .id("hssk-workspace-root")
            .key_context("HsskWorkspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            // Keyboard & OS menu actions
            .on_action(cx.listener(|this, _: &ChooseExcel, _window, cx| {
                this.choose_excel(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.open_preferences(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ValidateFile, _window, cx| {
                this.start_validate(cx);
            }))
            .on_action(cx.listener(|this, _: &StartRun, window, cx| {
                this.request_start_run(window, cx);
            }))
            .on_action(cx.listener(|this, _: &StopRun, _window, cx| {
                this.stop_active_job(cx);
            }))
            .on_action(cx.listener(|this, _: &CopySelection, _window, cx| {
                this.results_panel.update(cx, |p, cx| {
                    p.copy_selected_row(cx);
                });
            }))
            .on_action(cx.listener(|this, _: &OpenReportsRoot, _window, cx| {
                this.open_reports_root(cx);
            }))
            .on_action(cx.listener(|this, _: &PurgeOldReports, window, cx| {
                this.purge_old_reports_prompt(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenUserGuide, window, cx| {
                open_guide_dialog(this.lang, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportSupportBundle, window, cx| {
                this.open_support_bundle(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTerms, window, cx| {
                open_legal_dialog(this.lang, 0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPrivacy, window, cx| {
                open_legal_dialog(this.lang, 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSecurity, window, cx| {
                open_legal_dialog(this.lang, 2, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSponsor, window, cx| {
                open_sponsor_dialog(this.lang, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenAbout, window, cx| {
                open_about_dialog(this.lang, window, cx);
            }))
            // Workspace-wide drag-and-drop for Excel files
            .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
                style
                    .border_2()
                    .border_dashed()
                    .border_color(drag_border_color)
                    .bg(drag_bg_tint)
            })
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                if this.is_pipeline_busy() {
                    return;
                }
                if let Some(excel) = first_excel_path(paths.paths()) {
                    this.set_excel_path(excel, cx);
                } else {
                    this.set_notice(
                        NoticeSeverity::Warning,
                        tr(this.lang, TextKey::DropInvalidFile),
                        cx,
                    );
                }
            }))
            .child(header)
            .child(menu_bar)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(16.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .gap(px(10.0))
                    .when_some(notice_el, |this, el| this.child(el))
                    .when_some(update_banner, |this, el| this.child(el))
                    .when_some(profile_missing_alert, |this, msg| {
                        this.child(
                            Alert::warning("ws-profile-missing-banner", msg).with_size(Size::Small),
                        )
                    })
                    .child(data_card)
                    .child(run_card)
                    .child(self.results_panel.clone())
                    .child(footer),
            )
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
    fn facility_id_preflight_and_start_readiness_enforce_create_mode_guard() {
        let empty_prof = ProfileData {
            username: "u".into(),
            display_name: "Dr A".into(),
            healthfacilities_id: None,
            captured_at: 0.0,
        };
        let valid_prof = ProfileData {
            healthfacilities_id: Some("20045".into()),
            ..empty_prof.clone()
        };

        assert!(!has_resolved_facility_id(None, None));
        assert!(!has_resolved_facility_id(Some(&empty_prof), Some("   ")));
        assert!(has_resolved_facility_id(Some(&valid_prof), None));
        assert!(has_resolved_facility_id(None, Some("20045")));

        // Create mode without facility ID is blocked with NeedFacility
        assert_eq!(
            evaluate_start_readiness(false, true, true, RunMode::Create, false),
            StartBlockReason::NeedFacility
        );
        // Update/Delete modes do NOT require facility ID up front
        assert_eq!(
            evaluate_start_readiness(false, true, true, RunMode::Update, false),
            StartBlockReason::Ready
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, RunMode::Delete, false),
            StartBlockReason::Ready
        );
        // Offline / missing file / busy checks
        assert_eq!(
            evaluate_start_readiness(true, true, true, RunMode::Create, true),
            StartBlockReason::Busy
        );
        assert_eq!(
            evaluate_start_readiness(false, false, false, RunMode::Create, true),
            StartBlockReason::NeedBoth
        );
        assert_eq!(
            evaluate_start_readiness(false, false, true, RunMode::Create, true),
            StartBlockReason::NeedLogin
        );
        assert_eq!(
            evaluate_start_readiness(false, true, false, RunMode::Create, true),
            StartBlockReason::NeedFile
        );
        assert_eq!(
            evaluate_start_readiness(false, true, true, RunMode::Create, true),
            StartBlockReason::Ready
        );
    }

    #[test]
    fn tokio_channel_bridge_drains_events_from_non_tokio_future() {
        // Proves our async channel pattern (tokio_rt.spawn -> mpsc::unbounded_channel -> GPUI executor)
        // drains cleanly without requiring a Tokio reactor on the receiver side.
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel::<usize>();
        let cancel = CancellationToken::new();
        let cancel_worker = cancel.clone();

        rt.spawn(async move {
            for i in 1..=3 {
                if cancel_worker.is_cancelled() {
                    break;
                }
                let _ = tx.send(i);
            }
        });

        // Drive receiver on std poll loop (no Tokio runtime context entered!)
        let mut received = Vec::new();
        let start = std::time::Instant::now();
        while received.len() < 3 && start.elapsed() < Duration::from_secs(2) {
            if let Ok(v) = rx.try_recv() {
                received.push(v);
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert_eq!(received, vec![1, 2, 3]);
    }
}
