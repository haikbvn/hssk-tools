use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Render, Role, StatefulInteractiveElement as _, Styled as _, Window, div,
    rems,
};
use nexa_app::ManagedToolSnapshot;
use nexa_sdk::ToolCategory;

use crate::i18n::{TextKey, tr};
use crate::shared::components::{
    EmptyState, PageHeader, tool_category_title_key, tool_icon_to_icon_name,
};
use crate::shared::theme::{recessed_bg, scaled_px};

use super::{ToolFilterTab, ToolManagerEvent, ToolManagerView, filter_managed_tools};

impl ToolManagerView {
    fn render_master_list(
        &self,
        filtered: &[&ManagedToolSnapshot],
        selected_id: Option<&str>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let border = theme.border;
        let hover_bg = theme.secondary_hover;
        let selected_bg = theme.sidebar_accent;
        let is_list_focused = self.list_focus_handle.is_focused(window)
            && window.is_window_active()
            && !filtered.is_empty();
        let has_filters = self.filter_tab != ToolFilterTab::All
            || self.category_filter.is_some()
            || !self.search_query.trim().is_empty();

        let list_body = if filtered.is_empty() {
            let mut empty = EmptyState::new(
                IconName::SlidersHorizontal,
                tr(lang, TextKey::ToolMgrEmptyListTitle),
            )
            .description(tr(lang, TextKey::ToolMgrEmptyListDesc));
            if has_filters {
                empty = empty.action(
                    Button::new("tool-mgr-clear-filters")
                        .secondary()
                        .compact()
                        .small()
                        .label(tr(lang, TextKey::ToolMgrClearFilters))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.clear_filters(window, cx);
                        })),
                );
            }
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(empty)
                .into_any_element()
        } else {
            v_flex()
                .p_2()
                .gap_1()
                .children(filtered.iter().map(|snap| {
                    let tid = snap.id().to_string();
                    let tid_select = tid.clone();
                    let tid_toggle = tid.clone();
                    let is_selected = selected_id == Some(snap.id());
                    let is_busy = self.busy_tools.contains(snap.id());
                    let enabled = snap.enabled;
                    let pinned = snap.pinned;
                    let icon_name = tool_icon_to_icon_name(snap.icon());
                    let busy_tip = tr(lang, TextKey::ToolMgrTipBusyToggle);

                    h_flex()
                        .id(ElementId::Name(format!("tool-row-{tid}").into()))
                        .role(Role::ListItem)
                        .aria_label(snap.display_name.clone())
                        .aria_selected(is_selected)
                        .w_full()
                        .items_center()
                        .gap_2p5()
                        .px_2p5()
                        .py_2()
                        .rounded(theme.radius_tokens().md)
                        .bg(if is_selected {
                            selected_bg
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .when(is_selected && is_list_focused, |el| {
                            el.focus_ring_style(window, cx)
                        })
                        .when(!is_selected, |el| el.hover(move |s| s.bg(hover_bg)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.selected_tool_id = Some(tid_select.clone());
                            this.list_focus_handle.focus(window, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size_7()
                                .flex_shrink_0()
                                .rounded(theme.radius_tokens().sm)
                                .border_1()
                                .border_color(border)
                                .bg(recessed_bg(theme))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(icon_name).with_size(Size::Small).text_color(
                                    if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground.alpha(0.55)
                                    },
                                )),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_weight(if is_selected {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if enabled {
                                                    theme.foreground
                                                } else {
                                                    theme.muted_foreground
                                                })
                                                .child(snap.display_name.clone()),
                                        )
                                        .when(pinned, |row| {
                                            row.child(
                                                div()
                                                    .px_1p5()
                                                    .py(rems(0.0625))
                                                    .rounded(theme.radius_full())
                                                    .bg(theme.muted)
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .whitespace_nowrap()
                                                    .child(tr(lang, TextKey::ToolMgrBadgePinned)),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(snap.description.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(format!("tool-switch-wrap-{tid}").into()))
                                .flex_shrink_0()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(|_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .when(is_busy, |el| {
                                    el.tooltip(move |window, cx| {
                                        Tooltip::new(busy_tip).build(window, cx)
                                    })
                                })
                                .child(
                                    Switch::new(ElementId::Name(
                                        format!("tool-switch-{tid}").into(),
                                    ))
                                    .checked(enabled)
                                    .disabled(is_busy)
                                    .accessibility_label(snap.display_name.clone())
                                    .on_change(cx.listener(move |_this, next: &bool, _, cx| {
                                        cx.emit(ToolManagerEvent::ToggleEnabled {
                                            tool_id: tid_toggle.clone(),
                                            enabled: *next,
                                        });
                                    })),
                                ),
                        )
                }))
                .into_any_element()
        };

        v_flex().size_full().min_h_0().child(
            div()
                .id("tool-mgr-list-scroll")
                .track_focus(&self.list_focus_handle)
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .on_key_down(cx.listener(Self::handle_list_key_down))
                .child(list_body),
        )
    }
}

impl Render for ToolManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let border = theme.border;
        let recessed = recessed_bg(theme);

        let filtered = filter_managed_tools(
            &self.snapshots,
            self.filter_tab,
            self.category_filter,
            &self.search_query,
        );
        let selected_snap = self
            .selected_tool_id
            .as_deref()
            .and_then(|id| filtered.iter().copied().find(|s| s.id() == id))
            .or_else(|| filtered.first().copied());
        let selected_id = selected_snap.map(|s| s.id());

        let selected_tab_ix = match self.filter_tab {
            ToolFilterTab::All => 0,
            ToolFilterTab::Enabled => 1,
            ToolFilterTab::Disabled => 2,
            ToolFilterTab::Pinned => 3,
        };
        let filter_tabs = TabBar::new("tool-mgr-filter-tabs")
            .segmented()
            .with_size(Size::Small)
            .selected_index(selected_tab_ix)
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabAll)))
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabEnabled)))
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabDisabled)))
            .child(Tab::new().label(tr(lang, TextKey::ToolMgrTabPinned)))
            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                this.filter_tab = match *ix {
                    1 => ToolFilterTab::Enabled,
                    2 => ToolFilterTab::Disabled,
                    3 => ToolFilterTab::Pinned,
                    _ => ToolFilterTab::All,
                };
                cx.notify();
            }));

        let active_category = self.category_filter;
        let cat_label = match active_category {
            None => tr(lang, TextKey::ToolMgrCatAll),
            Some(cat) => tr(lang, tool_category_title_key(cat)),
        };
        let view_cat = cx.entity().downgrade();
        let category_dropdown = Button::new("tool-mgr-category-dropdown")
            .secondary()
            .compact()
            .small()
            .dropdown_caret(true)
            .label(cat_label)
            .dropdown_menu(move |mut menu, _, _| {
                for (cat_opt, key) in [
                    (None, TextKey::ToolMgrCatAll),
                    (
                        Some(ToolCategory::PortalIntegrations),
                        TextKey::NavCategoryPortalIntegrations,
                    ),
                    (
                        Some(ToolCategory::LocalUtilities),
                        TextKey::NavCategoryLocalUtilities,
                    ),
                    (
                        Some(ToolCategory::DataAndReports),
                        TextKey::NavCategoryDataAndReports,
                    ),
                ] {
                    let is_selected = active_category == cat_opt;
                    let vw = view_cat.clone();
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, key))
                            .checked(is_selected)
                            .on_click(move |_, _, cx| {
                                let _ = vw.update(cx, |this, cx| {
                                    this.category_filter = cat_opt;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            // Header Row 1: Title + summary
            .child(
                PageHeader::new(
                    IconName::SlidersHorizontal,
                    tr(lang, TextKey::NavToolManager),
                )
                .meta(self.summary_text()),
            )
            // Header Row 2: Segmented filter tabs + search + category dropdown
            .child(
                h_flex()
                    .min_h_10()
                    .flex_shrink_0()
                    .px_4()
                    .py_1p5()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .child(filter_tabs)
                    .child(
                        h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(
                                div().w_56().child(
                                    Input::new(&self.search_input)
                                        .with_size(Size::Small)
                                        .cleanable(true)
                                        .bg(recessed)
                                        .prefix(
                                            Icon::new(IconName::Search)
                                                .with_size(Size::XSmall)
                                                .text_color(theme.muted_foreground),
                                        ),
                                ),
                            )
                            .child(category_dropdown),
                    ),
            )
            // Resizable Master-Detail Split Body
            .child(
                div().flex_1().w_full().min_h_0().overflow_hidden().child(
                    h_resizable("tool-mgr-split")
                        .with_state(&self.split_state)
                        .child(
                            resizable_panel()
                                .size(scaled_px(300.0, window))
                                .size_range(scaled_px(240.0, window)..scaled_px(440.0, window))
                                .child(self.render_master_list(&filtered, selected_id, window, cx)),
                        )
                        .child(
                            resizable_panel()
                                .size_range(scaled_px(360.0, window)..scaled_px(2400.0, window))
                                .child(self.render_inspector(selected_snap, cx)),
                        ),
                ),
            )
    }
}
