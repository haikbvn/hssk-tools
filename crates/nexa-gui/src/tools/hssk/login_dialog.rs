use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, AppContext as _, Entity, ParentElement as _, Window, px};
use nexa_platform::events::Language;
use nexa_tool_hssk::{HSSK_TOOL_ID, HsskUiSettings};

use crate::i18n::{TextKey, tr};
use crate::shell::root::AppServices;
use crate::tools::hssk::controllers::HsskSessionController;
use crate::tools::hssk::login_view::{HsskLoginEvent, HsskLoginMode, HsskLoginView};
use crate::tools::{ShellEventSink, ToolShellEvent};

/// Open the on-demand modal HSSK 2-step sign-in / account-switch dialog.
///
/// Constructs `Entity<HsskLoginView>` **outside** `window.open_dialog(...)` so dialog
/// rebuilds never reset `InputState`s, guards initial focus with `Rc<Cell<bool>>`,
/// toggles `.keyboard(!busy).overlay_closable(!busy)` dynamically while an auth request is
/// in flight, and zeroizes ephemeral credentials on cancel/close without clobbering any
/// existing [`SessionState::Authenticated`](super::controllers::SessionState::Authenticated).
pub fn open_hssk_login_dialog(
    mode: HsskLoginMode,
    lang: Language,
    services: AppServices,
    session: Entity<HsskSessionController>,
    emit: ShellEventSink,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if window.has_active_dialog(cx) {
        return false;
    }

    let last_username = services.ui_settings.lock().ok().and_then(|ui| {
        ui.get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
            .last_username
    });

    let services_finish = services.clone();
    let emit_finish = emit.clone();
    let on_finished = Rc::new(
        move |event: HsskLoginEvent, window: &mut Window, cx: &mut App| match event {
            HsskLoginEvent::Completed { username } => {
                if let Ok(mut ui) = services_finish.ui_settings.lock() {
                    let mut hssk_ui: HsskUiSettings = ui.get_tool_settings(HSSK_TOOL_ID);
                    if !username.trim().is_empty() {
                        hssk_ui.last_username = Some(username);
                    }
                    let _ = ui.set_tool_settings(HSSK_TOOL_ID, &hssk_ui);
                }
                services_finish.save_ui_settings();
                window.close_dialog(cx);
                emit_finish(ToolShellEvent::StateChanged, window, cx);
            }
            HsskLoginEvent::Cancelled => {
                window.close_dialog(cx);
            }
        },
    );

    // Construct the retained login view entity OUTSIDE the open_dialog builder closure so
    // dialog layer rebuilds preserve InputState values, cursor positions, and OTP step.
    let login_view = cx.new(|cx| {
        HsskLoginView::new(
            mode,
            lang,
            last_username.as_deref(),
            session.clone(),
            Some(on_finished),
            window,
            cx,
        )
    });

    let title = match mode {
        HsskLoginMode::SignIn => tr(lang, TextKey::HsskLoginDialogTitle),
        HsskLoginMode::SwitchAccount => tr(lang, TextKey::HsskSwitchAccountDialogTitle),
    };
    let initial_focus = Rc::new(Cell::new(true));

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            login_view.update(cx, |view, cx| view.focus_initial_input(window, cx));
        }

        let busy = session.read(cx).is_busy();
        let session_cancel = session.clone();
        let login_view_close = login_view.clone();

        dialog
            .title(title)
            // Documented API exception: Dialog::width takes Pixels.
            .width(px(680.0))
            .centered()
            .keyboard(!busy)
            .overlay_closable(!busy)
            .close_button(!busy)
            // Prevent single-line Input Enter propagation from triggering Dialog's default Confirm close.
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, _, cx| !session_cancel.read(cx).is_busy())
            .on_close(move |_, window, cx| {
                login_view_close.update(cx, |view, cx| {
                    view.clean_ephemeral_inputs_and_secrets(window, cx);
                });
            })
            .child(login_view.clone())
    });

    true
}
