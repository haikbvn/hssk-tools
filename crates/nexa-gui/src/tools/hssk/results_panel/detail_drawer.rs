use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::table::DataTable;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div, relative, rems,
};

use crate::i18n::{TextKey, tr};
use crate::shared::components::{KeyValueGrid, KeyValueItem, StatusBadge};
use crate::shared::theme::{recessed_bg, scaled_px, surface_tint};

use super::ResultsPanel;
use super::model::{ResultsPanelEvent, RowDetail, status_guidance_hint};

impl ResultsPanel {
    pub(super) fn render_inspector(
        &self,
        detail: RowDetail,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let id_display = if detail.identifier.is_empty() {
            "—".to_string()
        } else {
            detail.identifier.clone()
        };
        let pid_display = if detail.patient_id.is_empty() {
            "—".to_string()
        } else {
            detail.patient_id.clone()
        };
        let rid_display = if detail.record_id.is_empty() {
            "—".to_string()
        } else {
            detail.record_id.clone()
        };
        let msg_display = if detail.message.is_empty() {
            "—".to_string()
        } else {
            detail.message.clone()
        };
        let msg_copy = detail.message.clone();
        let row_copy = detail.row_tsv.clone();

        v_flex()
            .size_full()
            .bg(recessed_bg(theme))
            .child(
                h_flex()
                    .h(rems(2.125))
                    .flex_shrink_0()
                    .px_3()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .truncate()
                            .child(format!(
                                "{} #{}",
                                tr(lang, TextKey::InspectorTitle),
                                detail.row_index
                            )),
                    )
                    .child(
                        Button::new("results-inspector-close")
                            .ghost()
                            .compact()
                            .xsmall()
                            .icon(IconName::X)
                            .accessibility_label("Close row inspector")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.chrome.close_inspector();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("results-inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .p_3()
                            .gap_3()
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(StatusBadge::new(detail.status_label, detail.tone).dot())
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!(
                                                "{} #{}",
                                                tr(lang, TextKey::ColRow),
                                                detail.row_index
                                            )),
                                    ),
                            )
                            .child(
                                KeyValueGrid::new(vec![
                                    KeyValueItem::new(tr(lang, TextKey::ColIdentifier), id_display)
                                        .muted(detail.identifier.is_empty()),
                                    KeyValueItem::new(tr(lang, TextKey::ColPatientId), pid_display)
                                        .muted(detail.patient_id.is_empty()),
                                    KeyValueItem::new(tr(lang, TextKey::ColRecordId), rid_display)
                                        .muted(detail.record_id.is_empty()),
                                ])
                                .columns(2),
                            )
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.muted_foreground)
                                            .child(tr(lang, TextKey::InspectorDetailHeading)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .p_2p5()
                                            .rounded(theme.radius_tokens().md)
                                            .border_1()
                                            .border_color(theme.border)
                                            .bg(theme.popover)
                                            .text_xs()
                                            .line_height(relative(1.5))
                                            .text_color(if detail.message.is_empty() {
                                                theme.muted_foreground
                                            } else {
                                                theme.foreground
                                            })
                                            .whitespace_normal()
                                            .child(msg_display),
                                    ),
                            )
                            .when_some(
                                status_guidance_hint(detail.status_key, lang),
                                |this, hint| {
                                    this.child(
                                        v_flex()
                                            .gap_1p5()
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        Icon::new(IconName::Info)
                                                            .with_size(Size::XSmall)
                                                            .text_color(theme.info),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(theme.info)
                                                            .child(tr(
                                                                lang,
                                                                TextKey::InspectorGuidanceHeading,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .p_2p5()
                                                    .rounded(theme.radius_tokens().md)
                                                    .border_1()
                                                    .border_color(theme.info.alpha(0.32))
                                                    .bg(surface_tint(theme.info, theme.is_dark()))
                                                    .text_xs()
                                                    .line_height(relative(1.5))
                                                    .text_color(theme.foreground)
                                                    .whitespace_normal()
                                                    .child(hint),
                                            ),
                                    )
                                },
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(if msg_copy.is_empty() {
                                        Button::new("results-inspector-copy-msg")
                                            .secondary()
                                            .compact()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .label(tr(lang, TextKey::InspectorCopyMessage))
                                            .disabled(true)
                                            .into_any_element()
                                    } else {
                                        Clipboard::new("results-inspector-copy-msg")
                                            .xsmall()
                                            .label(tr(lang, TextKey::InspectorCopyMessage))
                                            .accessibility_label(tr(
                                                lang,
                                                TextKey::InspectorCopyMessage,
                                            ))
                                            .value(msg_copy)
                                            .into_any_element()
                                    })
                                    .child(if row_copy.is_empty() {
                                        Button::new("results-inspector-copy-row")
                                            .secondary()
                                            .compact()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .label(tr(lang, TextKey::InspectorCopyRow))
                                            .disabled(true)
                                            .into_any_element()
                                    } else {
                                        Clipboard::new("results-inspector-copy-row")
                                            .xsmall()
                                            .label(tr(lang, TextKey::InspectorCopyRow))
                                            .accessibility_label(tr(
                                                lang,
                                                TextKey::InspectorCopyRow,
                                            ))
                                            .value(row_copy)
                                            .into_any_element()
                                    }),
                            ),
                    ),
            )
    }

    pub(super) fn render_table_with_inspector(
        &self,
        selected_detail: Option<RowDetail>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let table_view = div().size_full().min_w_0().child(
            DataTable::new(&self.table_state)
                .stripe(true)
                .bordered(false)
                .with_size(Size::Small),
        );

        if self.chrome.inspector_open
            && let Some(detail) = selected_detail
        {
            div()
                .flex_1()
                .min_h_0()
                .size_full()
                .overflow_hidden()
                .child(
                    h_resizable("results-table-inspector-split")
                        .with_state(&self.inspector_resizable)
                        .child(
                            resizable_panel()
                                .size_range(scaled_px(360.0, window)..scaled_px(2400.0, window))
                                .child(table_view),
                        )
                        .child(
                            resizable_panel()
                                .size(scaled_px(310.0, window))
                                .size_range(scaled_px(240.0, window)..scaled_px(560.0, window))
                                .child(self.render_inspector(detail, cx)),
                        ),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .size_full()
                .overflow_hidden()
                .child(table_view)
                .into_any_element()
        }
    }

    pub(super) fn render_footer(
        &self,
        has_rows: bool,
        pct: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let lang = self.lang;
        let (recessed, border_color, muted_fg, primary_color) = {
            let theme = cx.theme();
            (
                recessed_bg(theme),
                theme.border,
                theme.muted_foreground,
                theme.primary,
            )
        };

        let open_results_path = self.last_results_file.clone();
        let open_failed_path = self
            .last_failed_rows_file
            .clone()
            .filter(|_| self.last_failed_count > 0);
        let open_report_path = self.last_run_dir.clone();
        let failed_count = self.last_failed_count;

        let footer_status = if !self.status_text.is_empty() {
            if self.progress_started && self.progress_total > 0 {
                format!("{}% · {}", pct.round() as u32, self.status_text)
            } else {
                self.status_text.clone()
            }
        } else if self.progress_started {
            format!("{}%", pct.round() as u32)
        } else {
            String::new()
        };

        let inline_failed_path = open_failed_path.clone();
        let inline_results_path = open_results_path;
        let menu_failed_path = open_failed_path;
        let menu_report_path = open_report_path;
        let has_any_menu_action =
            menu_failed_path.is_some() || menu_report_path.is_some() || has_rows;
        let weak_export = cx.entity().downgrade();

        h_flex()
            .h(rems(2.125))
            .flex_shrink_0()
            .px_4()
            .items_center()
            .justify_between()
            .gap_2()
            .border_t_1()
            .border_color(border_color)
            .bg(recessed)
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .min_w_0()
                    .child(
                        div().w_24().flex_shrink_0().child(
                            Progress::new("results-progress")
                                .with_size(Size::XSmall)
                                .value(pct)
                                .color(primary_color),
                        ),
                    )
                    .when(!footer_status.is_empty(), |this| {
                        this.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(footer_status),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when_some(inline_failed_path, |this, load_path| {
                        this.child(
                            Button::new("results-load-failed-rows")
                                .secondary()
                                .compact()
                                .xsmall()
                                .icon(IconName::RotateCcw)
                                .label(tr(lang, TextKey::HistoryLoadFailedRows))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(ResultsPanelEvent::LoadFailedRowsRequested(
                                        load_path.clone(),
                                    ));
                                })),
                        )
                    })
                    .when_some(inline_results_path, |this, results_path| {
                        this.child(
                            Button::new("results-open-xlsx")
                                .secondary()
                                .compact()
                                .xsmall()
                                .icon(IconName::FileSpreadsheet)
                                .label(tr(lang, TextKey::BtnOpenResults))
                                .on_click(move |_, _, _| {
                                    let _ = open::that_detached(&results_path);
                                }),
                        )
                    })
                    .child(
                        Button::new("results-more-actions")
                            .ghost()
                            .compact()
                            .xsmall()
                            .icon(IconName::Ellipsis)
                            .tooltip(tr(lang, TextKey::HistoryMoreActionsTip))
                            .accessibility_label(tr(lang, TextKey::HistoryMoreActionsTip))
                            .disabled(!has_any_menu_action)
                            .dropdown_menu(move |mut menu, _window, _cx| {
                                let has_artifact_item =
                                    menu_failed_path.is_some() || menu_report_path.is_some();
                                if let Some(ref failed_path) = menu_failed_path {
                                    let path = failed_path.clone();
                                    menu =
                                        menu.item(
                                            PopupMenuItem::new(format!(
                                                "{} ({failed_count})",
                                                tr(lang, TextKey::BtnOpenFailedRows)
                                            ))
                                            .icon(Icon::new(IconName::TriangleAlert))
                                            .on_click(move |_, _, _| {
                                                let _ = open::that_detached(&path);
                                            }),
                                        );
                                }
                                if let Some(ref report_dir) = menu_report_path {
                                    let dir = report_dir.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(tr(lang, TextKey::BtnOpenReport))
                                            .icon(Icon::new(IconName::FolderOpen))
                                            .on_click(move |_, _, _| {
                                                let _ = open::that_detached(&dir);
                                            }),
                                    );
                                }
                                if has_artifact_item {
                                    menu = menu.separator();
                                }
                                let weak = weak_export.clone();
                                menu.item(
                                    PopupMenuItem::new(tr(lang, TextKey::BtnExportCsv))
                                        .icon(Icon::new(IconName::Download))
                                        .disabled(!has_rows)
                                        .on_click(move |_, window, cx| {
                                            let _ = weak.update(cx, |p, cx| {
                                                p.export_csv(window, cx);
                                            });
                                        }),
                                )
                            }),
                    ),
            )
    }
}
