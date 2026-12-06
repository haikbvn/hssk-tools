#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod i18n;
mod shared;
mod shell;
mod tools;

use std::sync::Arc;

use gpui_kit::component::Root;
use gpui_kit::{AppContext as _, Context, Entity, Subscription, Window};
use nexa_platform::config::AppSettings;
use nexa_platform::lock::SingleInstanceLock;
use nexa_platform::logging::init_logging;
use nexa_platform::ui_settings::UiSettings;

use crate::i18n::{TextKey, tr};
use crate::shared::actions::bind_app_keys;
use crate::shared::assets::NexaAssets;
use crate::shared::theme::apply_nexa_theme;
use crate::shell::{
    ActiveScreen, AppRootView, AppServices, TermsEvent, TermsView, WorkspaceEvent,
    WorkspaceShellView, build_app_menus, build_main_window_options,
};

type NexaRootView = AppRootView<TermsView, WorkspaceShellView>;

fn build_terms_screen(
    services: AppServices,
    window: &mut Window,
    cx: &mut Context<NexaRootView>,
) -> (ActiveScreen<TermsView, WorkspaceShellView>, Subscription) {
    let lang = services.current_lang();
    let theme_pref = services.current_theme();
    let terms = cx.new(|cx| TermsView::new(lang, theme_pref, cx));
    let sub = cx.subscribe_in(
        &terms,
        window,
        move |root, _, ev: &TermsEvent, window, cx| match ev {
            TermsEvent::Accepted => {
                if let Ok(mut ui) = root.state.services.ui_settings.lock() {
                    ui.terms_accepted = true;
                }
                root.state.services.save_ui_settings();
                let (screen, next_sub) =
                    build_workspace_screen(root.state.services.clone(), window, cx);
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

fn build_workspace_screen(
    services: AppServices,
    window: &mut Window,
    cx: &mut Context<NexaRootView>,
) -> (ActiveScreen<TermsView, WorkspaceShellView>, Subscription) {
    let lang = services.current_lang();
    let ws = cx.new(|cx| WorkspaceShellView::new(lang, services, window, cx));
    let sub = cx.subscribe_in(
        &ws,
        window,
        move |root, _, ev: &WorkspaceEvent, window, cx| match ev {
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
    root: &Entity<NexaRootView>,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) -> bool {
    let busy = {
        let r = root.read(cx);
        match &r.screen {
            ActiveScreen::Workspace(ws) => ws.read(cx).is_busy(cx),
            ActiveScreen::Terms(_) => false,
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
            ws.read(cx).persist_state(cx);
        }
        r.state.record_window_geometry(window);
    });
    true
}

fn main() {
    let settings = AppSettings::from_env();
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
                    .set_title("Nexa")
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
                .set_title("Nexa")
                .set_description(err.to_string())
                .set_buttons(rfd::MessageButtons::Ok)
                .show();
            return;
        }
    };

    gpui_kit::application()
        .with_assets(NexaAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            apply_nexa_theme(initial_theme, initial_zoom, None, cx);
            bind_app_keys(cx);
            cx.set_menus(build_app_menus(initial_lang));

            let options = build_main_window_options(initial_geom, nexa_platform::crate_version());
            let services_for_win = services.clone();

            if let Err(err) = cx.open_window(options, move |window, cx| {
                apply_nexa_theme(initial_theme, initial_zoom, Some(window), cx);

                let root_view = cx.new(|cx| {
                    let (screen, sub) = if !terms_accepted {
                        build_terms_screen(services_for_win.clone(), window, cx)
                    } else {
                        build_workspace_screen(services_for_win.clone(), window, cx)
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
