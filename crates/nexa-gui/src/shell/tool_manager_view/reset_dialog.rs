use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    relative,
};
use nexa_app::ManagedToolSnapshot;
use nexa_platform::events::Language;
use nexa_sdk::AuthRequirement;

use crate::i18n::{TextKey, tr};
use crate::shared::theme::{dialog_width, recessed_bg};

use super::{ToolManagerEvent, ToolManagerView};

struct ResetConfirmState {
    lang: Language,
    body: String,
    preserved_note: String,
    has_provider_auth: bool,
    clear_session: bool,
}

impl Render for ResetConfirmState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .line_height(relative(1.45))
                    .text_color(theme.foreground)
                    .child(self.body.clone()),
            )
            .child(
                div()
                    .p_2p5()
                    .rounded(theme.radius_tokens().md)
                    .border_1()
                    .border_color(theme.border)
                    .bg(recessed_bg(theme))
                    .text_xs()
                    .line_height(relative(1.45))
                    .text_color(theme.muted_foreground)
                    .child(self.preserved_note.clone()),
            )
            .when(self.has_provider_auth, |col| {
                col.child(
                    Checkbox::new("tool-mgr-reset-session")
                        .label(tr(lang, TextKey::ToolMgrResetChkSession))
                        .checked(self.clear_session)
                        .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                            this.clear_session = *checked;
                            cx.notify();
                        })),
                )
            })
    }
}

impl ToolManagerView {
    pub(super) fn open_reset_confirmation(
        &mut self,
        snap: &ManagedToolSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let lang = self.lang;
        let tool_id = snap.id().to_string();
        let tool_name = snap.display_name.clone();
        let has_provider_auth = matches!(snap.auth(), AuthRequirement::Provider { .. });
        let title = match lang {
            Language::Vi => format!("Đặt lại tuỳ chọn {tool_name}?"),
            Language::En => format!("Reset {tool_name} preferences?"),
        };

        let dlg_state = cx.new(|_| ResetConfirmState {
            lang,
            body: tr(lang, TextKey::ToolMgrResetDlgBody).to_string(),
            preserved_note: tr(lang, TextKey::ToolMgrResetDlgPreservedNote).to_string(),
            has_provider_auth,
            clear_session: false,
        });

        let view_weak = cx.entity().downgrade();
        let cancel_focus = cx.focus_handle().tab_stop(true);
        let initial_focus = std::rc::Rc::new(std::cell::Cell::new(true));

        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                cancel_focus.focus(window, cx);
            }
            let focus_no = cancel_focus.clone();
            let dlg_for_reset = dlg_state.clone();
            let view_for_reset = view_weak.clone();
            let tid_for_reset = tool_id.clone();

            dialog
                .title(title.clone())
                // Documented API exception: Dialog::width requires Pixels.
                .width(dialog_width(460.0, window))
                .centered()
                .overlay_closable(false)
                .close_button(false)
                .keyboard(true)
                .on_ok(move |_, _, _| false)
                .child(dlg_state.clone())
                .footer(
                    DialogFooter::new()
                        .child(
                            Button::new("tool-mgr-reset-cancel")
                                .secondary()
                                .track_focus(&focus_no)
                                .label(tr(lang, TextKey::BtnCancel))
                                .on_click(|_, window, cx| {
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("tool-mgr-reset-confirm")
                                .danger()
                                .icon(IconName::RotateCcw)
                                .label(tr(lang, TextKey::ToolMgrResetBtnConfirm))
                                .on_click(move |_, window, cx| {
                                    let clear_session = dlg_for_reset.read(cx).clear_session;
                                    window.close_dialog(cx);
                                    let _ = view_for_reset.update(cx, |_, cx| {
                                        cx.emit(ToolManagerEvent::ResetPreferences {
                                            tool_id: tid_for_reset.clone(),
                                            clear_session,
                                        });
                                    });
                                }),
                        ),
                )
        });
    }
}
