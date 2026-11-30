#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod components;
mod controllers;
mod dialogs;
mod i18n;
mod views;

use std::sync::Arc;

use gpui_kit::component::Root;
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};
use hssk_platform::auth::ProfileOutcome;
use hssk_platform::config::Settings;
use hssk_platform::lock::SingleInstanceLock;
use hssk_platform::logging::init_logging;
use hssk_platform::ui_settings::UiSettings;

use crate::app::{
    ActiveScreen, AppRootView, AppServices, HsskAssets, LoginMode, WorkspaceSession,
    apply_hssk_theme, bind_app_keys, build_app_menus, build_main_window_options,
};
use crate::controllers::{SessionController, SessionState};
use crate::i18n::{TextKey, tr};
use crate::views::{
    LoginEvent, LoginView, TermsEvent, TermsView, WorkspaceEvent, WorkspaceShellView,
};

type HsskRootView = AppRootView<TermsView, LoginView, WorkspaceShellView>;

fn build_terms_screen(
    services: AppServices,
    session_ctrl: Entity<SessionController>,
    window: &mut Window,
    cx: &mut Context<HsskRootView>,
) -> (
    ActiveScreen<TermsView, LoginView, WorkspaceShellView>,
    Subscription,
) {
    let lang = services.current_lang();
    let theme_pref = services.current_theme();
    let terms = cx.new(|_| TermsView::new(lang, theme_pref));
    let sub = cx.subscribe_in(
        &terms,
        window,
        move |root, _, ev: &TermsEvent, window, cx| match ev {
            TermsEvent::Accepted => {
                if let Ok(mut ui) = root.state.services.ui_settings.lock() {
                    ui.terms_accepted = true;
                }
                root.state.services.save_ui_settings();
                let (screen, next_sub) = build_initial_after_terms(
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            TermsEvent::Declined => {
                cx.quit();
            }
            TermsEvent::LanguageChanged(new_lang) => {
                root.state.services.set_language(*new_lang, cx);
            }
            TermsEvent::ThemeChanged(pref) => {
                root.state.services.set_theme(*pref, Some(window), cx);
            }
        },
    );
    (ActiveScreen::Terms(terms), sub)
}

fn build_initial_after_terms(
    services: AppServices,
    session_ctrl: Entity<SessionController>,
    window: &mut Window,
    cx: &mut Context<HsskRootView>,
) -> (
    ActiveScreen<TermsView, LoginView, WorkspaceShellView>,
    Subscription,
) {
    if let Some(ws_session) = services.restore_valid_session() {
        let state = SessionState::from_workspace_session(ws_session);
        session_ctrl.update(cx, |ctrl, cx| ctrl.set_state(state, cx));
        return build_workspace_screen(services, session_ctrl, window, cx);
    }

    let last_user = services
        .ui_settings
        .lock()
        .ok()
        .and_then(|u| u.last_username.clone());
    build_login_screen(
        LoginMode::Initial,
        last_user.as_deref(),
        services,
        session_ctrl,
        window,
        cx,
    )
}

fn build_login_screen(
    mode: LoginMode,
    last_username: Option<&str>,
    services: AppServices,
    session_ctrl: Entity<SessionController>,
    window: &mut Window,
    cx: &mut Context<HsskRootView>,
) -> (
    ActiveScreen<TermsView, LoginView, WorkspaceShellView>,
    Subscription,
) {
    let lang = services.current_lang();
    let theme_pref = services.current_theme();
    let last_user_owned = last_username.map(ToOwned::to_owned);
    let session_for_view = session_ctrl.clone();
    let login = cx.new(|cx| {
        LoginView::new(
            mode,
            lang,
            theme_pref,
            last_user_owned.as_deref(),
            session_for_view,
            window,
            cx,
        )
    });

    let sub = cx.subscribe_in(
        &login,
        window,
        move |root, _, ev: &LoginEvent, window, cx| match ev {
            LoginEvent::Completed { session, username } => {
                if let Ok(mut ui) = root.state.services.ui_settings.lock() {
                    ui.last_username = Some(username.clone());
                }
                root.state.services.save_ui_settings();
                root.state.saved_session_before_switch = None;
                let profile = match &session.profile {
                    ProfileOutcome::Loaded(p) => Some(p.clone()),
                    ProfileOutcome::Unavailable { .. } => None,
                };
                session_ctrl.update(cx, |ctrl, cx| {
                    ctrl.set_state(
                        SessionState::Authenticated {
                            token: session.token.clone(),
                            profile,
                        },
                        cx,
                    );
                });
                let (screen, next_sub) = build_workspace_screen(
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            LoginEvent::SkippedOffline => {
                root.state.saved_session_before_switch = None;
                session_ctrl.update(cx, |ctrl, cx| {
                    ctrl.set_state(SessionState::Offline, cx);
                });
                let (screen, next_sub) = build_workspace_screen(
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            LoginEvent::CancelledSwitch => {
                let restored = root
                    .state
                    .saved_session_before_switch
                    .take()
                    .unwrap_or(WorkspaceSession::Offline);
                let restored_state = SessionState::from_workspace_session(restored);
                session_ctrl.update(cx, |ctrl, cx| ctrl.set_state(restored_state, cx));
                let (screen, next_sub) = build_workspace_screen(
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            LoginEvent::LanguageChanged(new_lang) => {
                root.state.services.set_language(*new_lang, cx);
            }
            LoginEvent::ThemeChanged(pref) => {
                root.state.services.set_theme(*pref, Some(window), cx);
            }
        },
    );

    (ActiveScreen::Login(login), sub)
}

fn build_workspace_screen(
    services: AppServices,
    session_ctrl: Entity<SessionController>,
    window: &mut Window,
    cx: &mut Context<HsskRootView>,
) -> (
    ActiveScreen<TermsView, LoginView, WorkspaceShellView>,
    Subscription,
) {
    let lang = services.current_lang();
    let session_for_ws = session_ctrl.clone();
    let ws = cx.new(|cx| WorkspaceShellView::new(lang, services, session_for_ws, window, cx));
    let sub = cx.subscribe_in(
        &ws,
        window,
        move |root, _, ev: &WorkspaceEvent, window, cx| match ev {
            WorkspaceEvent::SwitchAccountRequested(current) => {
                root.state.saved_session_before_switch = Some(current.clone());
                let last_user = root
                    .state
                    .services
                    .ui_settings
                    .lock()
                    .ok()
                    .and_then(|u| u.last_username.clone());
                let (screen, next_sub) = build_login_screen(
                    LoginMode::SwitchAccount,
                    last_user.as_deref(),
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            WorkspaceEvent::SignInRequested => {
                root.state.saved_session_before_switch = None;
                let last_user = root
                    .state
                    .services
                    .ui_settings
                    .lock()
                    .ok()
                    .and_then(|u| u.last_username.clone());
                let (screen, next_sub) = build_login_screen(
                    LoginMode::Initial,
                    last_user.as_deref(),
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            WorkspaceEvent::SignOutRequested => {
                root.state.saved_session_before_switch = None;
                let last_user = root
                    .state
                    .services
                    .ui_settings
                    .lock()
                    .ok()
                    .and_then(|u| u.last_username.clone());
                let (screen, next_sub) = build_login_screen(
                    LoginMode::Initial,
                    last_user.as_deref(),
                    root.state.services.clone(),
                    session_ctrl.clone(),
                    window,
                    cx,
                );
                root.set_screen(screen, next_sub, cx);
            }
            WorkspaceEvent::LanguageChanged(new_lang) => {
                root.state.services.set_language(*new_lang, cx);
            }
            WorkspaceEvent::ThemeChanged(pref) => {
                root.state.services.set_theme(*pref, Some(window), cx);
            }
        },
    );

    (ActiveScreen::Workspace(ws), sub)
}

fn handle_window_close(
    root: &Entity<HsskRootView>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> bool {
    let busy = {
        let r = root.read(cx);
        match &r.screen {
            ActiveScreen::Workspace(ws) => ws.read(cx).is_busy(cx),
            _ => false,
        }
    };
    if busy {
        root.update(cx, |r, cx| {
            if let ActiveScreen::Workspace(ref ws) = r.screen {
                ws.update(cx, |view, cx| view.cancel_all_for_close(window, cx));
            }
        });
        return false;
    }

    root.update(cx, |r, cx| {
        if let ActiveScreen::Workspace(ref ws) = r.screen {
            ws.read(cx).persist_run_controls(cx);
        }
        r.state.record_window_geometry(window);
    });
    true
}

fn main() {
    let settings = Settings::from_env();
    if let Err(err) = init_logging(&settings) {
        eprintln!("Warning: could not initialize logging: {err}");
    }

    let ui_settings_initial = UiSettings::load(&settings).unwrap_or_default();
    let initial_lang = ui_settings_initial.language;

    let _instance_lock = match settings.gui_lock_file() {
        Ok(lock_path) => match SingleInstanceLock::try_acquire(&lock_path) {
            Ok(Some(lock)) => Some(lock),
            Ok(None) => {
                let _ = rfd::MessageDialog::new()
                    .set_level(rfd::MessageLevel::Warning)
                    .set_title("HSSK Tools")
                    .set_description(tr(initial_lang, TextKey::GuiAlreadyRunning))
                    .set_buttons(rfd::MessageButtons::Ok)
                    .show();
                return;
            }
            Err(err) => {
                tracing::warn!(error = %err, "single-instance lock check failed; continuing");
                None
            }
        },
        Err(err) => {
            tracing::warn!(error = %err, "could not resolve gui lock path; continuing");
            None
        }
    };

    let initial_geom = ui_settings_initial.window;
    let initial_theme = ui_settings_initial.theme;
    let initial_zoom = ui_settings_initial.ui_zoom;
    let terms_accepted = ui_settings_initial.terms_accepted;

    let tokio_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime"),
    );

    let services = match AppServices::open(settings, ui_settings_initial, tokio_rt) {
        Ok(s) => s,
        Err(err) => {
            tracing::error!(error = %err, "failed to initialize application services");
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("HSSK Tools")
                .set_description(err.to_string())
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            return;
        }
    };

    gpui_kit::application()
        .with_assets(HsskAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_hssk_theme(initial_theme, initial_zoom, None, cx);
            bind_app_keys(cx);
            cx.set_menus(build_app_menus(initial_lang));

            let options = build_main_window_options(initial_geom, hssk_platform::crate_version());
            let services_for_win = services.clone();

            if let Err(err) = cx.open_window(options, move |window, cx| {
                apply_hssk_theme(initial_theme, initial_zoom, Some(window), cx);

                let session_ctrl = cx.new(|_| {
                    SessionController::new(
                        services_for_win.session_service.clone(),
                        services_for_win.tokio_rt.clone(),
                        SessionState::Offline,
                    )
                });

                let root_view = cx.new(|cx| {
                    let (screen, sub) = if !terms_accepted {
                        build_terms_screen(
                            services_for_win.clone(),
                            session_ctrl.clone(),
                            window,
                            cx,
                        )
                    } else {
                        build_initial_after_terms(
                            services_for_win.clone(),
                            session_ctrl.clone(),
                            window,
                            cx,
                        )
                    };
                    AppRootView::new(services_for_win, screen, sub, window, cx)
                });

                let root_for_close = root_view.clone();
                window.on_window_should_close(cx, move |window, cx| {
                    handle_window_close(&root_for_close, window, cx)
                });

                cx.new(|cx| Root::new(root_view, window, cx))
            }) {
                tracing::error!(error = %err, "failed to open main window");
                eprintln!("Error: failed to open main window: {err}");
            } else {
                cx.activate(true);
            }
        });
}
