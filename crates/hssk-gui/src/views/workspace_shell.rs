use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::link::Link;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, EventEmitter, ExternalPaths, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px, relative, rems,
};
use hssk_app::BatchMode;
use hssk_platform::auth::{ProfileData, ProfileOutcome, mask};
use hssk_platform::events::Language;
use hssk_platform::maintenance::{find_old_runs, purge_runs};
use hssk_platform::ui_settings::ThemePreference;
use hssk_platform::updater::RELEASES_PAGE_URL;
use serde_json::{Value, json};

use crate::app::actions::{
    ChooseExcel, CloseTab, CopySelection, ExportSupportBundle, OpenAbout, OpenPreferences,
    OpenPrivacy, OpenReportsRoot, OpenSecurity, OpenSponsor, OpenTerms, OpenUserGuide,
    PurgeOldReports, QuitApp, StartRun, StopRun, ToggleSidebar, ValidateFile,
};
use crate::app::root::{AppServices, NavTarget, WorkspaceSession};
use crate::app::theme::{SemanticTone, surface_tint, tone_color};
use crate::components::{
    BannerAction, ErrorBanner, ErrorBannerKind, NavHelpAction, NavRail, TitlebarTabStrip,
    WorkspaceTabItem, WorkspaceTabState, build_help_nav_section, build_workspace_nav_sections,
};
use crate::controllers::{
    HistoryController, SessionController, SessionEvent, SessionState, UpdateBannerState,
    UpdaterController, UpdaterEvent,
};
use crate::dialogs::{
    about::open_about_dialog, legal::open_legal_dialog, sponsor::open_sponsor_dialog,
    support::open_support_dialog,
};
use crate::i18n::{TextKey, format_ttl, tr};
use crate::views::batch_workspace::{BatchWorkspaceEvent, BatchWorkspaceView};
use crate::views::guide_view::{GuideEvent, GuideTab, GuideView};
use crate::views::history_view::{HistoryView, HistoryViewEvent};
use crate::views::settings_view::{SettingsEvent, SettingsView};

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum WorkspaceEvent {
    SwitchAccountRequested(WorkspaceSession),
    SignOutRequested,
    SignInRequested,
    LanguageChanged(Language),
    ThemeChanged(ThemePreference),
}

fn next_theme(pref: ThemePreference) -> ThemePreference {
    match pref {
        ThemePreference::System => ThemePreference::Light,
        ThemePreference::Light => ThemePreference::Dark,
        ThemePreference::Dark => ThemePreference::System,
    }
}

fn theme_icon(pref: ThemePreference) -> IconName {
    match pref {
        ThemePreference::System => IconName::Monitor,
        ThemePreference::Light => IconName::Sun,
        ThemePreference::Dark => IconName::Moon,
    }
}

fn theme_label(lang: Language, pref: ThemePreference) -> &'static str {
    match pref {
        ThemePreference::System => tr(lang, TextKey::ThemeSystem),
        ThemePreference::Light => tr(lang, TextKey::ThemeLight),
        ThemePreference::Dark => tr(lang, TextKey::ThemeDark),
    }
}

fn nav_target_element_id(target: &NavTarget) -> SharedString {
    match target {
        NavTarget::ClinicalModule(id) => format!("ws-tab-mod-{id}").into(),
        NavTarget::History => "ws-tab-history".into(),
        NavTarget::Settings => "ws-tab-settings".into(),
        NavTarget::Guide => "ws-tab-guide".into(),
    }
}

fn batch_mode_from_history_kind(kind: &str) -> BatchMode {
    match kind.to_ascii_lowercase().as_str() {
        "update" => BatchMode::Update,
        "delete" => BatchMode::Delete,
        _ => BatchMode::Create,
    }
}

fn monogram_from_label(label: &str) -> String {
    let chars: Vec<char> = label
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if chars.is_empty() {
        "HS".to_string()
    } else {
        chars.into_iter().collect()
    }
}

pub struct WorkspaceShellView {
    lang: Language,
    services: AppServices,
    focus_handle: FocusHandle,
    nav_target: NavTarget,
    tab_state: WorkspaceTabState<NavTarget>,
    sidebar_collapsed: bool,

    session: Entity<SessionController>,
    updater: Entity<UpdaterController>,
    history_ctrl: Entity<HistoryController>,
    batch_view: Entity<BatchWorkspaceView>,
    history_view: Entity<HistoryView>,
    settings_view: Entity<SettingsView>,
    guide_view: Entity<GuideView>,

    profile_error: Option<String>,
    token_low_warned: bool,
    token_expired_logged: bool,
    shell_notice: Option<(ErrorBannerKind, String, Option<String>)>,

    _subs: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for WorkspaceShellView {}

impl Drop for WorkspaceShellView {
    fn drop(&mut self) {
        // Controllers cancel their own background tasks on drop.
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
        services: AppServices,
        session: Entity<SessionController>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_ui = services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();

        let updater = cx
            .new(|_| UpdaterController::new(services.settings.clone(), services.tokio_rt.clone()));
        let history_ctrl = cx.new(|_| {
            HistoryController::new(services.history_service.clone(), services.tokio_rt.clone())
        });
        let batch_view = cx
            .new(|cx| BatchWorkspaceView::new(lang, services.clone(), session.clone(), window, cx));
        let history_view = cx
            .new(|cx| HistoryView::new(lang, services.registry.clone(), history_ctrl.clone(), cx));

        let initial_module = batch_view.read(cx).active_module_id(cx);
        let settings_view = cx.new(|cx| SettingsView::new(services.clone(), window, cx));
        let guide_view = cx.new(|cx| GuideView::new(lang, services.registry.clone(), cx));

        let initial_target = NavTarget::ClinicalModule(initial_module);
        let tab_state = WorkspaceTabState::new(
            vec![
                initial_target.clone(),
                NavTarget::History,
                NavTarget::Settings,
            ],
            initial_target.clone(),
        );

        let needs_profile_fetch = matches!(
            session.read(cx).state(),
            SessionState::Authenticated { profile: None, .. }
        );

        let obs_batch = cx.observe(&batch_view, |_, _, cx| cx.notify());
        let obs_session = cx.observe(&session, |_, _, cx| cx.notify());
        let obs_updater = cx.observe(&updater, |_, _, cx| cx.notify());
        let obs_settings = cx.observe(&settings_view, |_, _, cx| cx.notify());
        let obs_guide = cx.observe(&guide_view, |_, _, cx| cx.notify());
        let obs_theme = cx.observe_global::<gpui_kit::component::Theme>(|this, cx| {
            let zoom = this.services.current_ui_zoom();
            this.settings_view.update(cx, |s, cx| s.sync_zoom(zoom, cx));
        });

        let sub_batch = cx.subscribe_in(
            &batch_view,
            window,
            |this, _, ev: &BatchWorkspaceEvent, window, cx| match ev {
                BatchWorkspaceEvent::RunCompleted => {
                    this.history_ctrl.update(cx, |h, cx| h.refresh(cx));
                }
                BatchWorkspaceEvent::OpenModuleGuide(module_id) => {
                    this.open_guide_tab(GuideTab::Module(module_id.clone()), window, cx);
                }
                BatchWorkspaceEvent::DiscardConfigAndNavigate(target) => {
                    this.force_navigate(target.clone(), window, cx);
                }
                BatchWorkspaceEvent::RequestSignIn => {
                    cx.emit(WorkspaceEvent::SignInRequested);
                }
                BatchWorkspaceEvent::RetryProfile => {
                    this.retry_profile(cx);
                }
            },
        );

        let sub_history = cx.subscribe_in(
            &history_view,
            window,
            |this, _, ev: &HistoryViewEvent, window, cx| match ev {
                HistoryViewEvent::LoadFailedRows {
                    module_id,
                    kind,
                    path,
                } => {
                    if this.is_pipeline_busy(cx) {
                        return;
                    }
                    let mode = batch_mode_from_history_kind(kind);
                    let target = NavTarget::ClinicalModule(module_id.clone());
                    this.select_nav_target(target.clone(), window, cx);
                    if this.nav_target == target {
                        let module_id = module_id.clone();
                        let path = path.clone();
                        this.batch_view.update(cx, |b, cx| {
                            b.load_workbook_for_mode(module_id, mode, path, window, cx);
                        });
                    }
                }
            },
        );

        let sub_guide = cx.subscribe(&guide_view, |_, _, ev: &GuideEvent, cx| match ev {
            GuideEvent::TabChanged => cx.notify(),
        });

        let sub_session = cx.subscribe(&session, |this, _, ev: &SessionEvent, cx| match ev {
            SessionEvent::ProfileRefreshed(outcome) => {
                match outcome {
                    ProfileOutcome::Loaded(_) => this.profile_error = None,
                    ProfileOutcome::Unavailable { reason } => {
                        this.profile_error = Some(reason.clone());
                    }
                }
                cx.notify();
            }
            SessionEvent::AuthFailed(err) => {
                this.profile_error = Some(err.to_string());
                cx.notify();
            }
            SessionEvent::SignedOut => {
                this.profile_error = None;
                cx.notify();
            }
            SessionEvent::ChallengeSent { .. } | SessionEvent::Authenticated { .. } => {}
        });

        let sub_updater = cx.subscribe_in(
            &updater,
            window,
            |this, _, ev: &UpdaterEvent, window, cx| {
                if let UpdaterEvent::DownloadCompleted(path) = ev {
                    this.handle_downloaded_update(path.clone(), window, cx);
                }
            },
        );

        let sub_settings = cx.subscribe_in(
            &settings_view,
            window,
            |this, _, ev: &SettingsEvent, window, cx| match ev {
                SettingsEvent::Applied {
                    lang_changed,
                    theme_changed,
                    zoom_changed,
                } => {
                    let ui_snapshot = this.services.ui_settings.lock().ok().map(|ui| ui.clone());
                    if let Some(ui) = ui_snapshot {
                        this.batch_view
                            .update(cx, |b, cx| b.apply_preferences_snapshot(&ui, window, cx));
                        if *lang_changed {
                            this.set_language_live(ui.language, window, cx);
                        }
                        if *theme_changed {
                            cx.emit(WorkspaceEvent::ThemeChanged(ui.theme));
                        }
                        if *zoom_changed {
                            this.services.set_ui_zoom(ui.ui_zoom, cx);
                        }
                    } else {
                        this.batch_view
                            .update(cx, |b, cx| b.refresh_facility_from_mapping(cx));
                    }
                    cx.notify();
                }
                SettingsEvent::TabChanged(_) => {
                    cx.notify();
                }
                SettingsEvent::OpenReportsRoot => {
                    this.open_reports_root(cx);
                }
                SettingsEvent::PurgeOldReports => {
                    this.purge_old_reports_prompt(window, cx);
                }
                SettingsEvent::ExportSupportBundle => {
                    this.open_support_bundle(window, cx);
                }
                SettingsEvent::OpenUserGuide => {
                    this.open_guide_tab(GuideTab::Core, window, cx);
                }
                SettingsEvent::OpenLegal(tab) => {
                    open_legal_dialog(this.lang, *tab, window, cx);
                }
                SettingsEvent::OpenSponsor => {
                    open_sponsor_dialog(this.lang, window, cx);
                }
                SettingsEvent::OpenAbout => {
                    open_about_dialog(this.lang, window, cx);
                }
                SettingsEvent::DiscardAndNavigate(target) => {
                    this.force_navigate(target.clone(), window, cx);
                }
            },
        );

        let mut view = Self {
            lang,
            services,
            focus_handle: cx.focus_handle(),
            nav_target: initial_target,
            tab_state,
            sidebar_collapsed: initial_ui.sidebar_collapsed,
            session,
            updater,
            history_ctrl,
            batch_view,
            history_view,
            settings_view,
            guide_view,
            profile_error: None,
            token_low_warned: false,
            token_expired_logged: false,
            shell_notice: None,
            _subs: vec![
                obs_batch,
                obs_session,
                obs_updater,
                obs_settings,
                obs_guide,
                obs_theme,
                sub_batch,
                sub_history,
                sub_session,
                sub_updater,
                sub_settings,
                sub_guide,
            ],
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
            view.updater.update(cx, |u, cx| {
                u.check_for_updates(hssk_platform::crate_version(), cx);
            });
        }
        view
    }

    pub fn is_busy(&self, cx: &App) -> bool {
        let dl_active = matches!(
            self.updater.read(cx).state(),
            UpdateBannerState::Downloading { .. }
        );
        self.batch_view.read(cx).is_busy(cx) || dl_active
    }

    fn is_pipeline_busy(&self, cx: &App) -> bool {
        self.batch_view.read(cx).is_busy(cx)
    }

    pub fn persist_run_controls(&self, cx: &App) {
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.sidebar_collapsed = self.sidebar_collapsed;
        }
        self.batch_view.read(cx).persist_run_controls(cx);
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            ui.sidebar_collapsed = self.sidebar_collapsed;
        }
        self.services.save_ui_settings();
        cx.notify();
    }

    /// Cancel all active workers when the user attempts to close the window mid-run.
    pub fn cancel_all_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.batch_view.update(cx, |b, cx| b.stop_active_job(cx));
        self.updater.update(cx, |u, _| u.cancel_all());
        let lang = self.lang;
        let msg = tr(lang, TextKey::MsgStillStopping).to_string();
        self.shell_notice = Some((ErrorBannerKind::Warning, msg.clone(), None));
        if !window.has_active_dialog(cx) {
            window.open_dialog(cx, move |dialog, _window, _cx| {
                dialog
                    .title(tr(lang, TextKey::DlgStillStopping))
                    .width(px(420.0)) // Dialog::width takes Pixels
                    .centered()
                    .child(
                        div()
                            .text_sm()
                            .line_height(relative(1.45))
                            .child(msg.clone()),
                    )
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

    fn set_language_live(
        &mut self,
        new_lang: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lang != new_lang {
            self.lang = new_lang;
            self.batch_view
                .update(cx, |b, cx| b.set_language(new_lang, window, cx));
            self.history_view
                .update(cx, |h, cx| h.set_language(new_lang, cx));
            self.settings_view
                .update(cx, |s, cx| s.set_language(new_lang, cx));
            self.guide_view
                .update(cx, |g, cx| g.set_language(new_lang, cx));
            cx.emit(WorkspaceEvent::LanguageChanged(new_lang));
            cx.notify();
        }
    }

    fn toggle_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.lang.toggled();
        self.set_language_live(next, window, cx);
    }

    fn cycle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = next_theme(self.services.current_theme());
        cx.emit(WorkspaceEvent::ThemeChanged(next));
        self.settings_view
            .update(cx, |s, cx| s.sync_from_settings(window, cx));
        cx.notify();
    }

    fn start_ttl_ticker(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_alive = this.update(cx, |view, cx| {
                    if let Some(token) = view.session.read(cx).token().cloned() {
                        let valid = token.is_valid(view.services.settings.token_exp_skew);
                        let rem = token.seconds_remaining();
                        if !valid {
                            if !view.token_expired_logged {
                                view.token_expired_logged = true;
                                let msg = tr(view.lang, TextKey::LogTokenExpired).to_string();
                                view.shell_notice = Some((ErrorBannerKind::Error, msg, None));
                            }
                        } else if let Some(s) = rem
                            && s < 300
                            && !view.token_low_warned
                        {
                            view.token_low_warned = true;
                            let msg = tr(view.lang, TextKey::LogTokenLow).to_string();
                            view.shell_notice = Some((ErrorBannerKind::Warning, msg, None));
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
        let Ok(base) = self.services.settings.output_dir() else {
            return;
        };
        let old = find_old_runs(&base, self.services.settings.output_retention_days, None);
        if old.is_empty() {
            return;
        }
        let removed = purge_runs(&old);
        if removed > 0 {
            let msg = match self.lang {
                Language::Vi => format!("Đã xoá {removed} thư mục báo cáo cũ khi khởi động."),
                Language::En => format!("Removed {removed} old report folder(s) on launch."),
            };
            self.shell_notice = Some((ErrorBannerKind::Info, msg, None));
        }
    }

    fn retry_profile(&mut self, cx: &mut Context<Self>) {
        self.batch_view
            .update(cx, |b, cx| b.refresh_facility_from_mapping(cx));
        self.session.update(cx, |s, cx| s.refresh_profile(cx));
    }

    fn handle_downloaded_update(
        &mut self,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.updater.update(cx, |u, cx| u.dismiss(cx));

        if cfg!(target_os = "windows") {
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
                    .width(px(440.0)) // Dialog::width takes Pixels
                    .centered()
                    .overlay_closable(false)
                    .child(
                        div()
                            .text_sm()
                            .line_height(relative(1.45))
                            .child(tr(lang, TextKey::UpdateInstallWinConfirm)),
                    )
                    .footer(
                        DialogFooter::new()
                            .child(
                                Button::new("win-upd-no")
                                    .secondary()
                                    .track_focus(&focus_no)
                                    .label(tr(lang, TextKey::BtnLater))
                                    .on_click(|_, window, cx| {
                                        window.close_dialog(cx);
                                    }),
                            )
                            .child(
                                Button::new("win-upd-yes")
                                    .primary()
                                    .label(tr(lang, TextKey::BtnInstallAndRestart))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let _ = open::that(&path_launch);
                                        cx.quit();
                                    }),
                            ),
                    )
            });
        } else if cfg!(target_os = "macos") {
            let _ = window;
            let _ = open::that(&path);
            self.shell_notice = Some((
                ErrorBannerKind::Success,
                tr(self.lang, TextKey::UpdateInstallMacHint).to_string(),
                None,
            ));
        } else {
            let _ = (window, path);
            self.shell_notice = Some((
                ErrorBannerKind::Info,
                tr(self.lang, TextKey::UpdateDownloaded).to_string(),
                Some(RELEASES_PAGE_URL.to_string()),
            ));
        }

        cx.notify();
    }

    fn open_reports_root(&mut self, cx: &mut Context<Self>) {
        match self.services.settings.output_dir() {
            Ok(dir) => {
                let _ = std::fs::create_dir_all(&dir);
                let _ = open::that(&dir);
            }
            Err(err) => {
                self.shell_notice = Some((ErrorBannerKind::Error, err.to_string(), None));
                cx.notify();
            }
        }
    }

    fn purge_old_reports_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(base) = self.services.settings.output_dir() else {
            return;
        };
        let days = self.services.settings.output_retention_days;
        let old = find_old_runs(&base, days, None);
        if old.is_empty() {
            let msg = match self.lang {
                Language::Vi => format!("Không có thư mục báo cáo nào cũ hơn {days} ngày."),
                Language::En => format!("No report folders are older than {days} days."),
            };
            self.shell_notice = Some((ErrorBannerKind::Info, msg, None));
            cx.notify();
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
                .width(px(440.0)) // Dialog::width takes Pixels
                .centered()
                .overlay_closable(false)
                .child(
                    div()
                        .text_sm()
                        .line_height(relative(1.45))
                        .child(prompt.clone()),
                )
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("purge-no")
                                .secondary()
                                .track_focus(&no_focus)
                                .label(tr(lang, TextKey::BtnCancel))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("purge-yes")
                                .danger()
                                .label(tr(lang, TextKey::BtnPurgeConfirm))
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
                                        view.shell_notice =
                                            Some((ErrorBannerKind::Info, msg, None));
                                        cx.notify();
                                    });
                                }),
                        ),
                )
        });
    }

    fn ui_snapshot_json(&self, cx: &App) -> Value {
        let ui = self
            .services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();
        let bv = self.batch_view.read(cx);
        let dry_run = bv.is_dry_run(cx);
        let module_id = bv.active_module_id(cx);
        let validated = bv.is_validated(cx);
        json!({
            "language": ui.language,
            "theme": ui.theme,
            "ui_zoom": ui.ui_zoom,
            "dry_run": dry_run,
            "validated": validated,
            "module_id": module_id,
            "check_updates": ui.check_updates,
            "auto_purge": ui.auto_purge,
            "delay": ui.delay,
            "limit": ui.limit,
            "mode": ui.mode,
            "sidebar_collapsed": self.sidebar_collapsed,
            "results_split_view": ui.results_split_view,
        })
    }

    fn open_support_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let snapshot = self.ui_snapshot_json(cx);
        open_support_dialog(
            self.lang,
            self.services.settings.clone(),
            snapshot,
            move |msg, _window, cx| {
                let _ = ws.update(cx, |view, cx| {
                    view.shell_notice = Some((ErrorBannerKind::Info, msg, None));
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    fn can_switch_to(&self, target: &NavTarget, cx: &App) -> bool {
        if let NavTarget::ClinicalModule(mid) = target
            && self.is_pipeline_busy(cx)
            && mid != &self.batch_view.read(cx).active_module_id(cx)
        {
            return false;
        }
        true
    }

    fn open_guide_tab(&mut self, tab: GuideTab, window: &mut Window, cx: &mut Context<Self>) {
        self.guide_view.update(cx, |g, cx| g.select_tab(tab, cx));
        self.select_nav_target(NavTarget::Guide, window, cx);
    }

    fn guard_unsaved_leave(&mut self, next_target: &NavTarget, cx: &mut Context<Self>) -> bool {
        if *next_target == self.nav_target {
            return false;
        }
        if self.nav_target == NavTarget::Settings && self.settings_view.read(cx).is_dirty(cx) {
            self.settings_view
                .update(cx, |s, cx| s.prompt_discard_for(next_target.clone(), cx));
            return true;
        }
        if matches!(self.nav_target, NavTarget::ClinicalModule(_))
            && self.batch_view.read(cx).is_config_dirty(cx)
        {
            self.batch_view.update(cx, |b, cx| {
                b.prompt_discard_config_for(next_target.clone(), cx)
            });
            return true;
        }
        false
    }

    fn select_nav_target(
        &mut self,
        target: NavTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_switch_to(&target, cx) {
            return;
        }
        if self.guard_unsaved_leave(&target, cx) {
            return;
        }
        self.force_navigate(target, window, cx);
    }

    fn force_navigate(&mut self, target: NavTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_switch_to(&target, cx) {
            return;
        }
        self.tab_state.open_or_activate(target.clone());
        self.activate_target(target, window, cx);
    }

    fn activate_target(&mut self, target: NavTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.nav_target = target.clone();
        match target {
            NavTarget::ClinicalModule(module_id) => {
                if self.batch_view.read(cx).active_module_id(cx) != module_id {
                    self.batch_view
                        .update(cx, |b, cx| b.set_module_id(module_id, window, cx));
                }
            }
            NavTarget::History => {
                self.history_view.update(cx, |h, cx| h.refresh(cx));
            }
            NavTarget::Settings => {
                self.settings_view
                    .update(cx, |s, cx| s.sync_from_settings(window, cx));
            }
            NavTarget::Guide => {}
        }
        cx.notify();
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tab_state.can_go_back() {
            return;
        }
        let peek = self.tab_state.history[self.tab_state.cursor - 1].clone();
        if !self.can_switch_to(&peek, cx) {
            return;
        }
        if self.guard_unsaved_leave(&peek, cx) {
            return;
        }
        if let Some(target) = self.tab_state.go_back() {
            self.activate_target(target, window, cx);
        }
    }

    fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tab_state.can_go_forward() {
            return;
        }
        let peek = self.tab_state.history[self.tab_state.cursor + 1].clone();
        if !self.can_switch_to(&peek, cx) {
            return;
        }
        if self.guard_unsaved_leave(&peek, cx) {
            return;
        }
        if let Some(target) = self.tab_state.go_forward() {
            self.activate_target(target, window, cx);
        }
    }

    fn close_tab(&mut self, target: NavTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab_state.open_tabs().len() <= 1 {
            return;
        }
        if target == self.nav_target {
            let tabs = self.tab_state.open_tabs();
            if let Some(idx) = tabs.iter().position(|t| t == &target) {
                let fallback_idx = if idx > 0 { idx - 1 } else { 1 };
                if let Some(neighbor) = tabs.get(fallback_idx).cloned()
                    && self.guard_unsaved_leave(&neighbor, cx)
                {
                    return;
                }
            }
        }
        if self.tab_state.close(&target) {
            let next = self.tab_state.active().clone();
            self.activate_target(next, window, cx);
        }
    }

    fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.tab_state.active().clone();
        self.close_tab(active, window, cx);
    }

    fn tab_meta(&self, target: &NavTarget, cx: &App) -> (String, IconName) {
        let lang = self.lang;
        match target {
            NavTarget::ClinicalModule(mid) => {
                let label = self
                    .services
                    .registry
                    .get(mid)
                    .map(|m| m.display_name(lang).to_string())
                    .unwrap_or_else(|| mid.clone());
                (label, IconName::Stethoscope)
            }
            NavTarget::History => (tr(lang, TextKey::NavHistory).to_string(), IconName::Clock),
            NavTarget::Settings => (
                format!(
                    "{} › {}",
                    tr(lang, TextKey::NavSettings),
                    self.settings_view.read(cx).active_tab_label()
                ),
                IconName::Settings,
            ),
            NavTarget::Guide => (
                format!(
                    "{} › {}",
                    tr(lang, TextKey::NavGuide),
                    self.guide_view.read(cx).active_tab_label()
                ),
                IconName::BookOpen,
            ),
        }
    }

    fn render_titlebar(&self, cx: &mut Context<Self>) -> TitlebarTabStrip {
        let lang = self.lang;
        let collapsed = self.sidebar_collapsed;
        let can_back = self.tab_state.can_go_back();
        let can_fwd = self.tab_state.can_go_forward();
        let open_tabs = self.tab_state.open_tabs();
        let closable = open_tabs.len() > 1;
        let pipeline_busy = self.is_pipeline_busy(cx);
        let active_module_id = self.batch_view.read(cx).active_module_id(cx);

        let ws_toggle = cx.entity().downgrade();
        let ws_back = cx.entity().downgrade();
        let ws_fwd = cx.entity().downgrade();

        let tabs: Vec<WorkspaceTabItem> = open_tabs
            .iter()
            .map(|target| {
                let (label, icon) = self.tab_meta(target, cx);
                let active = *target == self.nav_target;
                let ws_select = cx.entity().downgrade();
                let ws_close = cx.entity().downgrade();
                let target_select = target.clone();
                let target_close = target.clone();

                let item = WorkspaceTabItem::new(
                    ElementId::Name(nav_target_element_id(target)),
                    label,
                    icon,
                    active,
                    move |window, cx| {
                        let _ = ws_select.update(cx, |v, cx| {
                            v.select_nav_target(target_select.clone(), window, cx);
                        });
                    },
                )
                .closable(closable);

                if closable {
                    item.on_close(move |window, cx| {
                        let _ = ws_close.update(cx, |v, cx| {
                            v.close_tab(target_close.clone(), window, cx);
                        });
                    })
                } else {
                    item
                }
            })
            .collect();

        let modules_for_plus: Vec<(String, String)> = self
            .services
            .registry
            .list()
            .iter()
            .map(|m| (m.id().to_string(), m.display_name(lang).to_string()))
            .collect();
        let ws_plus = cx.entity().downgrade();

        let plus_btn = div()
            .id("titlebar-new-tab-wrap")
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                Button::new("titlebar-new-tab")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip(tr(lang, TextKey::TooltipNewTab))
                    .accessibility_label(tr(lang, TextKey::TooltipNewTab))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (mid, label) in &modules_for_plus {
                            let ws_m = ws_plus.clone();
                            let target = NavTarget::ClinicalModule(mid.clone());
                            let disabled = pipeline_busy && mid != &active_module_id;
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .icon(Icon::new(IconName::Stethoscope))
                                    .disabled(disabled)
                                    .on_click(move |_, window, cx| {
                                        let _ = ws_m.update(cx, |v, cx| {
                                            v.select_nav_target(target.clone(), window, cx);
                                        });
                                    }),
                            );
                        }
                        let ws_h = ws_plus.clone();
                        let ws_s = ws_plus.clone();
                        let ws_g = ws_plus.clone();
                        menu.separator()
                            .item(
                                PopupMenuItem::new(tr(lang, TextKey::NavHistory))
                                    .icon(Icon::new(IconName::Clock))
                                    .on_click(move |_, window, cx| {
                                        let _ = ws_h.update(cx, |v, cx| {
                                            v.select_nav_target(NavTarget::History, window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new(tr(lang, TextKey::NavSettings))
                                    .icon(Icon::new(IconName::Settings))
                                    .on_click(move |_, window, cx| {
                                        let _ = ws_s.update(cx, |v, cx| {
                                            v.select_nav_target(NavTarget::Settings, window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new(tr(lang, TextKey::MenuUserGuide))
                                    .icon(Icon::new(IconName::BookOpen))
                                    .on_click(move |_, window, cx| {
                                        let _ = ws_g.update(cx, |v, cx| {
                                            v.open_guide_tab(GuideTab::Core, window, cx);
                                        });
                                    }),
                            )
                    }),
            );

        TitlebarTabStrip::new()
            .sidebar_toggle(
                collapsed,
                tr(
                    lang,
                    if collapsed {
                        TextKey::TooltipExpandSidebar
                    } else {
                        TextKey::TooltipCollapseSidebar
                    },
                ),
                move |_, cx| {
                    let _ = ws_toggle.update(cx, |v, cx| v.toggle_sidebar(cx));
                },
            )
            .nav_history(
                can_back,
                can_fwd,
                tr(lang, TextKey::TooltipBack),
                tr(lang, TextKey::TooltipForward),
                move |window, cx| {
                    let _ = ws_back.update(cx, |v, cx| v.go_back(window, cx));
                },
                move |window, cx| {
                    let _ = ws_fwd.update(cx, |v, cx| v.go_forward(window, cx));
                },
            )
            .tabs(tabs)
            .plus_slot(plus_btn)
    }

    fn render_workspace_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let collapsed = self.sidebar_collapsed;
        let pipeline_busy = self.is_pipeline_busy(cx);
        let login_url = self.services.settings.login_url.clone();

        let sess = self.session.read(cx);
        let retrying = sess.is_busy();
        let session_snapshot = sess.state().to_workspace_session();

        let (is_auth, identity, monogram, profile_missing, status_summary) = match sess.state() {
            SessionState::Authenticated { token, profile } => {
                let rem = token.seconds_remaining();
                let state_label = match rem {
                    Some(s) if s <= 0 => tr(lang, TextKey::SessionExpired),
                    Some(s) if s <= 300 => tr(lang, TextKey::SessionExpiring),
                    _ => tr(lang, TextKey::SessionOnline),
                };
                let ttl_text = format_ttl(lang, rem);
                let identity = profile
                    .as_ref()
                    .map(ProfileData::identity_label)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Token {}", mask(&token.token)));
                let mono = monogram_from_label(&identity);
                let summary = format!("{state_label} · {ttl_text}");
                (true, identity, Some(mono), profile.is_none(), summary)
            }
            SessionState::Offline => (
                false,
                tr(lang, TextKey::SessionOffline).to_string(),
                None,
                false,
                tr(lang, TextKey::SessionOffline).to_string(),
            ),
        };

        let primary = theme.primary;
        let primary_tint = surface_tint(primary, is_dark);
        let fg = theme.foreground;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;

        let avatar = div()
            .flex()
            .items_center()
            .justify_center()
            .size(rems(1.125))
            .rounded(theme.radius_tokens().sm)
            .flex_shrink_0()
            .bg(if is_auth { primary_tint } else { muted })
            .text_color(if is_auth { primary } else { muted_fg })
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .child(match monogram {
                Some(ref m) => div().child(m.clone()).into_any_element(),
                None => Icon::new(IconName::User)
                    .with_size(Size::XSmall)
                    .into_any_element(),
            });

        let ws_acct = cx.entity().downgrade();
        let identity_for_menu = identity.clone();
        let identity_for_tip = identity.clone();
        let login_url_menu = login_url.clone();

        let acct_button = Button::new("sidebar-account-switcher")
            .ghost()
            .compact()
            .xsmall()
            .when(!collapsed, |b| b.dropdown_caret(true))
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .child(avatar)
                    .when(!collapsed, |row| {
                        row.child(
                            div()
                                .max_w(rems(9.5))
                                .truncate()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(identity),
                        )
                    }),
            )
            .dropdown_menu(move |mut menu, _, _| {
                if is_auth {
                    menu = menu
                        .item(PopupMenuItem::new(identity_for_menu.clone()).disabled(true))
                        .item(PopupMenuItem::new(status_summary.clone()).disabled(true))
                        .separator();
                    if profile_missing {
                        let ws_retry = ws_acct.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr(lang, TextKey::RetryProfileCta))
                                .icon(Icon::new(IconName::RefreshCw))
                                .disabled(retrying)
                                .on_click(move |_, _, cx| {
                                    let _ = ws_retry.update(cx, |v, cx| v.retry_profile(cx));
                                }),
                        );
                    }
                    let portal_url = login_url_menu.clone();
                    let ws_switch = ws_acct.clone();
                    let snap_switch = session_snapshot.clone();
                    let ws_signout = ws_acct.clone();
                    menu.item(
                        PopupMenuItem::new(tr(lang, TextKey::AboutOpenPortal))
                            .icon(Icon::new(IconName::ExternalLink))
                            .on_click(move |_, _, _| {
                                let _ = open::that(&portal_url);
                            }),
                    )
                    .item(
                        PopupMenuItem::new(tr(lang, TextKey::SwitchAccountCta))
                            .icon(Icon::new(IconName::User))
                            .disabled(pipeline_busy)
                            .on_click(move |_, _, cx| {
                                let _ = ws_switch.update(cx, |_, cx| {
                                    cx.emit(WorkspaceEvent::SwitchAccountRequested(
                                        snap_switch.clone(),
                                    ));
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr(lang, TextKey::SignOutCta))
                            .icon(Icon::new(IconName::ArrowLeft))
                            .disabled(pipeline_busy)
                            .on_click(move |_, _, cx| {
                                let _ = ws_signout.update(cx, |v, cx| {
                                    v.session.update(cx, |s, cx| s.sign_out(cx));
                                    cx.emit(WorkspaceEvent::SignOutRequested);
                                });
                            }),
                    )
                } else {
                    let ws_signin = ws_acct.clone();
                    let portal_url = login_url_menu.clone();
                    menu.item(PopupMenuItem::new(status_summary.clone()).disabled(true))
                        .separator()
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::SignInHeaderCta))
                                .icon(Icon::new(IconName::User))
                                .disabled(pipeline_busy)
                                .on_click(move |_, _, cx| {
                                    let _ = ws_signin.update(cx, |_, cx| {
                                        cx.emit(WorkspaceEvent::SignInRequested);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::AboutOpenPortal))
                                .icon(Icon::new(IconName::ExternalLink))
                                .on_click(move |_, _, _| {
                                    let _ = open::that(&portal_url);
                                }),
                        )
                }
            });

        let acct_wrapped = div()
            .id("sidebar-account-switcher-wrap")
            .min_w_0()
            .when(collapsed, |el| {
                el.tooltip(move |window, cx| {
                    Tooltip::new(identity_for_tip.clone()).build(window, cx)
                })
            })
            .child(acct_button);

        h_flex()
            .w_full()
            .items_center()
            .when(collapsed, |el| el.justify_center())
            .when(!collapsed, |el| el.justify_between().gap_1().px_0p5())
            .child(acct_wrapped)
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let dry_run = self.batch_view.read(cx).is_dry_run(cx);
        let pipeline_busy = self.is_pipeline_busy(cx);
        let current_theme = self.services.current_theme();
        let login_url = self.services.settings.login_url.clone();

        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let danger = theme.danger;
        let radius_full = theme.radius_full();

        let sess = self.session.read(cx);
        let session_el = match sess.state() {
            SessionState::Authenticated { token, .. } => {
                let rem = token.seconds_remaining();
                let (tone, state_label) = match rem {
                    Some(s) if s <= 0 => (SemanticTone::Danger, tr(lang, TextKey::SessionExpired)),
                    Some(s) if s <= 300 => {
                        (SemanticTone::Warning, tr(lang, TextKey::SessionExpiring))
                    }
                    _ => (SemanticTone::Success, tr(lang, TextKey::SessionOnline)),
                };
                let dot_color = tone_color(theme, tone);
                let ttl_text = format_ttl(lang, rem);
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(div().size_1p5().rounded(radius_full).bg(dot_color))
                    .child(div().text_color(fg).child(state_label))
                    .child(div().text_color(muted_fg).child(format!("· {ttl_text}")))
                    .into_any_element()
            }
            SessionState::Offline => h_flex()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .size_1p5()
                        .rounded(radius_full)
                        .bg(muted_fg.alpha(0.6)),
                )
                .child(
                    div()
                        .text_color(muted_fg)
                        .child(tr(lang, TextKey::SessionOffline)),
                )
                .child(
                    Button::new("ws-status-signin")
                        .ghost()
                        .compact()
                        .xsmall()
                        .disabled(pipeline_busy)
                        .label(tr(lang, TextKey::SignInHeaderCta))
                        .on_click(cx.listener(|_this, _, _window, cx| {
                            cx.emit(WorkspaceEvent::SignInRequested);
                        })),
                )
                .into_any_element(),
        };

        let safety_el = div()
            .font_weight(if dry_run {
                FontWeight::MEDIUM
            } else {
                FontWeight::SEMIBOLD
            })
            .text_color(if dry_run { primary } else { danger })
            .child(if dry_run {
                tr(lang, TextKey::DryRunSafetyPill).to_string()
            } else {
                format!("⚠ {}", tr(lang, TextKey::LiveModeSafetyPill))
            });

        StatusBar::new()
            .h_7()
            .flex_shrink_0()
            .px_3()
            .left(session_el)
            .left(Separator::vertical().h_3p5().w_px())
            .left(safety_el)
            .left(Separator::vertical().h_3p5().w_px())
            .left(
                Button::new("ws-status-sponsor")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(IconName::Heart)
                    .label(tr(lang, TextKey::FooterSponsor))
                    .on_click(cx.listener(|this, _, window, cx| {
                        open_sponsor_dialog(this.lang, window, cx);
                    })),
            )
            .right(
                Button::new("ws-status-theme")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(theme_icon(current_theme))
                    .label(theme_label(lang, current_theme))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cycle_theme(window, cx);
                    })),
            )
            .right(
                Button::new("ws-status-lang")
                    .ghost()
                    .compact()
                    .xsmall()
                    .label(tr(lang, TextKey::LangSwitchLabel))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_language(window, cx);
                    })),
            )
            .right(Separator::vertical().h_3p5().w_px())
            .right(
                Link::new("ws-status-portal")
                    .href(login_url)
                    .text_xs()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1()
                            .child(Icon::new(IconName::ExternalLink).with_size(Size::XSmall))
                            .child("hososuckhoe.com.vn"),
                    ),
            )
    }

    fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let state = self.updater.read(cx).state().clone();

        match state {
            UpdateBannerState::Hidden => None,
            UpdateBannerState::AvailableLink { version, html_url } => {
                let text = match lang {
                    Language::Vi => format!("Đã có phiên bản mới: {version}"),
                    Language::En => format!("A new version is available: {version}"),
                };
                let url = html_url.clone();
                let updater = self.updater.downgrade();
                Some(
                    ErrorBanner::new(ErrorBannerKind::Info, text)
                        .action(BannerAction {
                            id: ElementId::Name("upd-open-link".into()),
                            label: tr(lang, TextKey::UpdateLink).into(),
                            icon: Some(IconName::ExternalLink),
                            on_click: Rc::new(move |_, _| {
                                let _ = open::that(&url);
                            }),
                        })
                        .on_dismiss("upd-dismiss-link", move |_, cx| {
                            let _ = updater.update(cx, |u, cx| u.dismiss(cx));
                        })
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
                let updater_dl = self.updater.downgrade();
                let updater_dismiss = self.updater.downgrade();
                Some(
                    ErrorBanner::new(ErrorBannerKind::Info, text)
                        .action(BannerAction {
                            id: ElementId::Name("upd-download-install".into()),
                            label: tr(lang, TextKey::UpdateDownloadInstall).into(),
                            icon: Some(IconName::Download),
                            on_click: Rc::new(move |_, cx| {
                                let _ = updater_dl.update(cx, |u, cx| {
                                    u.start_download(
                                        ver_clone.clone(),
                                        asset_clone.clone(),
                                        url_clone.clone(),
                                        cx,
                                    );
                                });
                            }),
                        })
                        .on_dismiss("upd-dismiss-dl", move |_, cx| {
                            let _ = updater_dismiss.update(cx, |u, cx| u.dismiss(cx));
                        })
                        .into_any_element(),
                )
            }
            UpdateBannerState::Downloading { version, pct } => {
                let text = match lang {
                    Language::Vi => format!("Đang tải bản cập nhật {version}… {pct}%"),
                    Language::En => format!("Downloading update {version}… {pct}%"),
                };
                let pct_f = pct as f32;
                let updater = self.updater.downgrade();
                Some(
                    h_flex()
                        .items_center()
                        .gap_2p5()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius_tokens().lg)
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
                                .on_click(move |_, _, cx| {
                                    let _ = updater.update(cx, |u, cx| u.cancel_download(cx));
                                }),
                        )
                        .into_any_element(),
                )
            }
            UpdateBannerState::Downloaded { .. } => None,
            UpdateBannerState::Failed {
                verify_error,
                html_url,
            } => {
                let text = tr(
                    lang,
                    if verify_error {
                        TextKey::UpdateVerifyFailed
                    } else {
                        TextKey::UpdateDownloadFailed
                    },
                )
                .to_string();
                let url = if html_url.is_empty() {
                    RELEASES_PAGE_URL.to_string()
                } else {
                    html_url
                };
                let updater = self.updater.downgrade();
                Some(
                    ErrorBanner::new(ErrorBannerKind::Warning, text)
                        .action(BannerAction {
                            id: ElementId::Name("upd-open-browser".into()),
                            label: tr(lang, TextKey::UpdateOpenInBrowser).into(),
                            icon: Some(IconName::ExternalLink),
                            on_click: Rc::new(move |_, _| {
                                let _ = open::that(&url);
                            }),
                        })
                        .on_dismiss("upd-dismiss-failed", move |_, cx| {
                            let _ = updater.update(cx, |u, cx| u.dismiss(cx));
                        })
                        .into_any_element(),
                )
            }
        }
    }
}

impl Render for WorkspaceShellView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let titlebar = self.render_titlebar(cx);
        let workspace_switcher = self.render_workspace_switcher(cx);
        let update_banner = self.render_update_banner(cx);
        let status_bar = self.render_status_bar(cx);

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let pipeline_busy = self.is_pipeline_busy(cx);
        let drag_border_color = theme.info;
        let drag_bg_tint = surface_tint(theme.info, is_dark);

        let profile_missing_banner = match (self.session.read(cx).state(), &self.profile_error) {
            (SessionState::Authenticated { profile: None, .. }, Some(err)) => {
                let ws_retry = cx.entity().downgrade();
                Some(
                    ErrorBanner::new(
                        ErrorBannerKind::Warning,
                        format!("{}: {err}", tr(lang, TextKey::ProfileUnavailableBadge)),
                    )
                    .action(BannerAction {
                        id: ElementId::Name("ws-banner-retry-profile".into()),
                        label: tr(lang, TextKey::RetryProfileCta).into(),
                        icon: Some(IconName::RefreshCw),
                        on_click: Rc::new(move |_, cx| {
                            let _ = ws_retry.update(cx, |v, cx| v.retry_profile(cx));
                        }),
                    }),
                )
            }
            _ => None,
        };

        let notice_el = self.shell_notice.clone().map(|(kind, text, link_url)| {
            let ws = cx.entity().downgrade();
            let mut banner =
                ErrorBanner::new(kind, text).on_dismiss("ws-notice-dismiss", move |_, cx| {
                    let _ = ws.update(cx, |v, cx| {
                        v.shell_notice = None;
                        cx.notify();
                    });
                });
            if let Some(url) = link_url {
                banner = banner.action(BannerAction {
                    id: ElementId::Name("ws-notice-open-link".into()),
                    label: tr(lang, TextKey::UpdateOpenInBrowser).into(),
                    icon: Some(IconName::ExternalLink),
                    on_click: Rc::new(move |_, _| {
                        let _ = open::that(&url);
                    }),
                });
            }
            banner
        });

        let has_banners =
            notice_el.is_some() || update_banner.is_some() || profile_missing_banner.is_some();

        let ws_nav = cx.entity().downgrade();
        let mut nav_sections = build_workspace_nav_sections(
            &self.services.registry,
            lang,
            &self.nav_target,
            pipeline_busy,
            Rc::new(move |target, window, cx| {
                let _ = ws_nav.update(cx, |v, cx| {
                    v.select_nav_target(target, window, cx);
                });
            }),
        );
        let ws_help = cx.entity().downgrade();
        nav_sections.push(build_help_nav_section(
            lang,
            &self.nav_target,
            Rc::new(move |action, window, cx| {
                let _ = ws_help.update(cx, |v, cx| match action {
                    NavHelpAction::UserGuide => v.open_guide_tab(GuideTab::Core, window, cx),
                    NavHelpAction::SupportBundle => v.open_support_bundle(window, cx),
                    NavHelpAction::Legal => open_legal_dialog(v.lang, 0, window, cx),
                    NavHelpAction::About => open_about_dialog(v.lang, window, cx),
                });
            }),
        ));

        let nav_rail = NavRail::new(nav_sections)
            .collapsed(self.sidebar_collapsed)
            .header(workspace_switcher);

        let active_content = match &self.nav_target {
            NavTarget::ClinicalModule(_) => self.batch_view.clone().into_any_element(),
            NavTarget::History => self.history_view.clone().into_any_element(),
            NavTarget::Settings => self.settings_view.clone().into_any_element(),
            NavTarget::Guide => self.guide_view.clone().into_any_element(),
        };

        v_flex()
            .id("hssk-workspace-root")
            .key_context("HsskWorkspace")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                if this.is_busy(cx) {
                    this.cancel_all_for_close(window, cx);
                    cx.stop_propagation();
                } else {
                    this.persist_run_controls(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                this.toggle_sidebar(cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close_active_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ChooseExcel, _window, cx| {
                if matches!(this.nav_target, NavTarget::ClinicalModule(_)) {
                    this.batch_view.update(cx, |b, cx| b.choose_excel(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.select_nav_target(NavTarget::Settings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ValidateFile, _window, cx| {
                if matches!(this.nav_target, NavTarget::ClinicalModule(_)) {
                    this.batch_view.update(cx, |b, cx| b.start_validate(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &StartRun, window, cx| {
                if matches!(this.nav_target, NavTarget::ClinicalModule(_)) {
                    this.batch_view
                        .update(cx, |b, cx| b.request_start_run(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &StopRun, _window, cx| {
                this.batch_view.update(cx, |b, cx| b.stop_active_job(cx));
            }))
            .on_action(cx.listener(|this, _: &CopySelection, _window, cx| {
                this.batch_view.update(cx, |b, cx| b.copy_selected_row(cx));
            }))
            .on_action(cx.listener(|this, _: &OpenReportsRoot, _window, cx| {
                this.open_reports_root(cx);
            }))
            .on_action(cx.listener(|this, _: &PurgeOldReports, window, cx| {
                this.purge_old_reports_prompt(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenUserGuide, window, cx| {
                this.open_guide_tab(GuideTab::Core, window, cx);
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
            .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
                style
                    .border_2()
                    .border_dashed()
                    .border_color(drag_border_color)
                    .bg(drag_bg_tint)
            })
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                this.batch_view
                    .update(cx, |b, cx| b.handle_dropped_paths(paths, cx));
            }))
            // Zone 1: 38px Linear Titlebar Tab Strip
            .child(titlebar)
            // Zone 2 + Zone 3: Sidebar + Inset Rounded Main Sheet
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_stretch()
                    .child(nav_rail)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .mr_2()
                            .mb_0p5()
                            .rounded(theme.radius_tokens().lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.popover)
                            .overflow_hidden()
                            .when(has_banners, |sheet| {
                                sheet.child(
                                    v_flex()
                                        .px_3p5()
                                        .pt_2p5()
                                        .pb_2()
                                        .gap_1p5()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .when_some(notice_el, |this, el| this.child(el))
                                        .when_some(update_banner, |this, el| this.child(el))
                                        .when_some(profile_missing_banner, |this, el| {
                                            this.child(el)
                                        }),
                                )
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(active_content),
                            ),
                    ),
            )
            // Zone 4: 28px Bottom Status Bar
            .child(status_bar)
    }
}

#[cfg(test)]
mod tests {
    use hssk_app::BatchMode;

    use super::{
        NavTarget, batch_mode_from_history_kind, monogram_from_label, nav_target_element_id,
    };

    #[test]
    fn batch_mode_from_history_kind_maps_update_delete_and_defaults_to_create() {
        assert_eq!(batch_mode_from_history_kind("update"), BatchMode::Update);
        assert_eq!(batch_mode_from_history_kind("UPDATE"), BatchMode::Update);
        assert_eq!(batch_mode_from_history_kind("delete"), BatchMode::Delete);
        assert_eq!(batch_mode_from_history_kind("Delete"), BatchMode::Delete);
        assert_eq!(batch_mode_from_history_kind("create"), BatchMode::Create);
        assert_eq!(batch_mode_from_history_kind("unknown"), BatchMode::Create);
    }

    #[test]
    fn monogram_extracts_uppercase_initials_with_vietnamese_diacritics() {
        assert_eq!(monogram_from_label("Trạm Y tế Liên Bảo"), "TY");
        assert_eq!(monogram_from_label("CSYT 20045"), "C2");
        assert_eq!(monogram_from_label("   "), "HS");
    }

    #[test]
    fn nav_target_element_id_is_deterministic_per_target() {
        assert_eq!(
            nav_target_element_id(&NavTarget::ClinicalModule("medical-history".into())).as_ref(),
            "ws-tab-mod-medical-history"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::History).as_ref(),
            "ws-tab-history"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::Settings).as_ref(),
            "ws-tab-settings"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::Guide).as_ref(),
            "ws-tab-guide"
        );
    }
}
