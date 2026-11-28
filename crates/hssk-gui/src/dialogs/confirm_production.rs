use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{App, FocusHandle, ParentElement as _, Styled as _, Window, div, px};
use hssk_app::{BatchMode, ExecutionMode, LiveConfirmation};
use hssk_platform::events::Language;

use crate::app::theme::surface_tint;
use crate::i18n::{TextKey, tr};

/// Logical action for [`ConfirmProductionState`], unit-tested to ensure Cancel is always default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAction {
    Cancel,
    Confirm,
}

/// Pure focus/keyboard safety policy for the Production confirmation dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfirmProductionPolicy {
    pub initial_focus: ConfirmAction,
}

impl Default for ConfirmProductionPolicy {
    fn default() -> Self {
        Self {
            initial_focus: ConfirmAction::Cancel,
        }
    }
}

impl ConfirmProductionPolicy {
    /// Resolve what an accidental `Enter` or `Esc` does on initial open.
    pub fn on_stray_enter(&self) -> ConfirmAction {
        self.initial_focus
    }

    pub fn on_escape(&self) -> ConfirmAction {
        ConfirmAction::Cancel
    }
}

/// Build the mode-specific production confirmation prompt, prepending unvalidated / error nudges.
pub fn build_confirm_message(
    lang: Language,
    mode: BatchMode,
    validated_current_file: bool,
    validation_invalid_rows: usize,
) -> String {
    let base = match mode {
        BatchMode::Create => tr(lang, TextKey::MsgConfirmPushCreate),
        BatchMode::Update => tr(lang, TextKey::MsgConfirmPushUpdate),
        BatchMode::Delete => tr(lang, TextKey::MsgConfirmPushDelete),
    };

    if !validated_current_file {
        format!("{}{base}", tr(lang, TextKey::MsgNotValidatedWarn))
    } else if validation_invalid_rows > 0 {
        let warn = match lang {
            Language::Vi => format!(
                "⚠ Kiểm tra phát hiện {validation_invalid_rows} hàng không hợp lệ — các hàng đó sẽ thất bại.\n\n"
            ),
            Language::En => format!(
                "⚠ Validation found {validation_invalid_rows} invalid row(s) — those rows will fail.\n\n"
            ),
        };
        format!("{warn}{base}")
    } else {
        base.to_string()
    }
}

/// Open the modal Production confirmation dialog with initial focus locked onto **Cancel**.
///
/// Stray `Enter` or `Esc` never fires a live push — confirmation requires an explicit click
/// (or explicit Tab + Enter onto the danger Confirm button), which constructs
/// [`ExecutionMode::Live`] strictly inside the confirm click handler.
pub fn open_confirm_production_dialog(
    lang: Language,
    message: String,
    on_confirm: impl Fn(ExecutionMode, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let policy = ConfirmProductionPolicy::default();
    let cancel_focus: FocusHandle = cx.focus_handle().tab_stop(true);
    let initial_focus = Rc::new(Cell::new(true));
    let on_confirm = Rc::new(on_confirm);

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) && policy.initial_focus == ConfirmAction::Cancel {
            cancel_focus.focus(window, cx);
        }

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let on_confirm_click = on_confirm.clone();
        let cancel_focus_btn = cancel_focus.clone();

        dialog
            .title(tr(lang, TextKey::DlgConfirmPushTitle))
            .width(px(480.0))
            .centered()
            .overlay_closable(false)
            .keyboard(policy.on_escape() == ConfirmAction::Cancel)
            // Block any stray dialog-level Confirm action (e.g. Enter before focus settles).
            .on_ok(move |_, _, _| policy.on_stray_enter() == ConfirmAction::Confirm)
            .child(
                h_flex()
                    .items_start()
                    .gap(px(12.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme.danger.alpha(0.35))
                    .bg(surface_tint(theme.danger, is_dark))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .with_size(Size::Medium)
                            .text_color(theme.danger),
                    )
                    .child(
                        v_flex().flex_1().child(
                            div()
                                .text_sm()
                                .line_height(px(21.0))
                                .text_color(theme.foreground)
                                .child(message.clone()),
                        ),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("confirm-prod-cancel")
                            .secondary()
                            .track_focus(&cancel_focus_btn)
                            .label(tr(lang, TextKey::BtnCancel))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("confirm-prod-ok")
                            .danger()
                            .icon(IconName::TriangleAlert)
                            .label(tr(lang, TextKey::BtnConfirmPush))
                            .on_click(move |_, window, cx| {
                                let mode = ExecutionMode::Live(
                                    LiveConfirmation::from_gui_modal_confirmed(),
                                );
                                window.close_dialog(cx);
                                on_confirm_click(mode, window, cx);
                            }),
                    ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_policy_focuses_cancel_so_stray_enter_or_escape_never_pushes() {
        let policy = ConfirmProductionPolicy::default();
        assert_eq!(policy.initial_focus, ConfirmAction::Cancel);
        assert_eq!(policy.on_stray_enter(), ConfirmAction::Cancel);
        assert_eq!(policy.on_escape(), ConfirmAction::Cancel);
    }

    #[test]
    fn confirm_message_prepends_unvalidated_and_error_nudges() {
        let unvalidated_vi = build_confirm_message(Language::Vi, BatchMode::Create, false, 0);
        assert!(unvalidated_vi.contains("chưa được kiểm tra"));
        assert!(unvalidated_vi.contains("TẠO hồ sơ y tế THẬT"));

        let errors_en = build_confirm_message(Language::En, BatchMode::Delete, true, 4);
        assert!(errors_en.contains("4 invalid row(s)"));
        assert!(errors_en.contains("PERMANENTLY DELETE"));

        let clean_update = build_confirm_message(Language::En, BatchMode::Update, true, 0);
        assert!(!clean_update.contains("not been validated"));
        assert!(clean_update.contains("UPDATE LIVE"));
    }
}
