use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, EventEmitter, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div, px,
};
use hssk_platform::auth::{ProfileData, ProfileOutcome, mask};
use hssk_platform::events::Language;
use hssk_platform::maintenance::{find_old_runs, purge_runs};
use hssk_platform::updater::RELEASES_PAGE_URL;
use serde_json::{Value, json};

use crate::app::actions::{
    ChooseExcel, CopySelection, ExportSupportBundle, OpenAbout, OpenPreferences, OpenPrivacy,
    OpenReportsRoot, OpenSecurity, OpenSponsor, OpenTerms, OpenUserGuide, PurgeOldReports, QuitApp,
    StartRun, StopRun, ValidateFile,
};
use crate::app::root::{AppServices, NavTarget, WorkspaceSession};
use crate::app::theme::{SemanticTone, surface_tint, tone_color};
use crate::components::{
    BannerAction, ErrorBanner, ErrorBannerKind, NavRail, SafetyStep, SafetyStepper,
    build_workspace_nav_sections,
};
use crate::controllers::{
    HistoryController, SessionController, SessionEvent, SessionState, UpdateBannerState,
    UpdaterController, UpdaterEvent,
};
use crate::dialogs::{
    about::open_about_dialog, guide::open_guide_dialog, legal::open_legal_dialog,
    preferences::open_preferences_dialog, sponsor::open_sponsor_dialog,
    support::open_support_dialog,
};
use crate::i18n::{TextKey, format_ttl, tr};
use crate::views::batch_workspace::{BatchWorkspaceEvent, BatchWorkspaceView, elide_middle};
use crate::views::history_view::HistoryView;

#[derive(Debug, Clone)]
pub enum WorkspaceEvent {
    SwitchAccountRequested(WorkspaceSession),
    SignOutRequested,
    SignInRequested,
    LanguageChanged(Language),
}

pub struct WorkspaceShellView {
    lang: Language,
    services: AppServices,
    focus_handle: FocusHandle,
    nav_target: NavTarget,

    session: Entity<SessionController>,
    updater: Entity<UpdaterController>,
    history_ctrl: Entity<HistoryController>,
    batch_view: Entity<BatchWorkspaceView>,
    history_view: Entity<HistoryView>,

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
        let needs_profile_fetch = matches!(
            session.read(cx).state(),
            SessionState::Authenticated { profile: None, .. }
        );

        // Observe batch_view for live header safety pill & SafetyStepper updates.
        let obs_batch = cx.observe(&batch_view, |_, _, cx| cx.notify());
        let obs_session = cx.observe(&session, |_, _, cx| cx.notify());
        let obs_updater = cx.observe(&updater, |_, _, cx| cx.notify());

        let sub_batch = cx.subscribe(&batch_view, |this, _, ev: &BatchWorkspaceEvent, cx| {
            if matches!(ev, BatchWorkspaceEvent::RunCompleted) {
                this.history_ctrl.update(cx, |h, cx| h.refresh(cx));
            }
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

        let mut view = Self {
            lang,
            services,
            focus_handle: cx.focus_handle(),
            nav_target: NavTarget::ClinicalModule(initial_module),
            session,
            updater,
            history_ctrl,
            batch_view,
            history_view,
            profile_error: None,
            token_low_warned: false,
            token_expired_logged: false,
            shell_notice: None,
            _subs: vec![
                obs_batch,
                obs_session,
                obs_updater,
                sub_batch,
                sub_session,
                sub_updater,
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
        self.batch_view.read(cx).persist_run_controls(cx);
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
            cx.emit(WorkspaceEvent::LanguageChanged(new_lang));
            cx.notify();
        }
    }

    fn toggle_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.lang.toggled();
        self.set_language_live(next, window, cx);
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
                                        view.shell_notice =
                                            Some((ErrorBannerKind::Info, msg, None));
                                        cx.notify();
                                    });
                                }),
                        ),
                )
        });
    }

    fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ws = cx.entity().downgrade();
        let active_module = self.batch_view.read(cx).active_module_id(cx);
        open_preferences_dialog(
            self.services.settings.clone(),
            self.services.ui_settings.clone(),
            active_module,
            move |lang_changed, window, cx| {
                let _ = ws.update(cx, |view, cx| {
                    let ui_snapshot = view.services.ui_settings.lock().ok().map(|ui| ui.clone());
                    if let Some(ui) = ui_snapshot {
                        view.batch_view
                            .update(cx, |b, cx| b.apply_preferences_snapshot(&ui, window, cx));
                        if lang_changed {
                            view.set_language_live(ui.language, window, cx);
                        }
                    } else {
                        view.batch_view
                            .update(cx, |b, cx| b.refresh_facility_from_mapping(cx));
                    }
                    cx.notify();
                });
            },
            window,
            cx,
        );
    }

    fn ui_snapshot_json(&self, cx: &App) -> Value {
        let ui = self
            .services
            .ui_settings
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();
        let dry_run = self.batch_view.read(cx).is_dry_run(cx);
        let module_id = self.batch_view.read(cx).active_module_id(cx);
        json!({
            "language": ui.language,
            "dry_run": dry_run,
            "module_id": module_id,
            "check_updates": ui.check_updates,
            "auto_purge": ui.auto_purge,
            "delay": ui.delay,
            "limit": ui.limit,
            "mode": ui.mode,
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

    fn select_nav_target(
        &mut self,
        target: NavTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            NavTarget::ClinicalModule(module_id) => {
                if self.is_pipeline_busy(cx) {
                    return;
                }
                self.nav_target = NavTarget::ClinicalModule(module_id.clone());
                self.batch_view
                    .update(cx, |b, cx| b.set_module_id(module_id, cx));
                cx.notify();
            }
            NavTarget::History => {
                self.nav_target = NavTarget::History;
                self.history_view.update(cx, |h, cx| h.refresh(cx));
                cx.notify();
            }
            NavTarget::Settings => {
                self.open_preferences(window, cx);
            }
        }
    }

    fn render_safety_stepper(&self, cx: &App) -> SafetyStepper {
        let lang = self.lang;
        let sess = self.session.read(cx);
        let logged_in = sess
            .token()
            .is_some_and(|t| t.is_valid(self.services.settings.token_exp_skew));
        let bv = self.batch_view.read(cx);
        let file_chosen = bv.has_file(cx);
        let validated = bv.is_validated(cx);
        let dry_run = bv.is_dry_run(cx);

        SafetyStepper::new(vec![
            SafetyStep::new(tr(lang, TextKey::StepperLogin), logged_in, false),
            SafetyStep::new(tr(lang, TextKey::StepperFile), file_chosen, false),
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
        ])
    }

    fn render_session_cluster(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let sess = self.session.read(cx);
        let pipeline_busy = self.is_pipeline_busy(cx);
        let retrying = sess.is_busy();

        match sess.state() {
            SessionState::Authenticated { token, profile } => {
                let rem = token.seconds_remaining();
                let (tone, state_label) = match rem {
                    Some(s) if s <= 0 => (SemanticTone::Danger, tr(lang, TextKey::SessionExpired)),
                    Some(s) if s <= 300 => {
                        (SemanticTone::Warning, tr(lang, TextKey::SessionExpiring))
                    }
                    _ => (SemanticTone::Success, tr(lang, TextKey::SessionOnline)),
                };
                let color = tone_color(theme, tone);
                let identity = profile
                    .as_ref()
                    .map(ProfileData::identity_label)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("Token {}", mask(&token.token)));
                let ttl_text = format_ttl(lang, rem);
                let session_snapshot = sess.state().to_workspace_session();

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
                            .border_color(color.alpha(0.35))
                            .bg(surface_tint(color, is_dark))
                            .child(div().size(px(7.0)).rounded(px(999.0)).bg(color))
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
                                    .text_color(color)
                                    .child(format!("· {state_label} ({ttl_text})")),
                            ),
                    )
                    .when(profile.is_none(), |this| {
                        this.child(
                            Button::new("ws-retry-profile")
                                .secondary()
                                .compact()
                                .loading(retrying)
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
                            .disabled(pipeline_busy)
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
                            .disabled(pipeline_busy)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.session.update(cx, |s, cx| s.sign_out(cx));
                                cx.emit(WorkspaceEvent::SignOutRequested);
                            })),
                    )
            }
            SessionState::Offline => h_flex()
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
                        .disabled(pipeline_busy)
                        .on_click(cx.listener(|_this, _, _window, cx| {
                            cx.emit(WorkspaceEvent::SignInRequested);
                        })),
                ),
        }
    }

    fn render_in_window_menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let bv = self.batch_view.downgrade();
        let recent_files: Vec<String> = self
            .services
            .ui_settings
            .lock()
            .map(|u| u.recent_files.clone())
            .unwrap_or_default();
        let busy = self.is_pipeline_busy(cx);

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
                        let bv_rec = bv.clone();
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
                                    let bv_click = bv_rec.clone();
                                    sub = sub.item(
                                        PopupMenuItem::new(label).disabled(busy).on_click(
                                            move |_, _, cx| {
                                                let p = std::path::PathBuf::from(&p_owned);
                                                if p.exists() {
                                                    let _ = bv_click.update(cx, |v, cx| {
                                                        v.set_excel_path(p, cx);
                                                    });
                                                }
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
                            id: gpui_kit::ElementId::Name("upd-open-link".into()),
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
                            id: gpui_kit::ElementId::Name("upd-download-install".into()),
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
                            id: gpui_kit::ElementId::Name("upd-open-browser".into()),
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
        let session_cluster = self.render_session_cluster(cx);
        let menu_bar = self.render_in_window_menu_bar(cx);
        let update_banner = self.render_update_banner(cx);

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;
        let login_url = self.services.settings.login_url.clone();
        let dry_run = self.batch_view.read(cx).is_dry_run(cx);
        let pipeline_busy = self.is_pipeline_busy(cx);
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
                                    .text_color(if dry_run { theme.warning } else { theme.danger })
                                    .child(if dry_run {
                                        tr(lang, TextKey::DryRunSafetyPill)
                                    } else {
                                        tr(lang, TextKey::LiveModeSafetyPill)
                                    }),
                            ),
                    ),
            )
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

        let profile_missing_alert = match (self.session.read(cx).state(), &self.profile_error) {
            (SessionState::Authenticated { profile: None, .. }, Some(err)) => Some(format!(
                "{}: {err}",
                tr(lang, TextKey::ProfileUnavailableBadge)
            )),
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
                    id: gpui_kit::ElementId::Name("ws-notice-open-link".into()),
                    label: tr(lang, TextKey::UpdateOpenInBrowser).into(),
                    icon: Some(IconName::ExternalLink),
                    on_click: Rc::new(move |_, _| {
                        let _ = open::that(&url);
                    }),
                });
            }
            banner
        });

        let ws_nav = cx.entity().downgrade();
        let nav_sections = build_workspace_nav_sections(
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
        let nav_rail = NavRail::new(nav_sections).width(px(228.0)).footer(
            Button::new("ws-footer-sponsor")
                .ghost()
                .compact()
                .xsmall()
                .w_full()
                .icon(IconName::Heart)
                .label(tr(lang, TextKey::FooterSponsor))
                .on_click(cx.listener(|this, _, window, cx| {
                    open_sponsor_dialog(this.lang, window, cx);
                })),
        );

        let active_content = match &self.nav_target {
            NavTarget::History => self.history_view.clone().into_any_element(),
            NavTarget::ClinicalModule(_) | NavTarget::Settings => {
                self.batch_view.clone().into_any_element()
            }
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
            .on_action(cx.listener(|this, _: &ChooseExcel, _window, cx| {
                if matches!(this.nav_target, NavTarget::ClinicalModule(_)) {
                    this.batch_view.update(cx, |b, cx| b.choose_excel(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.open_preferences(window, cx);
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
            .child(header)
            .child(menu_bar)
            .child(
                h_flex().flex_1().min_h_0().child(nav_rail).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .px(px(16.0))
                        .py(px(12.0))
                        .gap(px(10.0))
                        .when_some(notice_el, |this, el| this.child(el))
                        .when_some(update_banner, |this, el| this.child(el))
                        .when_some(profile_missing_alert, |this, msg| {
                            this.child(ErrorBanner::new(ErrorBannerKind::Warning, msg))
                        })
                        .child(active_content),
                ),
            )
    }
}
