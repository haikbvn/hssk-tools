mod i18n;
mod theme;
mod views;

use std::sync::{Arc, Mutex};

use gpui_kit::component::Root;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Point, Render, Size,
    Styled as _, Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px,
};
use hssk_core::auth::{TokenStore, clear_profile, load_profile};
use hssk_core::config::Settings;
use hssk_core::lock::SingleInstanceLock;
use hssk_core::logging::init_logging;
use hssk_core::ui_settings::UiSettings;

use crate::theme::sync_and_apply_hssk_theme;
use crate::views::{
    LoginEvent, LoginMode, LoginView, TermsEvent, TermsView, WorkspaceEvent, WorkspaceSession,
    WorkspaceShellView,
};

enum ActiveScreen {
    Terms(Entity<TermsView>),
    Login(Entity<LoginView>),
    Workspace(Entity<WorkspaceShellView>),
}

struct AppRootView {
    settings: Settings,
    ui_settings: Arc<Mutex<UiSettings>>,
    tokio_rt: Arc<tokio::runtime::Runtime>,
    screen: ActiveScreen,
    saved_session_before_switch: Option<WorkspaceSession>,
    _sub: Subscription,
    _appearance_sub: Subscription,
}

impl AppRootView {
    fn new(
        settings: Settings,
        ui_settings: Arc<Mutex<UiSettings>>,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            sync_and_apply_hssk_theme(Some(window), cx);
        });

        let terms_accepted = ui_settings
            .lock()
            .map(|u| u.terms_accepted)
            .unwrap_or(false);

        let (screen, sub) = if !terms_accepted {
            Self::build_terms(
                settings.clone(),
                ui_settings.clone(),
                tokio_rt.clone(),
                window,
                cx,
            )
        } else {
            Self::build_initial_after_terms(&settings, &ui_settings, &tokio_rt, window, cx)
        };

        Self {
            settings,
            ui_settings,
            tokio_rt,
            screen,
            saved_session_before_switch: None,
            _sub: sub,
            _appearance_sub: appearance_sub,
        }
    }

    fn current_lang(&self) -> hssk_core::ui_settings::Language {
        self.ui_settings
            .lock()
            .map(|u| u.language)
            .unwrap_or_default()
    }

    fn save_ui_settings(&self) {
        if let Ok(ui) = self.ui_settings.lock()
            && let Err(err) = ui.save(&self.settings)
        {
            tracing::warn!(error = %err, "failed to save ui-settings.json");
        }
    }

    fn build_terms(
        _settings: Settings,
        ui_settings: Arc<Mutex<UiSettings>>,
        _tokio_rt: Arc<tokio::runtime::Runtime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (ActiveScreen, Subscription) {
        let lang = ui_settings.lock().map(|u| u.language).unwrap_or_default();
        let terms = cx.new(|_| TermsView::new(lang));
        let sub = cx.subscribe_in(
            &terms,
            window,
            |this, _, ev: &TermsEvent, window, cx| match ev {
                TermsEvent::Accepted => {
                    if let Ok(mut ui) = this.ui_settings.lock() {
                        ui.terms_accepted = true;
                    }
                    this.save_ui_settings();
                    this.route_after_terms(window, cx);
                }
                TermsEvent::Declined => {
                    cx.quit();
                }
                TermsEvent::LanguageChanged(new_lang) => {
                    if let Ok(mut ui) = this.ui_settings.lock() {
                        ui.language = *new_lang;
                    }
                    this.save_ui_settings();
                }
            },
        );
        (ActiveScreen::Terms(terms), sub)
    }

    fn build_initial_after_terms(
        settings: &Settings,
        ui_settings: &Arc<Mutex<UiSettings>>,
        tokio_rt: &Arc<tokio::runtime::Runtime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (ActiveScreen, Subscription) {
        let store = TokenStore::os_default(settings);
        if let Some(token) = store.load_token()
            && token.is_valid(settings.token_exp_skew)
        {
            let profile = load_profile(settings);
            return Self::build_workspace(
                settings.clone(),
                ui_settings.clone(),
                tokio_rt.clone(),
                WorkspaceSession::Authenticated { token, profile },
                window,
                cx,
            );
        }

        let last_user = ui_settings
            .lock()
            .ok()
            .and_then(|u| u.last_username.clone());
        let lang = ui_settings.lock().map(|u| u.language).unwrap_or_default();
        Self::build_login(
            LoginMode::Initial,
            lang,
            last_user.as_deref(),
            settings.clone(),
            tokio_rt.clone(),
            window,
            cx,
        )
    }

    fn route_after_terms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (screen, sub) = Self::build_initial_after_terms(
            &self.settings,
            &self.ui_settings,
            &self.tokio_rt,
            window,
            cx,
        );
        self.screen = screen;
        self._sub = sub;
        cx.notify();
    }

    fn build_login(
        mode: LoginMode,
        lang: hssk_core::ui_settings::Language,
        last_username: Option<&str>,
        settings: Settings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (ActiveScreen, Subscription) {
        let last_user_owned = last_username.map(ToOwned::to_owned);
        let login = cx.new(|cx| {
            LoginView::new(
                mode,
                lang,
                last_user_owned.as_deref(),
                settings,
                tokio_rt,
                window,
                cx,
            )
        });

        let sub = cx.subscribe_in(
            &login,
            window,
            |this, _, ev: &LoginEvent, window, cx| match ev {
                LoginEvent::Completed { session, username } => {
                    if let Ok(mut ui) = this.ui_settings.lock() {
                        ui.last_username = Some(username.clone());
                    }
                    this.save_ui_settings();
                    this.saved_session_before_switch = None;
                    let profile = match &session.profile {
                        hssk_core::auth::ProfileOutcome::Loaded(p) => Some(p.clone()),
                        hssk_core::auth::ProfileOutcome::Unavailable { .. } => None,
                    };
                    let ws_session = WorkspaceSession::Authenticated {
                        token: session.token.clone(),
                        profile,
                    };
                    let (screen, sub) = Self::build_workspace(
                        this.settings.clone(),
                        this.ui_settings.clone(),
                        this.tokio_rt.clone(),
                        ws_session,
                        window,
                        cx,
                    );
                    this.screen = screen;
                    this._sub = sub;
                    cx.notify();
                }
                LoginEvent::SkippedOffline => {
                    this.saved_session_before_switch = None;
                    let (screen, sub) = Self::build_workspace(
                        this.settings.clone(),
                        this.ui_settings.clone(),
                        this.tokio_rt.clone(),
                        WorkspaceSession::Offline,
                        window,
                        cx,
                    );
                    this.screen = screen;
                    this._sub = sub;
                    cx.notify();
                }
                LoginEvent::CancelledSwitch => {
                    let restored = this
                        .saved_session_before_switch
                        .take()
                        .unwrap_or(WorkspaceSession::Offline);
                    let (screen, sub) = Self::build_workspace(
                        this.settings.clone(),
                        this.ui_settings.clone(),
                        this.tokio_rt.clone(),
                        restored,
                        window,
                        cx,
                    );
                    this.screen = screen;
                    this._sub = sub;
                    cx.notify();
                }
                LoginEvent::LanguageChanged(new_lang) => {
                    if let Ok(mut ui) = this.ui_settings.lock() {
                        ui.language = *new_lang;
                    }
                    this.save_ui_settings();
                }
            },
        );

        (ActiveScreen::Login(login), sub)
    }

    fn build_workspace(
        settings: Settings,
        ui_settings: Arc<Mutex<UiSettings>>,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        session: WorkspaceSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (ActiveScreen, Subscription) {
        let lang = ui_settings.lock().map(|u| u.language).unwrap_or_default();
        let ws = cx.new(|cx| WorkspaceShellView::new(lang, settings, tokio_rt, session, cx));
        let sub = cx.subscribe_in(
            &ws,
            window,
            |this, _, ev: &WorkspaceEvent, window, cx| match ev {
                WorkspaceEvent::SwitchAccountRequested(current) => {
                    this.saved_session_before_switch = Some(current.clone());
                    let last_user = this
                        .ui_settings
                        .lock()
                        .ok()
                        .and_then(|u| u.last_username.clone());
                    let lang = this.current_lang();
                    let (screen, sub) = Self::build_login(
                        LoginMode::SwitchAccount,
                        lang,
                        last_user.as_deref(),
                        this.settings.clone(),
                        this.tokio_rt.clone(),
                        window,
                        cx,
                    );
                    this.screen = screen;
                    this._sub = sub;
                    cx.notify();
                }
                WorkspaceEvent::SignInRequested => {
                    this.saved_session_before_switch = None;
                    let last_user = this
                        .ui_settings
                        .lock()
                        .ok()
                        .and_then(|u| u.last_username.clone());
                    let lang = this.current_lang();
                    let (screen, sub) = Self::build_login(
                        LoginMode::Initial,
                        lang,
                        last_user.as_deref(),
                        this.settings.clone(),
                        this.tokio_rt.clone(),
                        window,
                        cx,
                    );
                    this.screen = screen;
                    this._sub = sub;
                    cx.notify();
                }
                WorkspaceEvent::SignOutRequested => {
                    this.saved_session_before_switch = None;
                    let store = TokenStore::os_default(&this.settings);
                    if let Err(err) = store.clear_token() {
                        tracing::warn!(error = %err, "failed to clear token on sign-out");
                    }
                    if let Err(err) = clear_profile(&this.settings) {
                        tracing::warn!(error = %err, "failed to clear profile.json on sign-out");
                    }
                    let last_user = this
                        .ui_settings
                        .lock()
                        .ok()
                        .and_then(|u| u.last_username.clone());
                    let lang = this.current_lang();
                    let (screen, sub) = Self::build_login(
                        LoginMode::Initial,
                        lang,
                        last_user.as_deref(),
                        this.settings.clone(),
                        this.tokio_rt.clone(),
                        window,
                        cx,
                    );
                    this.screen = screen;
                    this._sub = sub;
                    cx.notify();
                }
                WorkspaceEvent::LanguageChanged(new_lang) => {
                    if let Ok(mut ui) = this.ui_settings.lock() {
                        ui.language = *new_lang;
                    }
                    this.save_ui_settings();
                }
            },
        );

        (ActiveScreen::Workspace(ws), sub)
    }
}

impl Render for AppRootView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        match &self.screen {
            ActiveScreen::Terms(v) => div().size_full().child(v.clone()).into_any_element(),
            ActiveScreen::Login(v) => div().size_full().child(v.clone()).into_any_element(),
            ActiveScreen::Workspace(v) => div().size_full().child(v.clone()).into_any_element(),
        }
    }
}

fn main() {
    let settings = Settings::from_env();
    if let Err(err) = init_logging(&settings) {
        eprintln!("Warning: could not initialize logging: {err}");
    }

    let _instance_lock = match settings
        .gui_lock_file()
        .ok()
        .and_then(|p| SingleInstanceLock::try_acquire(&p).transpose())
    {
        Some(Ok(lock)) => Some(lock),
        Some(Err(err)) => {
            tracing::warn!(error = %err, "single-instance lock check failed; continuing");
            None
        }
        None => {
            eprintln!("HSSK Tools is already running.");
            return;
        }
    };

    let ui_settings_initial = UiSettings::load(&settings).unwrap_or_default();
    let _ = ui_settings_initial.save(&settings);
    let initial_geom = ui_settings_initial.window;
    let ui_settings = Arc::new(Mutex::new(ui_settings_initial));

    let tokio_rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("build tokio runtime"),
    );

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            sync_and_apply_hssk_theme(None, cx);

            let width = px(initial_geom.width.max(900.0));
            let height = px(initial_geom.height.max(620.0));
            let origin = match (initial_geom.x, initial_geom.y) {
                (Some(x), Some(y)) => Point { x: px(x), y: px(y) },
                _ => Point {
                    x: px(100.0),
                    y: px(80.0),
                },
            };

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin,
                    size: Size { width, height },
                })),
                titlebar: Some(TitlebarOptions {
                    title: Some("HSSK Tools".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            let settings_for_win = settings.clone();
            let ui_for_win = ui_settings.clone();
            let rt_for_win = tokio_rt.clone();

            cx.spawn(async move |cx| {
                cx.open_window(options, move |window, cx| {
                    sync_and_apply_hssk_theme(Some(window), cx);

                    let settings_close = settings_for_win.clone();
                    let ui_close = ui_for_win.clone();
                    window.on_window_should_close(cx, move |window, _cx| {
                        let bounds = match window.window_bounds() {
                            WindowBounds::Windowed(b)
                            | WindowBounds::Maximized(b)
                            | WindowBounds::Fullscreen(b) => b,
                        };
                        if let Ok(mut ui) = ui_close.lock() {
                            ui.window.width = f32::from(bounds.size.width);
                            ui.window.height = f32::from(bounds.size.height);
                            ui.window.x = Some(f32::from(bounds.origin.x));
                            ui.window.y = Some(f32::from(bounds.origin.y));
                            let _ = ui.save(&settings_close);
                        }
                        true
                    });

                    let root_view = cx.new(|cx| {
                        AppRootView::new(settings_for_win, ui_for_win, rt_for_win, window, cx)
                    });
                    cx.new(|cx| Root::new(root_view, window, cx))
                })?;
                Ok::<_, anyhow::Error>(())
            })
            .detach();
        });
}
