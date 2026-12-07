//! Self-contained HSSK (`hososuckhoe.com.vn`) GUI tool plugin for `nexa-gui`.

pub mod account_switcher;
pub mod batch_workspace;
pub mod confirm_production;
pub mod controllers;
pub mod login_dialog;
pub mod login_view;
pub mod module_config_panel;
mod pending_review_dialog;
pub mod results_panel;

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::link::Link;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, ExternalPaths, FontWeight,
    IntoElement, ParentElement as _, Styled as _, Subscription, Task, Window, div,
};
use nexa_platform::errors::AuthError;
use nexa_platform::events::Language;
use nexa_platform::ui_settings::UiSettings;
use nexa_sdk::{ToolCategory, ToolIcon};
use nexa_tool_hssk::{BatchMode, DEFAULT_MODULE_ID, HSSK_TOOL_ID, ModuleRegistry, ProfileOutcome};
use serde_json::{Value, json};

use crate::i18n::{TextKey, format_ttl, tr};
use crate::shared::components::{BannerAction, ErrorBanner, ErrorBannerKind};
use crate::shared::theme::{SemanticTone, tone_color};
use crate::shell::root::AppServices;
use crate::tools::hssk::batch_workspace::{BatchWorkspaceEvent, BatchWorkspaceView};
use crate::tools::hssk::controllers::{HsskSessionController, SessionEvent, SessionState};
use crate::tools::hssk::login_dialog::open_hssk_login_dialog;
use crate::tools::hssk::login_view::HsskLoginMode;
use crate::tools::{
    GuiToolInstance, GuiToolPlugin, HistoryArtifactRequest, NavTarget, ShellEventSink, ToolCommand,
    ToolNavEntry, ToolShellEvent, ToolStatusSlot,
};

/// Map a stored `runs.kind` value from History back to the matching HSSK [`BatchMode`].
pub fn batch_mode_from_history_kind(kind: &str) -> BatchMode {
    match kind.trim().to_ascii_lowercase().as_str() {
        "update" => BatchMode::Update,
        "delete" => BatchMode::Delete,
        _ => BatchMode::Create,
    }
}

/// Plugin descriptor and factory registering the HSSK tool inside [`crate::tools::GuiToolRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct HsskGuiToolPlugin;

impl HsskGuiToolPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl GuiToolPlugin for HsskGuiToolPlugin {
    fn tool_id(&self) -> &'static str {
        HSSK_TOOL_ID
    }

    fn nav_entries(&self, lang: Language) -> Vec<ToolNavEntry> {
        let registry = ModuleRegistry::with_builtin_modules();
        registry
            .list()
            .into_iter()
            .map(|module| ToolNavEntry {
                target: NavTarget::tool(HSSK_TOOL_ID, Some(module.id().to_string())),
                category: ToolCategory::PortalIntegrations,
                label: module.display_name(lang).to_string(),
                icon: ToolIcon::Stethoscope,
                disabled: false,
            })
            .collect()
    }

    fn mount(
        &self,
        services: &AppServices,
        emit: ShellEventSink,
        window: &mut Window,
        cx: &mut App,
    ) -> Box<dyn GuiToolInstance> {
        let lang = services.current_lang();
        let initial_session =
            HsskSessionController::restore_initial_state(services.runtime.hssk().session_service());
        let session = cx.new(|_| {
            HsskSessionController::new(
                services.runtime.hssk().session_service().clone(),
                services.tokio_rt.clone(),
                initial_session,
            )
        });
        let batch_view = cx
            .new(|cx| BatchWorkspaceView::new(lang, services.clone(), session.clone(), window, cx));
        let coordinator = cx.new(|cx| {
            HsskToolCoordinator::new(
                lang,
                services.clone(),
                session.clone(),
                batch_view.clone(),
                emit.clone(),
                window,
                cx,
            )
        });

        Box::new(HsskGuiToolInstance {
            services: services.clone(),
            emit,
            session,
            batch_view,
            coordinator,
        })
    }
}

/// Internal entity owning HSSK subscriptions, profile-error state, and the 1-second TTL ticker.
struct HsskToolCoordinator {
    lang: Language,
    services: AppServices,
    session: Entity<HsskSessionController>,
    emit: ShellEventSink,
    profile_error: Option<String>,
    session_error: Option<String>,
    token_low_warned: bool,
    token_expired_logged: bool,
    token_expired_notified: bool,
    _subs: Vec<Subscription>,
    _ttl_task: Task<()>,
}

impl HsskToolCoordinator {
    fn new(
        lang: Language,
        services: AppServices,
        session: Entity<HsskSessionController>,
        batch_view: Entity<BatchWorkspaceView>,
        emit: ShellEventSink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub_session = cx.subscribe_in(
            &session,
            window,
            |this, _, ev: &SessionEvent, window, cx| match ev {
                SessionEvent::Authenticated { .. } => {
                    this.profile_error = None;
                    this.session_error = None;
                    this.token_low_warned = false;
                    this.token_expired_logged = false;
                    this.token_expired_notified = false;
                    (this.emit)(ToolShellEvent::MetadataChanged, window, cx);
                    cx.notify();
                }
                SessionEvent::ProfileRefreshed(ProfileOutcome::Loaded(_)) => {
                    this.profile_error = None;
                    (this.emit)(ToolShellEvent::MetadataChanged, window, cx);
                    cx.notify();
                }
                SessionEvent::ProfileRefreshed(ProfileOutcome::Unavailable { reason }) => {
                    this.profile_error = Some(reason.clone());
                    (this.emit)(ToolShellEvent::MetadataChanged, window, cx);
                    cx.notify();
                }
                SessionEvent::SignedOut => {
                    this.profile_error = None;
                    this.session_error = None;
                    this.token_low_warned = false;
                    this.token_expired_logged = false;
                    this.token_expired_notified = false;
                    (this.emit)(ToolShellEvent::MetadataChanged, window, cx);
                    cx.notify();
                }
                SessionEvent::AuthFailed(err) => {
                    // Surface storage/sign-out persistence failures in the workspace banner even
                    // outside the login modal; otherwise only show profile fetch failures when
                    // already authenticated with a missing profile (modal login handles its own
                    // credential/OTP errors inline).
                    if matches!(err, AuthError::PersistenceFailed { .. }) {
                        let msg = match this.lang {
                            Language::Vi => {
                                format!("Không thể cập nhật hoặc xoá phiên đăng nhập HSSK: {err}")
                            }
                            Language::En => {
                                format!("Failed to update or clear saved HSSK session: {err}")
                            }
                        };
                        this.session_error = Some(msg);
                        (this.emit)(ToolShellEvent::MetadataChanged, window, cx);
                        cx.notify();
                    } else if matches!(
                        this.session.read(cx).state(),
                        SessionState::Authenticated { profile: None, .. }
                    ) {
                        this.profile_error = Some(err.to_string());
                        (this.emit)(ToolShellEvent::ChromeChanged, window, cx);
                        cx.notify();
                    }
                }
                SessionEvent::ChallengeSent { .. } => {}
            },
        );

        let sub_batch = cx.subscribe_in(
            &batch_view,
            window,
            |this, _, ev: &BatchWorkspaceEvent, window, cx| match ev {
                BatchWorkspaceEvent::RunCompleted => {
                    (this.emit)(ToolShellEvent::RunCompleted, window, cx);
                }
                BatchWorkspaceEvent::DiscardConfigAndNavigate(target) => {
                    (this.emit)(
                        ToolShellEvent::DiscardAndNavigate(target.clone()),
                        window,
                        cx,
                    );
                }
                BatchWorkspaceEvent::RequestSignIn => {
                    let mode = if this.session.read(cx).is_authenticated() {
                        HsskLoginMode::SwitchAccount
                    } else {
                        HsskLoginMode::SignIn
                    };
                    open_hssk_login_dialog(
                        mode,
                        this.lang,
                        this.services.clone(),
                        this.session.clone(),
                        this.emit.clone(),
                        window,
                        cx,
                    );
                }
                BatchWorkspaceEvent::RetryProfile => {
                    this.retry_profile(cx);
                }
            },
        );

        let obs_batch = cx.observe_in(&batch_view, window, |this, _, window, cx| {
            (this.emit)(ToolShellEvent::ChromeChanged, window, cx);
        });

        let obs_session = cx.observe_in(&session, window, |this, _, window, cx| {
            (this.emit)(ToolShellEvent::MetadataChanged, window, cx);
        });

        // If a saved token was restored without a cached facility profile, try hydrating it
        // quietly in the background without blocking startup.
        if matches!(
            session.read(cx).state(),
            SessionState::Authenticated { profile: None, .. }
        ) {
            let sess = session.clone();
            cx.spawn(async move |_, cx| {
                sess.update(cx, |s, cx| s.refresh_profile(cx));
            })
            .detach();
        }

        // 1-second TTL ticker refreshes status-bar countdown while authenticated and surfaces
        // one-shot low-TTL / expired notices.
        let ttl_task = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update_in(cx, |coord, window, cx| {
                        coord.tick_session_ttl(window, cx);
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        });

        let skew = services.runtime.hssk().config().token_exp_skew;
        let token_expired_notified = matches!(
            session.read(cx).state(),
            SessionState::Authenticated { token, .. } if !token.is_valid(skew)
        );

        Self {
            lang,
            services,
            session,
            emit,
            profile_error: None,
            session_error: None,
            token_low_warned: false,
            token_expired_logged: false,
            token_expired_notified,
            _subs: vec![sub_session, sub_batch, obs_batch, obs_session],
            _ttl_task: ttl_task,
        }
    }

    fn set_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            cx.notify();
        }
    }

    fn retry_profile(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.refresh_profile(cx));
    }

    fn clear_session_flags(&mut self, cx: &mut Context<Self>) {
        self.profile_error = None;
        self.session_error = None;
        self.token_low_warned = false;
        self.token_expired_logged = false;
        self.token_expired_notified = false;
        cx.notify();
    }

    fn dismiss_session_error(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session_error.take().is_some() {
            (self.emit)(ToolShellEvent::ChromeChanged, window, cx);
            cx.notify();
        }
    }

    fn tick_session_ttl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let SessionState::Authenticated { token, .. } = self.session.read(cx).state() else {
            return;
        };
        let rem = token.seconds_remaining();
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        let lang = self.lang;
        let mut auth_state_transitioned = false;
        if !token.is_valid(skew) && !self.token_expired_notified {
            self.token_expired_notified = true;
            auth_state_transitioned = true;
        }
        match rem {
            Some(s) if s <= 0 => {
                if !self.token_expired_logged {
                    self.token_expired_logged = true;
                    auth_state_transitioned = true;
                    let msg = match lang {
                        Language::Vi => {
                            "Phiên đăng nhập HSSK đã hết hạn — hãy đăng nhập lại trước khi chạy."
                        }
                        Language::En => {
                            "HSSK session has expired — please sign in again before running."
                        }
                    };
                    (self.emit)(
                        ToolShellEvent::ShellNotice {
                            kind: ErrorBannerKind::Warning,
                            message: msg.to_string(),
                        },
                        window,
                        cx,
                    );
                }
            }
            Some(s) if s <= 300 && !self.token_low_warned => {
                self.token_low_warned = true;
                let ttl_str = format_ttl(lang, Some(s));
                let msg = match lang {
                    Language::Vi => format!(
                        "Phiên đăng nhập HSSK sắp hết hạn (còn {ttl_str}) — hãy chuẩn bị đăng nhập lại."
                    ),
                    Language::En => format!(
                        "HSSK session expires soon ({ttl_str} left) — prepare to sign in again."
                    ),
                };
                (self.emit)(
                    ToolShellEvent::ShellNotice {
                        kind: ErrorBannerKind::Warning,
                        message: msg,
                    },
                    window,
                    cx,
                );
            }
            _ => {}
        }
        let ev = if auth_state_transitioned {
            ToolShellEvent::MetadataChanged
        } else {
            ToolShellEvent::ChromeChanged
        };
        (self.emit)(ev, window, cx);
    }
}

/// Mounted HSSK tool instance owned lazily by `WorkspaceShellView`.
pub struct HsskGuiToolInstance {
    services: AppServices,
    emit: ShellEventSink,
    session: Entity<HsskSessionController>,
    batch_view: Entity<BatchWorkspaceView>,
    coordinator: Entity<HsskToolCoordinator>,
}

impl HsskGuiToolInstance {
    fn open_login(&self, mode: HsskLoginMode, window: &mut Window, cx: &mut App) -> bool {
        let lang = self.coordinator.read(cx).lang;
        open_hssk_login_dialog(
            mode,
            lang,
            self.services.clone(),
            self.session.clone(),
            self.emit.clone(),
            window,
            cx,
        )
    }
}

impl GuiToolInstance for HsskGuiToolInstance {
    fn tool_id(&self) -> &'static str {
        HSSK_TOOL_ID
    }

    fn active_target(&self, cx: &App) -> NavTarget {
        NavTarget::tool(
            HSSK_TOOL_ID,
            Some(self.batch_view.read(cx).active_module_id(cx)),
        )
    }

    fn activate_target(&mut self, target: &NavTarget, window: &mut Window, cx: &mut App) {
        if target.tool_id() != Some(HSSK_TOOL_ID) {
            return;
        }
        let desired = target
            .workflow_id()
            .filter(|w| !w.trim().is_empty())
            .unwrap_or(DEFAULT_MODULE_ID)
            .to_string();
        if self.batch_view.read(cx).active_module_id(cx) != desired {
            self.batch_view.update(cx, |view, cx| {
                view.set_module_id(desired, window, cx);
            });
        }
    }

    fn render_content(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
        self.batch_view.clone().into_any_element()
    }

    fn render_banners(&mut self, _window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let lang = self.coordinator.read(cx).lang;
        let profile_error = self.coordinator.read(cx).profile_error.clone();
        let session_error = self.coordinator.read(cx).session_error.clone();
        let mut banners = Vec::new();

        if let Some(err) = session_error {
            let coord_dismiss = self.coordinator.downgrade();
            banners.push(
                ErrorBanner::new(ErrorBannerKind::Error, err)
                    .on_dismiss(
                        ElementId::Name("hssk-banner-dismiss-session-error".into()),
                        move |window, cx| {
                            let _ = coord_dismiss
                                .update(cx, |c, cx| c.dismiss_session_error(window, cx));
                        },
                    )
                    .into_any_element(),
            );
        }

        if let (SessionState::Authenticated { profile: None, .. }, Some(err)) =
            (self.session.read(cx).state(), profile_error)
        {
            let coord_retry = self.coordinator.downgrade();
            banners.push(
                ErrorBanner::new(
                    ErrorBannerKind::Warning,
                    format!("{}: {err}", tr(lang, TextKey::ProfileUnavailableBadge)),
                )
                .action(BannerAction {
                    id: ElementId::Name("hssk-banner-retry-profile".into()),
                    label: tr(lang, TextKey::RetryProfileCta).into(),
                    icon: Some(IconName::RefreshCw),
                    on_click: Rc::new(move |_, cx| {
                        let _ = coord_retry.update(cx, |c, cx| c.retry_profile(cx));
                    }),
                })
                .into_any_element(),
            );
        }

        banners
    }

    fn render_status_bar_items(&mut self, _window: &mut Window, cx: &mut App) -> ToolStatusSlot {
        let theme = cx.theme();
        let lang = self.coordinator.read(cx).lang;
        let pipeline_busy = self.is_busy(cx);
        let dry_run = self.batch_view.read(cx).is_dry_run(cx);
        let login_url = self.services.runtime.hssk().config().login_url.clone();

        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let danger = theme.danger;
        let radius_full = theme.radius_full();

        let session_el = match self.session.read(cx).state() {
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
            SessionState::Offline => {
                let services_in = self.services.clone();
                let session_in = self.session.clone();
                let emit_in = self.emit.clone();
                let coord_in = self.coordinator.downgrade();
                h_flex()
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
                        Button::new("hssk-status-signin")
                            .ghost()
                            .compact()
                            .xsmall()
                            .disabled(pipeline_busy)
                            .label(tr(lang, TextKey::HsskSignInCta))
                            .on_click(move |_, window, cx| {
                                let lang = coord_in
                                    .read_with(cx, |c, _| c.lang)
                                    .unwrap_or_else(|_| services_in.current_lang());
                                open_hssk_login_dialog(
                                    HsskLoginMode::SignIn,
                                    lang,
                                    services_in.clone(),
                                    session_in.clone(),
                                    emit_in.clone(),
                                    window,
                                    cx,
                                );
                            }),
                    )
                    .into_any_element()
            }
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
            })
            .into_any_element();

        let portal_link = Link::new("hssk-status-portal")
            .href(login_url)
            .text_xs()
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(Icon::new(IconName::ExternalLink).with_size(Size::XSmall))
                    .child("hososuckhoe.com.vn"),
            )
            .into_any_element();

        ToolStatusSlot {
            left_items: vec![session_el, safety_el],
            right_items: vec![portal_link],
        }
    }

    fn handle_command(&mut self, cmd: ToolCommand, window: &mut Window, cx: &mut App) -> bool {
        match cmd {
            ToolCommand::OpenFile => {
                self.batch_view.update(cx, |view, cx| view.choose_excel(cx));
                true
            }
            ToolCommand::Validate => {
                self.batch_view
                    .update(cx, |view, cx| view.start_validate(cx));
                true
            }
            ToolCommand::StartAction => {
                self.batch_view
                    .update(cx, |view, cx| view.request_start_run(window, cx));
                true
            }
            ToolCommand::StopAction => {
                self.batch_view
                    .update(cx, |view, cx| view.stop_active_job(cx));
                true
            }
            ToolCommand::CopySelection => {
                self.batch_view
                    .update(cx, |view, cx| view.copy_selected_row(cx));
                true
            }
        }
    }

    fn handle_dropped_paths(
        &mut self,
        paths: &ExternalPaths,
        _window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.batch_view
            .update(cx, |view, cx| view.handle_dropped_paths(paths, cx))
    }

    fn guard_unsaved_leave(
        &mut self,
        next_target: &NavTarget,
        _window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if self.batch_view.read(cx).is_config_dirty(cx) {
            let target = next_target.clone();
            self.batch_view.update(cx, |view, cx| {
                view.prompt_discard_config_for(target, cx);
            });
            return true;
        }
        false
    }

    fn can_switch_away(&self, target: &NavTarget, cx: &App) -> bool {
        if !self.is_busy(cx) {
            return true;
        }
        // Prevent changing the active HSSK clinical module while an HSSK job is running; allow
        // non-destructive inspection of shell tabs like History / Guide / Settings.
        if target.tool_id() == Some(HSSK_TOOL_ID) {
            let active = self.batch_view.read(cx).active_module_id(cx);
            return target.workflow_id() == Some(active.as_str());
        }
        true
    }

    fn is_busy(&self, cx: &App) -> bool {
        self.batch_view.read(cx).is_busy(cx)
    }

    fn stop_all(&mut self, cx: &mut App) {
        self.batch_view
            .update(cx, |view, cx| view.stop_active_job(cx));
    }

    fn persist_state(&self, cx: &App) {
        self.batch_view.read(cx).persist_run_controls(cx);
    }

    fn apply_preferences_snapshot(&mut self, ui: &UiSettings, window: &mut Window, cx: &mut App) {
        self.batch_view.update(cx, |view, cx| {
            view.apply_preferences_snapshot(ui, window, cx);
        });
    }

    fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut App) {
        self.coordinator
            .update(cx, |coord, cx| coord.set_language(lang, cx));
        self.batch_view
            .update(cx, |view, cx| view.set_language(lang, window, cx));
    }

    fn snapshot_json(&self, cx: &App) -> Value {
        let bv = self.batch_view.read(cx);
        let authenticated = self.session.read(cx).is_authenticated();
        json!({
            "tool_id": HSSK_TOOL_ID,
            "module_id": bv.active_module_id(cx),
            "mode": format!("{:?}", bv.active_batch_mode(cx)),
            "dry_run": bv.is_dry_run(cx),
            "validated": bv.is_validated(cx),
            "results_split_view": bv.is_results_split_view(cx),
            "authenticated": authenticated,
        })
    }

    fn can_open_history_artifact(&self, req: &HistoryArtifactRequest) -> bool {
        req.tool_id == HSSK_TOOL_ID
    }

    fn open_history_artifact(
        &mut self,
        req: &HistoryArtifactRequest,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        if !self.can_open_history_artifact(req) || self.is_busy(cx) {
            return false;
        }
        let module_id = if req.workflow_id.trim().is_empty() {
            DEFAULT_MODULE_ID.to_string()
        } else {
            req.workflow_id.clone()
        };
        let mode = batch_mode_from_history_kind(&req.kind);
        let path = req.path.clone();
        self.batch_view.update(cx, |view, cx| {
            view.load_workbook_for_mode(module_id, mode, path, window, cx);
        });
        true
    }

    fn supports_auth_dialog(&self) -> bool {
        true
    }

    fn open_auth_dialog(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let mode = if self.session.read(cx).is_authenticated() {
            HsskLoginMode::SwitchAccount
        } else {
            HsskLoginMode::SignIn
        };
        self.open_login(mode, window, cx)
    }

    fn on_session_cleared(&mut self, window: &mut Window, cx: &mut App) {
        self.session.update(cx, |s, cx| s.mark_signed_out(cx));
        self.coordinator
            .update(cx, |coord, cx| coord.clear_session_flags(cx));
        (self.emit)(ToolShellEvent::MetadataChanged, window, cx);
    }

    fn on_tool_reset(&mut self, ui: &UiSettings, window: &mut Window, cx: &mut App) {
        self.batch_view.update(cx, |view, cx| {
            view.reload_from_reset(ui, window, cx);
        });
        (self.emit)(ToolShellEvent::MetadataChanged, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_kind_maps_to_expected_batch_mode() {
        assert_eq!(batch_mode_from_history_kind("create"), BatchMode::Create);
        assert_eq!(batch_mode_from_history_kind("UPDATE"), BatchMode::Update);
        assert_eq!(batch_mode_from_history_kind(" delete "), BatchMode::Delete);
        assert_eq!(batch_mode_from_history_kind("unknown"), BatchMode::Create);
    }

    #[test]
    fn hssk_plugin_exposes_health_checkup_nav_entry() {
        let plugin = HsskGuiToolPlugin::new();
        assert_eq!(plugin.tool_id(), HSSK_TOOL_ID);

        let entries = plugin.nav_entries(Language::Vi);
        assert!(!entries.is_empty());
        assert!(entries.iter().any(|e| {
            e.target == NavTarget::tool(HSSK_TOOL_ID, Some(DEFAULT_MODULE_ID.to_string()))
                && e.category == ToolCategory::PortalIntegrations
                && !e.disabled
        }));
    }
}
