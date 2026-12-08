use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, relative, rems,
};
use nexa_platform::events::Language;

use crate::i18n::{TextKey, tr, translate_status};
use crate::shared::components::{EmptyState, PillTabBar, PillTabItem, StatusBadge};
use crate::shared::theme::{recessed_bg, scaled_px};

use super::ResultsPanel;
use super::model::{ALL_ROW_STATUSES, ResultsTab, StatusFilterKey};
use super::table_delegate::CounterBadge;

impl ResultsPanel {
    fn render_log_body(
        &self,
        joined: SharedString,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let mono_font = theme.mono_font_family.clone();

        if joined.is_empty() && self.logs.is_empty() {
            div()
                .font_family(mono_font)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr(lang, TextKey::LogPlaceholder))
                .into_any_element()
        } else {
            div()
                .font_family(mono_font)
                .text_xs()
                .line_height(relative(1.5))
                .text_color(theme.foreground)
                .whitespace_normal()
                .child(joined)
                .into_any_element()
        }
    }

    fn render_full_logs_view(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let logs_empty = self.logs.is_empty();
        let line_count = self.logs.line_count();
        let joined = self.logs.joined_shared();
        let copy_btn = if logs_empty {
            Button::new("results-copy-log")
                .secondary()
                .compact()
                .xsmall()
                .icon(IconName::Copy)
                .label(tr(lang, TextKey::BtnCopyLog))
                .disabled(true)
                .into_any_element()
        } else {
            Clipboard::new("results-copy-log")
                .xsmall()
                .label(tr(lang, TextKey::BtnCopyLog))
                .accessibility_label(tr(lang, TextKey::BtnCopyLog))
                .value(joined.clone())
                .into_any_element()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(theme.popover)
            .child(
                h_flex()
                    .h_8()
                    .flex_shrink_0()
                    .px_4()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(recessed_bg(theme))
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} ({line_count})",
                                tr(lang, TextKey::TabEngineLogs)
                            )),
                    )
                    .child(
                        h_flex().items_center().gap_1p5().child(copy_btn).child(
                            Button::new("results-clear-log")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::Trash)
                                .label(tr(lang, TextKey::BtnClearLog))
                                .disabled(logs_empty)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.logs.clear();
                                    this.chrome.unread_log_warning = false;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                div()
                    .id("results-log-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(div().p_3p5().child(self.render_log_body(joined, cx))),
            )
    }
}

impl Render for ResultsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_clear_filter_input {
            self.pending_clear_filter_input = false;
            if !self.filter_input.read(cx).value().is_empty() {
                self.filter_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.filter_epoch = self.filter_epoch.wrapping_add(1);
            }
        }
        let lang = self.lang;
        let (popover_bg, recessed, border_color, muted_fg, mono_font) = {
            let theme = cx.theme();
            (
                theme.popover,
                recessed_bg(theme),
                theme.border,
                theme.muted_foreground,
                theme.mono_font_family.clone(),
            )
        };
        let (
            for_validation,
            active_filter,
            problems_only,
            has_rows,
            visible_count,
            selected_detail,
        ) = {
            let table = self.table_state.read(cx);
            let model = &table.delegate().model;
            let selected_ix = self
                .chrome
                .selected_row_id
                .and_then(|id| model.visible_index_for_row(id));
            (
                model.for_validation(),
                model.status_filter(),
                model.problems_only(),
                model.total_rows() > 0 || model.pending_count() > 0,
                model.visible_count(),
                model.selected_row_detail(selected_ix),
            )
        };
        let log_lines = self.logs.line_count();
        let active_filter_label = self.active_status_filter_label(cx);
        let pct = if self.progress_started && self.progress_total > 0 {
            ((self.progress_done as f32 / self.progress_total as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let panel_entity = cx.entity().downgrade();

        let weak_table_tab = panel_entity.clone();
        let weak_logs_tab = panel_entity.clone();
        let tab_bar = PillTabBar::new(vec![
            PillTabItem::new(
                "results-tab-table",
                tr(lang, TextKey::TabResultsTable),
                self.chrome.results_tab == ResultsTab::Table,
                move |_, cx| {
                    let _ = weak_table_tab.update(cx, |p, cx| {
                        p.chrome.select_tab(ResultsTab::Table);
                        cx.notify();
                    });
                },
            )
            .icon(IconName::Table2)
            .count(visible_count),
            PillTabItem::new(
                "results-tab-logs",
                tr(lang, TextKey::TabEngineLogs),
                self.chrome.results_tab == ResultsTab::Logs,
                move |_, cx| {
                    let _ = weak_logs_tab.update(cx, |p, cx| {
                        p.chrome.select_tab(ResultsTab::Logs);
                        cx.notify();
                    });
                },
            )
            .icon(IconName::Terminal)
            .count(log_lines)
            .warning_dot(self.chrome.unread_log_warning),
        ])
        .compact(true);

        let visible_counters: Vec<&CounterBadge> =
            self.counter_badges.iter().filter(|b| b.count > 0).collect();

        let weak_status = panel_entity;
        let status_dropdown = Button::new("results-status-filter")
            .secondary()
            .compact()
            .xsmall()
            .dropdown_caret(true)
            .tooltip(tr(lang, TextKey::TipStatusFilter))
            .label(active_filter_label)
            .dropdown_menu(move |mut menu, _window, _cx| {
                let weak_all = weak_status.clone();
                menu = menu.item(
                    PopupMenuItem::new(tr(lang, TextKey::FilterAllStatuses))
                        .checked(active_filter == StatusFilterKey::All)
                        .on_click(move |_, _, cx| {
                            let _ = weak_all.update(cx, |p, cx| {
                                p.set_status_filter(StatusFilterKey::All, cx);
                            });
                        }),
                );
                menu = menu.separator();
                if for_validation {
                    for (key, text_key) in [
                        (StatusFilterKey::ValInvalid, TextKey::ValStatusInvalid),
                        (StatusFilterKey::ValWarning, TextKey::ValStatusWarning),
                    ] {
                        let weak = weak_status.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr(lang, text_key))
                                .checked(active_filter == key)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |p, cx| {
                                        p.set_status_filter(key, cx);
                                    });
                                }),
                        );
                    }
                } else {
                    for &st in ALL_ROW_STATUSES {
                        let key = StatusFilterKey::Run(st);
                        let weak = weak_status.clone();
                        menu = menu.item(
                            PopupMenuItem::new(translate_status(st, lang))
                                .checked(active_filter == key)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |p, cx| {
                                        p.set_status_filter(key, cx);
                                    });
                                }),
                        );
                    }
                }
                menu
            });

        let clean_ready_total = (self.chrome.results_tab == ResultsTab::Table && !has_rows)
            .then_some(self.validation_clean_total)
            .flatten();
        let is_clean_ready = clean_ready_total.is_some();
        let inspector_visible = self
            .chrome
            .is_inspector_visible(selected_detail.is_some(), is_clean_ready);
        let can_toggle_inspector = self
            .chrome
            .can_toggle_inspector(visible_count, is_clean_ready);
        let split_active = self.chrome.is_split_view_active(is_clean_ready);

        let split_toggle_btn = Toggle::new("results-toggle-split-view")
            .outline()
            .xsmall()
            .checked(split_active)
            .disabled(is_clean_ready)
            .tooltip(tr(lang, TextKey::TooltipSplitView))
            .icon(Icon::new(IconName::PanelBottom).with_size(Size::XSmall))
            .on_click(cx.listener(|this, _checked: &bool, _window, cx| {
                this.chrome.toggle_split_view();
                cx.notify();
            }));

        let inspector_toggle_btn = Toggle::new("results-toggle-inspector")
            .outline()
            .xsmall()
            .checked(inspector_visible)
            .disabled(!can_toggle_inspector)
            .tooltip(tr(lang, TextKey::TooltipToggleInspector))
            .icon(Icon::new(IconName::PanelRight).with_size(Size::XSmall))
            .on_click(cx.listener(move |this, _checked: &bool, _window, cx| {
                let first_row_id = this
                    .table_state
                    .read(cx)
                    .delegate()
                    .model
                    .row_index_at_visible(0);
                this.chrome
                    .toggle_inspector(inspector_visible, first_row_id);
                this.sync_selection(cx);
                cx.notify();
            }));

        let sub_bar = h_flex()
            .h_9()
            .flex_shrink_0()
            .px_4()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(tab_bar)
                    .when(!visible_counters.is_empty(), |this| {
                        this.child(Separator::vertical().h_4()).child(
                            h_flex().items_center().gap_1().children(
                                visible_counters.into_iter().map(|b| {
                                    StatusBadge::new(
                                        format!("{} {}", b.count, tr(lang, b.label_key)),
                                        b.tone,
                                    )
                                }),
                            ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when(!is_clean_ready, |this| {
                        this.child(
                            div()
                                .w(rems(9.25))
                                .child(Input::new(&self.filter_input).with_size(Size::XSmall)),
                        )
                        .child(status_dropdown)
                        .child(
                            Checkbox::new("results-problems-only")
                                .xsmall()
                                .label(tr(lang, TextKey::ChkProblemsOnly))
                                .checked(problems_only)
                                .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                    this.set_problems_only(*checked, cx);
                                })),
                        )
                    })
                    .child(split_toggle_btn)
                    .child(inspector_toggle_btn),
            );

        let main_content = match self.chrome.results_tab {
            ResultsTab::Logs => self.render_full_logs_view(cx).into_any_element(),
            ResultsTab::Table if clean_ready_total.is_some() => {
                let total_rows = clean_ready_total.unwrap_or(0);
                let ready_title = match lang {
                    Language::Vi => format!(
                        "{} ({total_rows} dòng)",
                        tr(lang, TextKey::ReadyValidationTitle)
                    ),
                    Language::En => format!(
                        "{} ({total_rows} rows)",
                        tr(lang, TextKey::ReadyValidationTitle)
                    ),
                };
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .child(
                        EmptyState::new(IconName::CircleCheck, ready_title)
                            .description(tr(lang, TextKey::ReadyValidationDesc)),
                    )
                    .into_any_element()
            }
            ResultsTab::Table if self.chrome.split_view => {
                let logs_empty = self.logs.is_empty();
                let joined = self.logs.joined_shared();
                let split_copy_btn = if logs_empty {
                    Button::new("results-split-copy-log")
                        .ghost()
                        .compact()
                        .xsmall()
                        .icon(IconName::Copy)
                        .label(tr(lang, TextKey::BtnCopyLog))
                        .disabled(true)
                        .into_any_element()
                } else {
                    Clipboard::new("results-split-copy-log")
                        .xsmall()
                        .label(tr(lang, TextKey::BtnCopyLog))
                        .accessibility_label(tr(lang, TextKey::BtnCopyLog))
                        .value(joined.clone())
                        .into_any_element()
                };
                let split_log_pane = v_flex()
                    .size_full()
                    .bg(recessed)
                    .child(
                        h_flex()
                            .h(rems(1.625))
                            .flex_shrink_0()
                            .px_3()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(border_color)
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono_font)
                                    .text_color(muted_fg)
                                    .child(format!(
                                        "{} ({log_lines})",
                                        tr(lang, TextKey::TabEngineLogs)
                                    )),
                            )
                            .child(
                                h_flex().items_center().gap_1().child(split_copy_btn).child(
                                    Button::new("results-split-clear-log")
                                        .ghost()
                                        .compact()
                                        .xsmall()
                                        .icon(IconName::Trash)
                                        .label(tr(lang, TextKey::BtnClearLog))
                                        .disabled(logs_empty)
                                        .on_click(cx.listener(|this, _, _window, cx| {
                                            this.logs.clear();
                                            this.chrome.unread_log_warning = false;
                                            cx.notify();
                                        })),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("results-split-log-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(div().px_3().py_2().child(self.render_log_body(joined, cx))),
                    );

                let table_area = self.render_table_with_inspector(selected_detail, window, cx);
                let initial_log_height =
                    scaled_px((self.splitter_ratio * 340.0).clamp(72.0, 220.0), window);

                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_resizable("results-log-table-split")
                            .with_state(&self.resizable_state)
                            .child(
                                resizable_panel()
                                    .size(initial_log_height)
                                    .size_range(scaled_px(64.0, window)..scaled_px(320.0, window))
                                    .child(split_log_pane),
                            )
                            .child(
                                resizable_panel()
                                    .size_range(scaled_px(140.0, window)..scaled_px(1200.0, window))
                                    .child(table_area),
                            ),
                    )
                    .into_any_element()
            }
            ResultsTab::Table => self
                .render_table_with_inspector(selected_detail, window, cx)
                .into_any_element(),
        };

        let footer = self.render_footer(has_rows, pct, cx);

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(popover_bg)
            .child(sub_bar)
            .child(main_content)
            .child(footer)
    }
}
