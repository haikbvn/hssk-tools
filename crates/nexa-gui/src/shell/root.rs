use std::sync::{Arc, Mutex};

use gpui_kit::{
    Bounds, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Point,
    Render, Size, Styled as _, Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions,
    div, px,
};
use nexa_app::{AppRuntime, HistoryService, ToolManagementService, ToolRegistry};
use nexa_platform::config::AppSettings;
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_platform::ui_settings::{
    DEFAULT_UI_ZOOM, ThemePreference, UiSettings, WindowGeometry, clamp_ui_zoom, step_ui_zoom_in,
    step_ui_zoom_out,
};

use crate::shared::actions::{QuitApp, ZoomIn, ZoomOut, ZoomReset};
use crate::shared::theme::{apply_nexa_theme, apply_ui_zoom};
use crate::shell::menus::build_app_menus;
use crate::tools::GuiToolRegistry;

/// Shared application services and runtime handles owned by the GPUI shell.
#[derive(Clone)]
pub struct AppServices {
    pub settings: AppSettings,
    pub ui_settings: Arc<Mutex<UiSettings>>,
    pub tokio_rt: Arc<tokio::runtime::Runtime>,
    pub runtime: AppRuntime,
    pub gui_tools: GuiToolRegistry,
}

#[allow(dead_code)]
impl AppServices {
    /// Open SQLite WAL storage (`nexa.db`), initialize [`AppRuntime`], and assemble built-in GUI tools.
    pub fn open(
        settings: AppSettings,
        ui_settings: UiSettings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
    ) -> Result<Self, NexaError> {
        let runtime = AppRuntime::open(&settings)?;
        Ok(Self::with_runtime(runtime, ui_settings, tokio_rt))
    }

    /// Construct [`AppServices`] around an explicit [`AppRuntime`] (ideal for tests).
    pub fn with_runtime(
        runtime: AppRuntime,
        ui_settings: UiSettings,
        tokio_rt: Arc<tokio::runtime::Runtime>,
    ) -> Self {
        let settings = runtime.settings().clone();
        let gui_tools = Self::build_gui_tools();
        Self {
            settings,
            ui_settings: Arc::new(Mutex::new(ui_settings)),
            tokio_rt,
            runtime,
            gui_tools,
        }
    }

    /// Register all built-in GUI tool plugins in deterministic order.
    pub fn build_gui_tools() -> GuiToolRegistry {
        let mut registry = GuiToolRegistry::new();
        registry.register(Arc::new(crate::tools::hssk::HsskGuiToolPlugin::new()));
        registry
    }

    pub fn registry(&self) -> &ToolRegistry {
        self.runtime.registry()
    }

    pub fn tool_manager(&self) -> &ToolManagementService {
        self.runtime.tool_manager()
    }

    pub fn history_service(&self) -> &HistoryService {
        self.runtime.history()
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

    pub fn current_theme(&self) -> ThemePreference {
        self.ui_settings.lock().map(|u| u.theme).unwrap_or_default()
    }

    pub fn set_theme(
        &self,
        pref: ThemePreference,
        window: Option<&mut Window>,
        cx: &mut gpui_kit::App,
    ) {
        if let Ok(mut ui) = self.ui_settings.lock() {
            ui.theme = pref;
        }
        self.save_ui_settings();
        apply_nexa_theme(pref, self.current_ui_zoom(), window, cx);
    }

    pub fn current_ui_zoom(&self) -> f32 {
        self.ui_settings
            .lock()
            .map(|u| clamp_ui_zoom(u.ui_zoom))
            .unwrap_or(DEFAULT_UI_ZOOM)
    }

    pub fn set_ui_zoom(&self, zoom: f32, cx: &mut gpui_kit::App) {
        let clamped = clamp_ui_zoom(zoom);
        if let Ok(mut ui) = self.ui_settings.lock() {
            ui.ui_zoom = clamped;
        }
        self.save_ui_settings();
        apply_ui_zoom(clamped, cx);
    }

    pub fn zoom_in(&self, cx: &mut gpui_kit::App) {
        let next = step_ui_zoom_in(self.current_ui_zoom());
        self.set_ui_zoom(next, cx);
    }

    pub fn zoom_out(&self, cx: &mut gpui_kit::App) {
        let next = step_ui_zoom_out(self.current_ui_zoom());
        self.set_ui_zoom(next, cx);
    }

    pub fn zoom_reset(&self, cx: &mut gpui_kit::App) {
        self.set_ui_zoom(DEFAULT_UI_ZOOM, cx);
    }
}

/// Active root screen displayed by [`AppRootView`] (workspace-first: `Terms` -> `Workspace`).
pub enum ActiveScreen<Terms: 'static, Workspace: 'static> {
    Terms(Entity<Terms>),
    Workspace(Entity<Workspace>),
}

/// Shared non-generic state owned by [`AppRootView`].
pub struct AppRootState {
    pub services: AppServices,
}

impl AppRootState {
    pub fn new(services: AppServices) -> Self {
        Self { services }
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

/// Workspace capability required by [`AppRootView`] to enforce busy-run quit guards and state
/// persistence on `QuitApp` and window close.
pub trait QuitGuardWorkspace: Sized + 'static {
    fn is_busy(&self, cx: &gpui_kit::App) -> bool;
    fn cancel_all_for_close(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn persist_state(&self, cx: &gpui_kit::App);
}

/// Generic root view container managing the two workspace-first screens (`Terms` -> `Workspace`)
/// and live OS appearance sync.
pub struct AppRootView<Terms: 'static, Workspace: 'static> {
    pub state: AppRootState,
    pub screen: ActiveScreen<Terms, Workspace>,
    pub screen_sub: Subscription,
    _appearance_sub: Subscription,
}

impl<Terms: 'static, Workspace: 'static> AppRootView<Terms, Workspace> {
    pub fn new(
        services: AppServices,
        screen: ActiveScreen<Terms, Workspace>,
        screen_sub: Subscription,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Self {
        let services_for_appearance = services.clone();
        let appearance_sub = window.observe_window_appearance(move |window, cx| {
            let pref = services_for_appearance.current_theme();
            let ui_zoom = services_for_appearance.current_ui_zoom();
            apply_nexa_theme(pref, ui_zoom, Some(window), cx);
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
        screen: ActiveScreen<Terms, Workspace>,
        sub: Subscription,
        cx: &mut Context<Self>,
    ) {
        self.screen = screen;
        self.screen_sub = sub;
        cx.notify();
    }
}

impl<Terms: 'static, Workspace: QuitGuardWorkspace> AppRootView<Terms, Workspace> {
    /// Returns `true` if the application is safe to close (after persisting state and window
    /// geometry), or `false` after requesting active-job cancellation when the workspace is busy.
    pub fn try_close_or_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let ActiveScreen::Workspace(ref ws) = self.screen {
            if ws.read(cx).is_busy(cx) {
                ws.update(cx, |v, cx| v.cancel_all_for_close(window, cx));
                return false;
            }
            ws.read(cx).persist_state(cx);
        }
        self.state.record_window_geometry(window);
        true
    }
}

impl<Terms, Workspace> Render for AppRootView<Terms, Workspace>
where
    Terms: Render,
    Workspace: Render + QuitGuardWorkspace,
{
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let child = match &self.screen {
            ActiveScreen::Terms(v) => v.clone().into_any_element(),
            ActiveScreen::Workspace(v) => v.clone().into_any_element(),
        };
        div()
            .size_full()
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                if this.try_close_or_cancel(window, cx) {
                    cx.quit();
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _window, cx| {
                this.state.services.zoom_in(cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _window, cx| {
                this.state.services.zoom_out(cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _window, cx| {
                this.state.services.zoom_reset(cx);
            }))
            .child(child)
    }
}

/// Build standard Nexa main window bounds and titlebar options from persisted [`WindowGeometry`].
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
    let window_title = format!("Nexa v{version}");
    let titlebar = if cfg!(target_os = "macos") {
        TitlebarOptions {
            title: Some(window_title.into()),
            appears_transparent: true,
            traffic_light_position: Some(Point {
                x: px(14.0),
                y: px(12.0),
            }),
        }
    } else {
        TitlebarOptions {
            title: Some(window_title.into()),
            ..Default::default()
        }
    };

    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin,
            size: Size { width, height },
        })),
        window_min_size: Some(Size {
            width: px(960.0),
            height: px(660.0),
        }),
        titlebar: Some(titlebar),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_window_options_enforce_min_size_and_platform_titlebar() {
        let opts = build_main_window_options(
            WindowGeometry {
                width: 800.0,
                height: 500.0,
                x: Some(40.0),
                y: Some(60.0),
            },
            "2.0.0",
        );

        assert_eq!(
            opts.window_min_size,
            Some(Size {
                width: px(960.0),
                height: px(660.0),
            })
        );
        match opts.window_bounds {
            Some(WindowBounds::Windowed(bounds)) => {
                assert_eq!(bounds.size.width, px(960.0));
                assert_eq!(bounds.size.height, px(660.0));
                assert_eq!(bounds.origin.x, px(40.0));
                assert_eq!(bounds.origin.y, px(60.0));
            }
            other => panic!("expected windowed bounds, got {other:?}"),
        }

        let tb = opts.titlebar.expect("titlebar options present");
        assert_eq!(tb.title.as_deref(), Some("Nexa v2.0.0"));
        if cfg!(target_os = "macos") {
            assert!(tb.appears_transparent);
            assert_eq!(
                tb.traffic_light_position,
                Some(Point {
                    x: px(14.0),
                    y: px(12.0),
                })
            );
        } else {
            assert!(!tb.appears_transparent);
            assert!(tb.traffic_light_position.is_none());
        }
    }
}
