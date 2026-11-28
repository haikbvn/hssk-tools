use std::sync::{Arc, Mutex};

use gpui_kit::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Point,
    Render, Size, Styled as _, Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions,
    div, px,
};
use hssk_app::{
    AutofillService, BatchService, HistoryService, MappingProfileService, ModuleRegistry,
    SessionService,
};
use hssk_platform::auth::{ProfileData, TokenData};
use hssk_platform::config::Settings;
use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;
use hssk_platform::storage::{SqliteStore, StateStore};
use hssk_platform::ui_settings::{UiSettings, WindowGeometry};

use crate::app::actions::QuitApp;
use crate::app::menus::build_app_menus;
use crate::app::theme::sync_and_apply_hssk_theme;

/// Mode used when displaying the login flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginMode {
    Initial,
    SwitchAccount,
}

/// Session state passed into workspace views.
#[derive(Debug, Clone)]
pub enum WorkspaceSession {
    Authenticated {
        token: TokenData,
        profile: Option<ProfileData>,
    },
    Offline,
}

/// Top-level navigation destination inside the workspace shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavTarget {
    ClinicalModule(String),
    History,
    Settings,
}

/// Shared application services and runtime handles owned by the GPUI shell.
#[derive(Clone)]
pub struct AppServices {
    pub settings: Settings,
    pub ui_settings: Arc<Mutex<UiSettings>>,
    pub tokio_rt: Arc<tokio::runtime::Runtime>,
    pub registry: ModuleRegistry,
    pub store: Arc<dyn StateStore>,
    pub session_service: SessionService,
    pub mapping_service: MappingProfileService,
    pub batch_service: BatchService,
    pub autofill_service: AutofillService,
    pub history_service: HistoryService,
}

impl AppServices {
    /// Open SQLite WAL storage and assemble all `hssk-app` services for the desktop shell.
    pub fn open(
        settings: Settings,
        ui_settings: UiSettings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
    ) -> Result<Self, HsskError> {
        let db_path = settings.db_file()?;
        let store: Arc<dyn StateStore> = Arc::new(SqliteStore::open(&db_path)?);
        Ok(Self::with_store(settings, ui_settings, tokio_rt, store))
    }

    /// Construct [`AppServices`] over an explicit [`StateStore`] (useful for tests).
    pub fn with_store(
        settings: Settings,
        ui_settings: UiSettings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
        store: Arc<dyn StateStore>,
    ) -> Self {
        let registry = ModuleRegistry::with_builtin_modules();
        let session_service = SessionService::new(settings.clone());
        let mapping_service = MappingProfileService::new(settings.clone());
        let batch_service =
            BatchService::with_store(settings.clone(), registry.clone(), store.clone());
        let autofill_service = AutofillService::new(store.clone(), mapping_service.clone());
        let history_service = HistoryService::new(store.clone());

        Self {
            settings,
            ui_settings: Arc::new(Mutex::new(ui_settings)),
            tokio_rt,
            registry,
            store,
            session_service,
            mapping_service,
            batch_service,
            autofill_service,
            history_service,
        }
    }

    pub fn current_lang(&self) -> Language {
        self.ui_settings
            .lock()
            .map(|u| u.language)
            .unwrap_or_default()
    }

    pub fn save_ui_settings(&self) {
        if let Ok(ui) = self.ui_settings.lock()
            && let Err(err) = ui.save(&self.settings)
        {
            tracing::warn!(error = %err, "failed to save ui-settings.json");
        }
    }

    pub fn set_language(&self, lang: Language, cx: &mut gpui_kit::App) {
        if let Ok(mut ui) = self.ui_settings.lock() {
            ui.language = lang;
        }
        self.save_ui_settings();
        cx.set_menus(build_app_menus(lang));
    }

    /// Restore a valid persisted session if available; otherwise return `None`.
    pub fn restore_valid_session(&self) -> Option<WorkspaceSession> {
        let restored = self.session_service.restore_session();
        let token = restored.token?;
        if !token.is_valid(self.settings.token_exp_skew) {
            return None;
        }
        Some(WorkspaceSession::Authenticated {
            token,
            profile: restored.profile,
        })
    }
}

/// Active screen displayed by [`AppRootView`].
pub enum ActiveScreen<Terms: 'static, Login: 'static, Workspace: 'static> {
    Terms(Entity<Terms>),
    Login(Entity<Login>),
    Workspace(Entity<Workspace>),
}

/// Shared non-generic state used by [`AppRootView`].
pub struct AppRootState {
    pub services: AppServices,
    pub saved_session_before_switch: Option<WorkspaceSession>,
}

impl AppRootState {
    pub fn new(services: AppServices) -> Self {
        Self {
            services,
            saved_session_before_switch: None,
        }
    }

    pub fn record_window_geometry(&self, window: &Window) {
        if let Ok(mut ui) = self.services.ui_settings.lock() {
            if let WindowBounds::Windowed(bounds) = window.window_bounds() {
                ui.window.width = f32::from(bounds.size.width);
                ui.window.height = f32::from(bounds.size.height);
                ui.window.x = Some(f32::from(bounds.origin.x));
                ui.window.y = Some(f32::from(bounds.origin.y));
            }
            if ui.terms_accepted {
                let _ = ui.save(&self.services.settings);
            }
        }
    }
}

/// Generic root view container managing the active screen (`Terms` -> `Login` / `Workspace`)
/// and live OS appearance sync.
pub struct AppRootView<Terms: 'static, Login: 'static, Workspace: 'static> {
    pub state: AppRootState,
    pub screen: ActiveScreen<Terms, Login, Workspace>,
    pub screen_sub: Subscription,
    _appearance_sub: Subscription,
}

impl<Terms: 'static, Login: 'static, Workspace: 'static> AppRootView<Terms, Login, Workspace> {
    pub fn new(
        services: AppServices,
        screen: ActiveScreen<Terms, Login, Workspace>,
        screen_sub: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            sync_and_apply_hssk_theme(Some(window), cx);
        });
        Self {
            state: AppRootState::new(services),
            screen,
            screen_sub,
            _appearance_sub: appearance_sub,
        }
    }

    pub fn set_screen(
        &mut self,
        screen: ActiveScreen<Terms, Login, Workspace>,
        sub: Subscription,
        cx: &mut Context<Self>,
    ) {
        self.screen = screen;
        self.screen_sub = sub;
        cx.notify();
    }
}

impl<Terms, Login, Workspace> Render for AppRootView<Terms, Login, Workspace>
where
    Terms: Render,
    Login: Render,
    Workspace: Render,
{
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let child = match &self.screen {
            ActiveScreen::Terms(v) => v.clone().into_any_element(),
            ActiveScreen::Login(v) => v.clone().into_any_element(),
            ActiveScreen::Workspace(v) => v.clone().into_any_element(),
        };
        div()
            .size_full()
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                this.state.record_window_geometry(window);
                cx.quit();
            }))
            .child(child)
    }
}

/// Build standard HSSK main window bounds and titlebar options from persisted [`WindowGeometry`].
pub fn build_main_window_options(geom: WindowGeometry, version: &str) -> WindowOptions {
    let width = px(geom.width.max(960.0));
    let height = px(geom.height.max(660.0));
    let origin = match (geom.x, geom.y) {
        (Some(x), Some(y)) => Point { x: px(x), y: px(y) },
        _ => Point {
            x: px(100.0),
            y: px(80.0),
        },
    };
    let window_title = format!("HSSK Tools v{version}");
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: Size { width, height },
        })),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}
