use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, FocusHandle, FontWeight, IntoElement, ParentElement as _, Styled as _, Window, div,
    relative, rems,
};
use nexa_platform::events::Language;
use nexa_tool_hssk::{BatchMode, ExecutionMode, LiveConfirmation};

use crate::i18n::{TextKey, tr};
use crate::shared::components::{KeyValueItem, StatusBadge};
use crate::shared::theme::{SemanticTone, dialog_width, recessed_bg, surface_tint, tone_color};

/// Resolve the mode-specific danger button label key for [`open_confirm_production_dialog`].
pub fn confirm_button_key(mode: BatchMode) -> TextKey {
    match mode {
        BatchMode::Create => TextKey::BtnConfirmPushCreate,
        BatchMode::Update => TextKey::BtnConfirmPushUpdate,
        BatchMode::Delete => TextKey::BtnConfirmPushDelete,
    }
}

/// Logical action for [`ConfirmProductionPolicy`], unit-tested to ensure Cancel is always default.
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
#[allow(dead_code)]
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

/// Contextual metadata displayed inside the live confirmation modal so operators can
/// verify the exact action, file, row count, facility, pre-flight check state, and
/// retry-pending flag before committing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveConfirmContext {
    pub file_name: String,
    pub rows_to_process: Option<usize>,
    pub total_rows: Option<usize>,
    pub facility_label: Option<String>,
    pub validated: bool,
    pub invalid_rows: usize,
    pub dry_run_passed: bool,
    pub retry_pending: bool,
}

/// Action-specific dialog title naming the exact decision and object.
pub fn confirm_dialog_title(lang: Language, mode: BatchMode) -> &'static str {
    match (lang, mode) {
        (Language::Vi, BatchMode::Create) => "Tạo hồ sơ y tế trên HSSK?",
        (Language::Vi, BatchMode::Update) => "Cập nhật hồ sơ y tế trên HSSK?",
        (Language::Vi, BatchMode::Delete) => "Xoá vĩnh viễn hồ sơ y tế?",
        (Language::En, BatchMode::Create) => "Create live medical records?",
        (Language::En, BatchMode::Update) => "Update live medical records?",
        (Language::En, BatchMode::Delete) => "Permanently delete medical records?",
    }
}

/// Calm, specific 1-sentence scope & consequence summary for the confirmation body.
pub fn confirm_consequence_text(lang: Language, mode: BatchMode) -> &'static str {
    match (lang, mode) {
        (Language::Vi, BatchMode::Create) => {
            "Hồ sơ mới sẽ được tạo trực tiếp trên hososuckhoe.com.vn bằng tài khoản đang đăng nhập."
        }
        (Language::Vi, BatchMode::Update) => {
            "Hồ sơ hiện có trên hososuckhoe.com.vn sẽ được cập nhật theo dữ liệu trong tệp Excel này."
        }
        (Language::Vi, BatchMode::Delete) => {
            "Các hồ sơ khớp mã trong tệp sẽ bị xoá vĩnh viễn khỏi hososuckhoe.com.vn. Thao tác này không thể hoàn tác."
        }
        (Language::En, BatchMode::Create) => {
            "New medical records will be created directly on hososuckhoe.com.vn using your signed-in account."
        }
        (Language::En, BatchMode::Update) => {
            "Existing medical records on hososuckhoe.com.vn will be updated from this spreadsheet."
        }
        (Language::En, BatchMode::Delete) => {
            "Matching records will be permanently deleted from hososuckhoe.com.vn. This cannot be undone."
        }
    }
}

/// Mode label and semantic tone for the summary card's Action row.
pub fn confirm_mode_badge(lang: Language, mode: BatchMode) -> (&'static str, SemanticTone) {
    match mode {
        BatchMode::Create => (tr(lang, TextKey::ModeCreate), SemanticTone::Info),
        BatchMode::Update => (tr(lang, TextKey::ModeUpdate), SemanticTone::Warning),
        BatchMode::Delete => (
            match lang {
                Language::Vi => "Xoá vĩnh viễn",
                Language::En => "Permanent delete",
            },
            SemanticTone::Danger,
        ),
    }
}

/// Pre-flight check status label and semantic tone for the summary card.
pub fn confirm_check_badge(lang: Language, ctx: &LiveConfirmContext) -> (String, SemanticTone) {
    if ctx.invalid_rows > 0 {
        let text = match lang {
            Language::Vi => format!("Có {} dòng lỗi", ctx.invalid_rows),
            Language::En => format!("{} invalid row(s)", ctx.invalid_rows),
        };
        (text, SemanticTone::Danger)
    } else if ctx.dry_run_passed {
        (
            tr(lang, TextKey::ConfirmValDryRunPassed).to_string(),
            SemanticTone::Success,
        )
    } else if ctx.validated {
        let text = match lang {
            Language::Vi => "Đã kiểm tra · chưa chạy thử",
            Language::En => "Validated · no dry-run",
        };
        (text.to_string(), SemanticTone::Warning)
    } else {
        (
            tr(lang, TextKey::ConfirmValNotValidated).to_string(),
            SemanticTone::Warning,
        )
    }
}

/// Contextual pre-flight warnings rendered only when attention or recovery is needed.
pub fn confirm_preflight_warnings(
    lang: Language,
    mode: BatchMode,
    ctx: &LiveConfirmContext,
) -> Vec<(SemanticTone, String)> {
    let mut warnings = Vec::new();
    if ctx.invalid_rows > 0 {
        let text = match lang {
            Language::Vi => format!(
                "Phát hiện {} dòng không hợp lệ — các dòng này sẽ bị bỏ qua hoặc thất bại. Nên bấm Hủy để sửa file Excel trước.",
                ctx.invalid_rows
            ),
            Language::En => format!(
                "Validation found {} invalid row(s) — those rows will fail. Consider canceling to fix the spreadsheet first.",
                ctx.invalid_rows
            ),
        };
        warnings.push((SemanticTone::Danger, text));
    } else if !ctx.validated {
        let text = match lang {
            Language::Vi => {
                "Tệp này chưa được kiểm tra ngoại tuyến. Khuyên dùng Kiểm tra và Chạy thử trước khi gửi thật."
            }
            Language::En => {
                "This file has not been validated yet. Running validation and a dry-run first is recommended."
            }
        };
        warnings.push((SemanticTone::Warning, text.to_string()));
    } else if !ctx.dry_run_passed {
        let text = match lang {
            Language::Vi => {
                "Chưa có lượt Chạy thử đạt cho tệp này. Chạy thử giúp kiểm tra khớp bệnh nhân mà không ghi dữ liệu thật."
            }
            Language::En => {
                "No dry-run has passed for this file yet. A dry-run checks patient matching without writing live records."
            }
        };
        warnings.push((SemanticTone::Info, text.to_string()));
    }

    if mode == BatchMode::Create && ctx.retry_pending {
        let text = match lang {
            Language::Vi => {
                "Đang bật 'Gửi lại dòng chờ xác minh'. Hãy chắc chắn trên hososuckhoe.com.vn rằng các hồ sơ này chưa tồn tại để tránh tạo trùng."
            }
            Language::En => {
                "'Retry pending verification' is enabled. Confirm on hososuckhoe.com.vn that those records do not already exist to avoid duplicates."
            }
        };
        warnings.push((SemanticTone::Warning, text.to_string()));
    }

    warnings
}

/// Format the planned row count value and muted flag for the summary card.
pub fn format_confirm_rows_value(lang: Language, ctx: &LiveConfirmContext) -> (String, bool) {
    match (ctx.rows_to_process, ctx.total_rows) {
        (Some(n), Some(total)) if n < total => {
            let text = match lang {
                Language::Vi => format!("{n} / {total} dòng (đang giới hạn)"),
                Language::En => format!("{n} of {total} rows (limited)"),
            };
            (text, false)
        }
        (Some(n), _) | (None, Some(n)) => {
            let text = match lang {
                Language::Vi => format!("{n} dòng"),
                Language::En => {
                    if n == 1 {
                        "1 row".to_string()
                    } else {
                        format!("{n} rows")
                    }
                }
            };
            (text, false)
        }
        (None, None) => ("—".to_string(), true),
    }
}

/// Format the explicit danger button label with row count when known.
pub fn format_confirm_button_label(
    lang: Language,
    mode: BatchMode,
    rows_to_process: Option<usize>,
) -> String {
    let Some(n) = rows_to_process.filter(|&n| n > 0) else {
        return tr(lang, confirm_button_key(mode)).to_string();
    };
    match (lang, mode) {
        (Language::Vi, BatchMode::Create) => format!("Tạo {n} hồ sơ thật"),
        (Language::Vi, BatchMode::Update) => format!("Cập nhật {n} hồ sơ"),
        (Language::Vi, BatchMode::Delete) => format!("Xoá {n} hồ sơ"),
        (Language::En, BatchMode::Create) => {
            if n == 1 {
                "Create 1 live record".to_string()
            } else {
                format!("Create {n} live records")
            }
        }
        (Language::En, BatchMode::Update) => {
            if n == 1 {
                "Update 1 live record".to_string()
            } else {
                format!("Update {n} live records")
            }
        }
        (Language::En, BatchMode::Delete) => {
            if n == 1 {
                "Delete 1 live record".to_string()
            } else {
                format!("Delete {n} live records")
            }
        }
    }
}

/// Format [`LiveConfirmContext`] into 4 labeled [`KeyValueItem`] entries.
#[allow(dead_code)]
pub fn format_confirm_context_items(lang: Language, ctx: &LiveConfirmContext) -> Vec<KeyValueItem> {
    let file_item = if ctx.file_name.trim().is_empty() {
        KeyValueItem::new(tr(lang, TextKey::ConfirmLblFile), "—").muted(true)
    } else {
        KeyValueItem::new(tr(lang, TextKey::ConfirmLblFile), ctx.file_name.clone())
    };

    let (rows_val, rows_muted) = format_confirm_rows_value(lang, ctx);
    let rows_item =
        KeyValueItem::new(tr(lang, TextKey::ConfirmLblRows), rows_val).muted(rows_muted);

    let facility_item = match ctx.facility_label.as_deref().map(str::trim) {
        Some(label) if !label.is_empty() => {
            KeyValueItem::new(tr(lang, TextKey::ConfirmLblFacility), label.to_string())
        }
        _ => KeyValueItem::new(tr(lang, TextKey::ConfirmLblFacility), "—").muted(true),
    };

    let (check_val, _) = confirm_check_badge(lang, ctx);
    let check_muted = ctx.invalid_rows == 0 && !ctx.dry_run_passed && !ctx.validated;
    let check_item =
        KeyValueItem::new(tr(lang, TextKey::ConfirmLblCheck), check_val).muted(check_muted);

    vec![file_item, rows_item, facility_item, check_item]
}

/// Open the modal Production confirmation dialog with initial focus locked onto **Cancel**.
///
/// Stray `Enter` or `Esc` never fires a live push — confirmation requires an explicit click
/// (or explicit Tab + Enter onto the danger Confirm button), which constructs
/// [`ExecutionMode::Live`] strictly inside the confirm click handler.
pub fn open_confirm_production_dialog(
    lang: Language,
    mode: BatchMode,
    ctx: LiveConfirmContext,
    on_confirm: impl Fn(ExecutionMode, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }

    let policy = ConfirmProductionPolicy::default();
    let cancel_focus: FocusHandle = cx.focus_handle().tab_stop(true);
    let initial_focus = Rc::new(Cell::new(true));
    let on_confirm = Rc::new(on_confirm);

    let title = confirm_dialog_title(lang, mode);
    let consequence = confirm_consequence_text(lang, mode);
    let (mode_label, mode_tone) = confirm_mode_badge(lang, mode);
    let (check_label, check_tone) = confirm_check_badge(lang, &ctx);
    let (rows_val, rows_muted) = format_confirm_rows_value(lang, &ctx);
    let file_display = if ctx.file_name.trim().is_empty() {
        ("—".to_string(), true)
    } else {
        (ctx.file_name.clone(), false)
    };
    let facility_display = match ctx.facility_label.as_deref().map(str::trim) {
        Some(s) if !s.is_empty() => (s.to_string(), false),
        _ => ("—".to_string(), true),
    };
    let warnings = confirm_preflight_warnings(lang, mode, &ctx);
    let confirm_btn_label = format_confirm_button_label(lang, mode, ctx.rows_to_process);
    let action_label = match lang {
        Language::Vi => "Thao tác",
        Language::En => "Action",
    };

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) && policy.initial_focus == ConfirmAction::Cancel {
            cancel_focus.focus(window, cx);
        }

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let radius = theme.radius_tokens();
        let recessed = recessed_bg(theme);
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let mono_font = theme.mono_font_family.clone();
        let on_confirm_click = on_confirm.clone();
        let cancel_focus_btn = cancel_focus.clone();

        let lead_el = if mode == BatchMode::Delete {
            h_flex()
                .items_start()
                .gap_3()
                .p_3p5()
                .rounded(radius.lg)
                .border_1()
                .border_color(theme.danger.alpha(0.32))
                .bg(surface_tint(theme.danger, is_dark))
                .child(
                    div()
                        .size_7()
                        .rounded(radius.md)
                        .bg(theme.danger.alpha(if is_dark { 0.20 } else { 0.14 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .child(
                            Icon::new(IconName::Trash)
                                .with_size(Size::Small)
                                .text_color(theme.danger),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_sm()
                        .line_height(relative(1.5))
                        .text_color(fg)
                        .child(consequence),
                )
                .into_any_element()
        } else {
            div()
                .w_full()
                .whitespace_normal()
                .text_sm()
                .line_height(relative(1.5))
                .text_color(fg)
                .child(consequence)
                .into_any_element()
        };

        let make_row = |label: &'static str, has_border: bool, value_el: gpui_kit::AnyElement| {
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .px_3p5()
                .py_2()
                .when(has_border, |el| el.border_b_1().border_color(border))
                .child(
                    div()
                        .w(rems(8.5))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value_el))
        };

        let summary_card = v_flex()
            .w_full()
            .rounded(radius.lg)
            .border_1()
            .border_color(border)
            .bg(recessed)
            .child(make_row(
                action_label,
                true,
                StatusBadge::new(mode_label, mode_tone)
                    .dot()
                    .into_any_element(),
            ))
            .child(make_row(
                tr(lang, TextKey::ConfirmLblFile),
                true,
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if file_display.1 { muted_fg } else { fg })
                    .child(file_display.0.clone())
                    .into_any_element(),
            ))
            .child(make_row(
                tr(lang, TextKey::ConfirmLblRows),
                true,
                div()
                    .w_full()
                    .whitespace_normal()
                    .font_family(mono_font.clone())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if rows_muted { muted_fg } else { fg })
                    .child(rows_val.clone())
                    .into_any_element(),
            ))
            .child(make_row(
                tr(lang, TextKey::ConfirmLblFacility),
                true,
                div()
                    .w_full()
                    .whitespace_normal()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if facility_display.1 { muted_fg } else { fg })
                    .child(facility_display.0.clone())
                    .into_any_element(),
            ))
            .child(make_row(
                tr(lang, TextKey::ConfirmLblCheck),
                false,
                StatusBadge::new(check_label.clone(), check_tone)
                    .dot()
                    .into_any_element(),
            ));

        dialog
            .title(title)
            .width(dialog_width(520.0, window))
            .centered()
            .close_button(false)
            .overlay_closable(false)
            .keyboard(policy.on_escape() == ConfirmAction::Cancel)
            // Block any stray dialog-level Confirm action (e.g. Enter before focus settles).
            .on_ok(move |_, _, _| policy.on_stray_enter() == ConfirmAction::Confirm)
            .child(v_flex().gap_3().child(lead_el).child(summary_card).when(
                !warnings.is_empty(),
                |col| {
                    col.children(warnings.iter().map(|(tone, text)| {
                        let c = tone_color(theme, *tone);
                        let icon = match tone {
                            SemanticTone::Danger => IconName::CircleAlert,
                            SemanticTone::Info => IconName::Info,
                            _ => IconName::TriangleAlert,
                        };
                        h_flex()
                            .items_start()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(radius.md)
                            .border_1()
                            .border_color(c.alpha(0.35))
                            .bg(surface_tint(c, is_dark))
                            .child(
                                div()
                                    .mt_0p5()
                                    .flex_shrink_0()
                                    .child(Icon::new(icon).with_size(Size::XSmall).text_color(c)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_xs()
                                    .line_height(relative(1.45))
                                    .text_color(fg)
                                    .child(text.clone()),
                            )
                    }))
                },
            ))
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
                            .icon(if mode == BatchMode::Delete {
                                IconName::Trash
                            } else {
                                IconName::TriangleAlert
                            })
                            .label(confirm_btn_label.clone())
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

    #[test]
    fn confirm_button_key_matches_batch_mode() {
        assert_eq!(
            confirm_button_key(BatchMode::Create),
            TextKey::BtnConfirmPushCreate
        );
        assert_eq!(
            confirm_button_key(BatchMode::Update),
            TextKey::BtnConfirmPushUpdate
        );
        assert_eq!(
            confirm_button_key(BatchMode::Delete),
            TextKey::BtnConfirmPushDelete
        );
    }

    #[test]
    fn format_confirm_context_items_formats_all_fields_and_check_states() {
        let dry_run_ctx = LiveConfirmContext {
            file_name: "ksk_thang10.xlsx".into(),
            rows_to_process: Some(5),
            total_rows: Some(120),
            facility_label: Some("BV Đa khoa A (20045)".into()),
            validated: true,
            invalid_rows: 0,
            dry_run_passed: true,
            retry_pending: false,
        };
        let vi_items = format_confirm_context_items(Language::Vi, &dry_run_ctx);
        assert_eq!(vi_items.len(), 4);
        assert_eq!(vi_items[0].value.as_ref(), "ksk_thang10.xlsx");
        assert_eq!(vi_items[1].value.as_ref(), "5 / 120 dòng (đang giới hạn)");
        assert_eq!(vi_items[2].value.as_ref(), "BV Đa khoa A (20045)");
        assert_eq!(
            vi_items[3].value.as_ref(),
            tr(Language::Vi, TextKey::ConfirmValDryRunPassed)
        );
        assert!(!vi_items[3].muted);

        let en_items = format_confirm_context_items(Language::En, &dry_run_ctx);
        assert_eq!(en_items[1].value.as_ref(), "5 of 120 rows (limited)");
        assert_eq!(
            en_items[3].value.as_ref(),
            tr(Language::En, TextKey::ConfirmValDryRunPassed)
        );

        let validated_only = LiveConfirmContext {
            file_name: "all.xlsx".into(),
            rows_to_process: Some(1),
            total_rows: Some(1),
            facility_label: None,
            validated: true,
            invalid_rows: 0,
            dry_run_passed: false,
            retry_pending: false,
        };
        let en_val = format_confirm_context_items(Language::En, &validated_only);
        assert_eq!(en_val[1].value.as_ref(), "1 row");
        assert_eq!(en_val[2].value.as_ref(), "—");
        assert!(en_val[2].muted);
        assert_eq!(en_val[3].value.as_ref(), "Validated · no dry-run");

        let unvalidated = LiveConfirmContext {
            file_name: "".into(),
            rows_to_process: None,
            total_rows: None,
            facility_label: Some("   ".into()),
            validated: false,
            invalid_rows: 0,
            dry_run_passed: false,
            retry_pending: false,
        };
        let vi_unval = format_confirm_context_items(Language::Vi, &unvalidated);
        assert_eq!(vi_unval[0].value.as_ref(), "—");
        assert!(vi_unval[0].muted);
        assert_eq!(vi_unval[1].value.as_ref(), "—");
        assert!(vi_unval[1].muted);
        assert_eq!(vi_unval[2].value.as_ref(), "—");
        assert!(vi_unval[2].muted);
        assert_eq!(
            vi_unval[3].value.as_ref(),
            tr(Language::Vi, TextKey::ConfirmValNotValidated)
        );
        assert!(vi_unval[3].muted);

        let with_errors = LiveConfirmContext {
            file_name: "bad.xlsx".into(),
            rows_to_process: Some(10),
            total_rows: Some(10),
            facility_label: Some("CSYT 1".into()),
            validated: false,
            invalid_rows: 3,
            dry_run_passed: true,
            retry_pending: false,
        };
        let vi_err = format_confirm_context_items(Language::Vi, &with_errors);
        assert!(vi_err[3].value.as_ref().contains("3"));
        let en_err = format_confirm_context_items(Language::En, &with_errors);
        assert_eq!(en_err[3].value.as_ref(), "3 invalid row(s)");
    }

    #[test]
    fn confirm_dialog_titles_consequences_and_mode_badges_are_specific() {
        for lang in [Language::Vi, Language::En] {
            let t_create = confirm_dialog_title(lang, BatchMode::Create);
            let t_update = confirm_dialog_title(lang, BatchMode::Update);
            let t_delete = confirm_dialog_title(lang, BatchMode::Delete);
            assert_ne!(t_create, t_update);
            assert_ne!(t_update, t_delete);
            assert!(!confirm_consequence_text(lang, BatchMode::Create).is_empty());
            assert!(!confirm_consequence_text(lang, BatchMode::Update).is_empty());
            assert!(!confirm_consequence_text(lang, BatchMode::Delete).is_empty());
        }
        assert_eq!(
            confirm_mode_badge(Language::En, BatchMode::Create).1,
            SemanticTone::Info
        );
        assert_eq!(
            confirm_mode_badge(Language::En, BatchMode::Update).1,
            SemanticTone::Warning
        );
        assert_eq!(
            confirm_mode_badge(Language::En, BatchMode::Delete).1,
            SemanticTone::Danger
        );
    }

    #[test]
    fn confirm_check_badge_and_preflight_warnings_cover_all_states() {
        let clean_dry = LiveConfirmContext {
            file_name: "ok.xlsx".into(),
            rows_to_process: Some(25),
            total_rows: Some(25),
            facility_label: Some("CSYT 1".into()),
            validated: true,
            invalid_rows: 0,
            dry_run_passed: true,
            retry_pending: false,
        };
        assert_eq!(
            confirm_check_badge(Language::En, &clean_dry).1,
            SemanticTone::Success
        );
        assert!(confirm_preflight_warnings(Language::En, BatchMode::Create, &clean_dry).is_empty());

        let with_retry = LiveConfirmContext {
            retry_pending: true,
            ..clean_dry.clone()
        };
        let create_warns = confirm_preflight_warnings(Language::Vi, BatchMode::Create, &with_retry);
        assert_eq!(create_warns.len(), 1);
        assert_eq!(create_warns[0].0, SemanticTone::Warning);
        assert!(
            confirm_preflight_warnings(Language::Vi, BatchMode::Update, &with_retry).is_empty()
        );

        let no_dry = LiveConfirmContext {
            dry_run_passed: false,
            ..clean_dry.clone()
        };
        assert_eq!(
            confirm_check_badge(Language::En, &no_dry).1,
            SemanticTone::Warning
        );
        let no_dry_warns = confirm_preflight_warnings(Language::En, BatchMode::Create, &no_dry);
        assert_eq!(no_dry_warns.len(), 1);
        assert_eq!(no_dry_warns[0].0, SemanticTone::Info);

        let unval = LiveConfirmContext {
            validated: false,
            dry_run_passed: false,
            ..clean_dry.clone()
        };
        let unval_warns = confirm_preflight_warnings(Language::En, BatchMode::Create, &unval);
        assert_eq!(unval_warns.len(), 1);
        assert_eq!(unval_warns[0].0, SemanticTone::Warning);

        let bad = LiveConfirmContext {
            invalid_rows: 4,
            ..clean_dry
        };
        assert_eq!(
            confirm_check_badge(Language::En, &bad).1,
            SemanticTone::Danger
        );
        let bad_warns = confirm_preflight_warnings(Language::En, BatchMode::Create, &bad);
        assert_eq!(bad_warns.len(), 1);
        assert_eq!(bad_warns[0].0, SemanticTone::Danger);
    }

    #[test]
    fn format_confirm_button_label_includes_row_count_when_known() {
        assert_eq!(
            format_confirm_button_label(Language::Vi, BatchMode::Create, Some(12)),
            "Tạo 12 hồ sơ thật"
        );
        assert_eq!(
            format_confirm_button_label(Language::Vi, BatchMode::Update, Some(3)),
            "Cập nhật 3 hồ sơ"
        );
        assert_eq!(
            format_confirm_button_label(Language::Vi, BatchMode::Delete, Some(5)),
            "Xoá 5 hồ sơ"
        );
        assert_eq!(
            format_confirm_button_label(Language::En, BatchMode::Create, Some(1)),
            "Create 1 live record"
        );
        assert_eq!(
            format_confirm_button_label(Language::En, BatchMode::Delete, Some(4)),
            "Delete 4 live records"
        );
        assert_eq!(
            format_confirm_button_label(Language::En, BatchMode::Create, None),
            tr(Language::En, TextKey::BtnConfirmPushCreate)
        );
        assert_eq!(
            format_confirm_button_label(Language::Vi, BatchMode::Delete, Some(0)),
            tr(Language::Vi, TextKey::BtnConfirmPushDelete)
        );
    }
}
