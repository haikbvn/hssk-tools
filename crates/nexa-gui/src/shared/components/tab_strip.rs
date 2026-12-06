#![allow(dead_code)]

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, DefiniteLength, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea, div, px, rems,
};

use crate::shared::actions::{NavigateBack, NavigateForward, ToggleSidebar, WORKSPACE_KEY_CONTEXT};

type TitlebarClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Pure, UI-independent state machine for Linear-style titlebar workspace tabs
/// and back/forward navigation history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceTabState<T: Clone + PartialEq> {
    pub open_tabs: Vec<T>,
    pub active: T,
    pub history: Vec<T>,
    pub cursor: usize,
}

impl<T: Clone + PartialEq> WorkspaceTabState<T> {
    /// Construct a new tab state from `initial` open tabs and an `active` tab.
    ///
    /// Duplicate entries in `initial` are removed while preserving order, and `active`
    /// is guaranteed to be present in `open_tabs`.
    pub fn new(initial: Vec<T>, active: T) -> Self {
        let mut open_tabs = Vec::with_capacity(initial.len().max(1));
        for tab in initial {
            if !open_tabs.contains(&tab) {
                open_tabs.push(tab);
            }
        }
        if !open_tabs.contains(&active) {
            open_tabs.push(active.clone());
        }
        Self {
            open_tabs,
            history: vec![active.clone()],
            active,
            cursor: 0,
        }
    }

    /// Open `target` if not already open, make it active, and push onto navigation history.
    pub fn open_or_activate(&mut self, target: T) {
        if !self.open_tabs.contains(&target) {
            self.open_tabs.push(target.clone());
        }
        self.active = target.clone();
        if self.history.get(self.cursor) != Some(&target) {
            self.history.truncate(self.cursor + 1);
            self.history.push(target);
            self.cursor = self.history.len() - 1;
        }
    }

    /// Close `target` if present and at least 2 tabs are open.
    ///
    /// Returns `true` if a tab was closed, `false` if it was not found or was the last tab.
    pub fn close(&mut self, target: &T) -> bool {
        if self.open_tabs.len() <= 1 {
            return false;
        }
        let Some(idx) = self.open_tabs.iter().position(|t| t == target) else {
            return false;
        };
        self.open_tabs.remove(idx);
        if &self.active == target {
            let next_idx = idx.saturating_sub(1);
            self.active = self.open_tabs[next_idx].clone();
            if self.history.get(self.cursor) != Some(&self.active) {
                self.history.truncate(self.cursor + 1);
                self.history.push(self.active.clone());
                self.cursor = self.history.len() - 1;
            }
        }
        true
    }

    /// Evict every open tab matching `pred` (even when `open_tabs.len() == 1`) and scrub
    /// all matching entries from back/forward navigation history.
    ///
    /// When no open tabs remain after eviction, `fallback` is inserted as the sole open
    /// and active tab. Returns `true` if any open tab or history entry was removed.
    pub fn evict_matching(&mut self, mut pred: impl FnMut(&T) -> bool, fallback: T) -> bool {
        let mut removed_any = false;

        let mut remaining_tabs = Vec::with_capacity(self.open_tabs.len());
        for tab in self.open_tabs.drain(..) {
            if pred(&tab) {
                removed_any = true;
            } else {
                remaining_tabs.push(tab);
            }
        }
        self.open_tabs = remaining_tabs;

        let old_cursor = self.cursor;
        let mut new_history = Vec::with_capacity(self.history.len());
        let mut new_cursor = 0usize;
        for (idx, item) in self.history.drain(..).enumerate() {
            if pred(&item) {
                removed_any = true;
                continue;
            }
            if new_history.last() != Some(&item) {
                new_history.push(item);
            }
            if idx <= old_cursor {
                new_cursor = new_history.len().saturating_sub(1);
            }
        }

        if !removed_any {
            self.history = new_history;
            self.cursor = new_cursor;
            return false;
        }

        if self.open_tabs.is_empty() {
            self.open_tabs.push(fallback.clone());
            self.active = fallback;
        } else if !self.open_tabs.contains(&self.active) {
            self.active = new_history
                .get(new_cursor)
                .filter(|candidate| self.open_tabs.contains(*candidate))
                .cloned()
                .unwrap_or_else(|| self.open_tabs[0].clone());
        }

        if new_history.is_empty() {
            new_history.push(self.active.clone());
            new_cursor = 0;
        } else if new_history.get(new_cursor) != Some(&self.active) {
            new_history.truncate(new_cursor + 1);
            if new_history.last() != Some(&self.active) {
                new_history.push(self.active.clone());
            }
            new_cursor = new_history.len() - 1;
        }

        self.history = new_history;
        self.cursor = new_cursor;
        true
    }

    /// Convenience helper to close the currently active tab (e.g. for `Cmd+W` / `Ctrl+W`).
    pub fn close_active(&mut self) -> bool {
        let active = self.active.clone();
        self.close(&active)
    }

    pub fn can_go_back(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.cursor + 1 < self.history.len()
    }

    /// Step backward in navigation history, re-opening the tab if it was previously closed.
    pub fn go_back(&mut self) -> Option<T> {
        if !self.can_go_back() {
            return None;
        }
        self.cursor -= 1;
        let target = self.history[self.cursor].clone();
        if !self.open_tabs.contains(&target) {
            self.open_tabs.push(target.clone());
        }
        self.active = target.clone();
        Some(target)
    }

    /// Step forward in navigation history, re-opening the tab if it was previously closed.
    pub fn go_forward(&mut self) -> Option<T> {
        if !self.can_go_forward() {
            return None;
        }
        self.cursor += 1;
        let target = self.history[self.cursor].clone();
        if !self.open_tabs.contains(&target) {
            self.open_tabs.push(target.clone());
        }
        self.active = target.clone();
        Some(target)
    }

    pub fn open_tabs(&self) -> &[T] {
        &self.open_tabs
    }

    pub fn active(&self) -> &T {
        &self.active
    }
}

/// Single renderable tab inside [`TitlebarTabStrip`].
pub struct WorkspaceTabItem {
    pub id: ElementId,
    pub label: SharedString,
    pub icon: IconName,
    pub active: bool,
    pub closable: bool,
    pub on_select: TitlebarClickHandler,
    pub on_close: Option<TitlebarClickHandler>,
}

impl WorkspaceTabItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        icon: IconName,
        active: bool,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            active,
            closable: false,
            on_select: Rc::new(on_select),
            on_close: None,
        }
    }

    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.closable = true;
        self.on_close = Some(Rc::new(handler));
        self
    }
}

struct SidebarToggleConfig {
    collapsed: bool,
    tooltip: SharedString,
    on_click: TitlebarClickHandler,
}

struct NavHistoryConfig {
    can_back: bool,
    can_forward: bool,
    back_tooltip: SharedString,
    forward_tooltip: SharedString,
    on_back: TitlebarClickHandler,
    on_forward: TitlebarClickHandler,
}

/// Linear-for-macOS 38px frameless titlebar hosting traffic-light padding, window drag,
/// sidebar toggle, Back/Forward buttons, rounded 26px workspace tabs, and optional `+` / trailing slots.
#[derive(IntoElement)]
pub struct TitlebarTabStrip {
    leading_zone_width: Option<DefiniteLength>,
    sidebar_toggle: Option<SidebarToggleConfig>,
    nav_history: Option<NavHistoryConfig>,
    tabs: Vec<WorkspaceTabItem>,
    center_title: Option<SharedString>,
    plus_slot: Option<AnyElement>,
    trailing: Option<AnyElement>,
}

impl Default for TitlebarTabStrip {
    fn default() -> Self {
        Self::new()
    }
}

impl TitlebarTabStrip {
    pub fn new() -> Self {
        Self {
            leading_zone_width: None,
            sidebar_toggle: None,
            nav_history: None,
            tabs: Vec::new(),
            center_title: None,
            plus_slot: None,
            trailing: None,
        }
    }

    /// Reserve an exact width for the leading chrome zone (traffic-light clearance +
    /// sidebar/back/forward controls) so the first workspace tab aligns flush with the
    /// main content sheet edge below when the sidebar is expanded.
    pub fn leading_zone_width(mut self, width: impl Into<DefiniteLength>) -> Self {
        self.leading_zone_width = Some(width.into());
        self
    }

    pub fn sidebar_toggle(
        mut self,
        collapsed: bool,
        tooltip: impl Into<SharedString>,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.sidebar_toggle = Some(SidebarToggleConfig {
            collapsed,
            tooltip: tooltip.into(),
            on_click: Rc::new(on_click),
        });
        self
    }

    pub fn nav_history(
        mut self,
        can_back: bool,
        can_forward: bool,
        back_tooltip: impl Into<SharedString>,
        forward_tooltip: impl Into<SharedString>,
        on_back: impl Fn(&mut Window, &mut App) + 'static,
        on_forward: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.nav_history = Some(NavHistoryConfig {
            can_back,
            can_forward,
            back_tooltip: back_tooltip.into(),
            forward_tooltip: forward_tooltip.into(),
            on_back: Rc::new(on_back),
            on_forward: Rc::new(on_forward),
        });
        self
    }

    pub fn tabs(mut self, tabs: Vec<WorkspaceTabItem>) -> Self {
        self.tabs = tabs;
        self
    }

    /// Optional centered title for onboarding/minimal screens without tabs.
    pub fn center_title(mut self, title: impl Into<SharedString>) -> Self {
        self.center_title = Some(title.into());
        self
    }

    /// Optional `+` button or dropdown menu placed immediately after the tab strip.
    pub fn plus_slot(mut self, slot: impl IntoElement) -> Self {
        self.plus_slot = Some(slot.into_any_element());
        self
    }

    /// Optional right-aligned accessory placed at the trailing edge of the titlebar.
    pub fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }
}

impl RenderOnce for TitlebarTabStrip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let title_bg = theme.title_bar;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let hover_bg = theme.secondary_hover;
        let tab_active_bg = theme.tab_active;
        let tab_inactive_bg = theme.tab;
        let tab_active_fg = theme.tab_active_foreground;
        let tab_inactive_fg = theme.tab_foreground;
        let tab_active_border = if is_dark { theme.input } else { theme.border };
        let radius_md = theme.radius_tokens().md;

        let leading_pad: DefiniteLength = if cfg!(target_os = "macos") && !window.is_fullscreen() {
            // Platform exception: physical pixel clearance for macOS traffic-light window buttons.
            px(74.0).into()
        } else {
            rems(0.75).into()
        };

        let show_close_buttons = self.tabs.len() > 1;
        let has_controls = self.sidebar_toggle.is_some() || self.nav_history.is_some();
        let has_center_title = self.center_title.is_some();

        let leading_zone = h_flex()
            .pl(leading_pad)
            .flex_shrink_0()
            .items_center()
            .when_some(self.leading_zone_width, |el, w| {
                el.w(w).justify_between().gap_1().pr_2()
            })
            .when(self.leading_zone_width.is_none() && has_controls, |el| {
                el.gap_0p5().pr_2()
            })
            .when_some(self.sidebar_toggle, |row, cfg| {
                let icon = if cfg.collapsed {
                    IconName::PanelLeftOpen
                } else {
                    IconName::PanelLeftClose
                };
                let tip = cfg.tooltip;
                let a11y_label = tip.clone();
                let on_click = cfg.on_click;
                row.child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            Button::new("titlebar-toggle-sidebar")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(icon)
                                .accessibility_label(a11y_label)
                                .tooltip_with_action(
                                    tip,
                                    &ToggleSidebar,
                                    Some(WORKSPACE_KEY_CONTEXT),
                                )
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    on_click(window, cx);
                                }),
                        ),
                )
            })
            .when_some(self.nav_history, |row, nav| {
                let back_tip = nav.back_tooltip;
                let back_a11y = back_tip.clone();
                let fwd_tip = nav.forward_tooltip;
                let fwd_a11y = fwd_tip.clone();
                let on_back = nav.on_back;
                let on_forward = nav.on_forward;
                let can_back = nav.can_back;
                let can_fwd = nav.can_forward;

                row.child(
                    h_flex()
                        .items_center()
                        .gap_0p5()
                        .flex_shrink_0()
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    Button::new("titlebar-nav-back")
                                        .ghost()
                                        .compact()
                                        .xsmall()
                                        .icon(IconName::ChevronLeft)
                                        .disabled(!can_back)
                                        .accessibility_label(back_a11y)
                                        .tooltip_with_action(
                                            back_tip,
                                            &NavigateBack,
                                            Some(WORKSPACE_KEY_CONTEXT),
                                        )
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            on_back(window, cx);
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    Button::new("titlebar-nav-forward")
                                        .ghost()
                                        .compact()
                                        .xsmall()
                                        .icon(IconName::ChevronRight)
                                        .disabled(!can_fwd)
                                        .accessibility_label(fwd_a11y)
                                        .tooltip_with_action(
                                            fwd_tip,
                                            &NavigateForward,
                                            Some(WORKSPACE_KEY_CONTEXT),
                                        )
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            on_forward(window, cx);
                                        }),
                                ),
                        ),
                )
            });

        h_flex()
            .id("nexa-titlebar-strip")
            .w_full()
            .h(rems(2.375))
            .flex_shrink_0()
            .items_center()
            .pr_3()
            .bg(title_bg)
            .window_control_area(WindowControlArea::Drag)
            .child(leading_zone)
            .when(!self.tabs.is_empty(), |this| {
                let tab_focus_handles: Vec<_> = self
                    .tabs
                    .iter()
                    .map(|tab| {
                        window
                            .use_keyed_state((tab.id.clone(), "focus"), cx, |_, cx| {
                                cx.focus_handle().tab_stop(true)
                            })
                            .read(cx)
                            .clone()
                            .tab_stop(true)
                    })
                    .collect();
                let tab_count = tab_focus_handles.len();

                this.child(
                    h_flex()
                        .id("workspace-tab-list")
                        .role(Role::TabList)
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .children(self.tabs.into_iter().enumerate().map(|(ix, tab)| {
                            let active = tab.active;
                            let on_select = tab.on_select;
                            let on_select_key = on_select.clone();
                            let show_close =
                                show_close_buttons && tab.closable && tab.on_close.is_some();
                            let tab_id = tab.id.clone();
                            let close_id = (tab_id.clone(), "close");
                            let focus_handle = tab_focus_handles[ix].clone();
                            let handles_for_key = tab_focus_handles.clone();
                            let is_focused =
                                focus_handle.is_focused(window) && window.is_window_active();
                            let aria_label = tab.label.clone();
                            let tab_fg = if active {
                                tab_active_fg
                            } else {
                                tab_inactive_fg
                            };
                            let tab_bg = if active {
                                tab_active_bg
                            } else {
                                tab_inactive_bg
                            };
                            let tab_border = if active {
                                tab_active_border
                            } else {
                                gpui_kit::transparent_black()
                            };

                            h_flex()
                                .id(tab.id)
                                .track_focus(&focus_handle)
                                .role(Role::Tab)
                                .aria_label(aria_label)
                                .aria_selected(active)
                                .items_center()
                                .gap_1p5()
                                .h_7()
                                .max_w(rems(13.0))
                                .px_2p5()
                                .rounded(radius_md)
                                .border_1()
                                .border_color(tab_border)
                                .bg(tab_bg)
                                .text_color(tab_fg)
                                .when(!active, |el| {
                                    el.hover(move |s| s.bg(hover_bg).text_color(fg))
                                })
                                .when(is_focused, |el| el.focus_ring_style(window, cx))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    on_select(window, cx);
                                })
                                .on_key_down(move |event, window, cx| {
                                    if event.keystroke.modifiers.modified() {
                                        return;
                                    }
                                    match event.keystroke.key.as_str() {
                                        "enter" | "space" => {
                                            cx.stop_propagation();
                                            on_select_key(window, cx);
                                        }
                                        "left" if tab_count > 1 => {
                                            cx.stop_propagation();
                                            let prev = if ix == 0 { tab_count - 1 } else { ix - 1 };
                                            handles_for_key[prev].focus(window, cx);
                                        }
                                        "right" if tab_count > 1 => {
                                            cx.stop_propagation();
                                            let next = (ix + 1) % tab_count;
                                            handles_for_key[next].focus(window, cx);
                                        }
                                        "home" if tab_count > 1 => {
                                            cx.stop_propagation();
                                            handles_for_key[0].focus(window, cx);
                                        }
                                        "end" if tab_count > 1 => {
                                            cx.stop_propagation();
                                            handles_for_key[tab_count - 1].focus(window, cx);
                                        }
                                        _ => {}
                                    }
                                })
                                .child(
                                    Icon::new(tab.icon).with_size(Size::XSmall).text_color(
                                        if active { tab_fg } else { tab_fg.alpha(0.85) },
                                    ),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(tab.label),
                                )
                                .when_some(tab.on_close.filter(|_| show_close), |el, on_close| {
                                    el.child(
                                        div()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .child(
                                                Button::new(close_id)
                                                    .ghost()
                                                    .compact()
                                                    .xsmall()
                                                    .icon(IconName::Close)
                                                    .accessibility_label("Close tab")
                                                    .on_click(move |_, window, cx| {
                                                        cx.stop_propagation();
                                                        on_close(window, cx);
                                                    }),
                                            ),
                                    )
                                })
                        }))
                        .when_some(self.plus_slot, |row, plus| row.child(plus)),
                )
            })
            .when_some(self.center_title, |this, title| {
                this.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .window_control_area(WindowControlArea::Drag)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .child(title),
                )
            })
            .when(!has_center_title, |this| {
                this.child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w_4()
                        .window_control_area(WindowControlArea::Drag),
                )
            })
            .when_some(self.trailing, |this, trailing| this.child(trailing))
    }
}

#[cfg(test)]
mod tests {
    use super::WorkspaceTabState;

    #[test]
    fn single_tab_launch_starts_with_sole_active_tab() {
        let t = "hssk:health-checkup".to_string();
        let state = WorkspaceTabState::new(vec![t.clone()], t.clone());
        assert_eq!(state.open_tabs().len(), 1);
        assert_eq!(state.active(), &t);
        assert!(!state.can_go_back());
        assert!(!state.can_go_forward());
        assert_eq!(state.open_tabs(), &[t]);
    }

    #[test]
    fn new_deduplicates_and_ensures_active_present() {
        let state = WorkspaceTabState::new(vec!["batch", "history", "batch"], "settings");
        assert_eq!(state.open_tabs(), &["batch", "history", "settings"]);
        assert_eq!(state.active(), &"settings");
        assert!(!state.can_go_back());
        assert!(!state.can_go_forward());
    }

    #[test]
    fn open_or_activate_appends_new_tab_and_records_history() {
        let mut state = WorkspaceTabState::new(vec!["batch"], "batch");
        state.open_or_activate("history");
        assert_eq!(state.open_tabs(), &["batch", "history"]);
        assert_eq!(state.active(), &"history");
        assert!(state.can_go_back());
        assert!(!state.can_go_forward());

        // Activating the already-active tab does not duplicate history.
        state.open_or_activate("history");
        assert_eq!(state.history, vec!["batch", "history"]);
        assert_eq!(state.cursor, 1);

        // Activating an already-open tab switches without duplicating open_tabs.
        state.open_or_activate("batch");
        assert_eq!(state.open_tabs(), &["batch", "history"]);
        assert_eq!(state.active(), &"batch");
        assert_eq!(state.history, vec!["batch", "history", "batch"]);
        assert_eq!(state.cursor, 2);
    }

    #[test]
    fn back_and_forward_navigation_and_branch_truncation() {
        let mut state = WorkspaceTabState::new(vec!["batch"], "batch");
        state.open_or_activate("history");
        state.open_or_activate("settings");

        assert_eq!(state.go_back(), Some("history"));
        assert_eq!(state.active(), &"history");
        assert!(state.can_go_back());
        assert!(state.can_go_forward());

        assert_eq!(state.go_back(), Some("batch"));
        assert!(!state.can_go_back());
        assert_eq!(state.go_back(), None);

        assert_eq!(state.go_forward(), Some("history"));
        assert_eq!(state.active(), &"history");

        // Navigating to a new destination discards forward history.
        state.open_or_activate("export");
        assert!(!state.can_go_forward());
        assert_eq!(state.go_forward(), None);
        assert_eq!(state.history, vec!["batch", "history", "export"]);
    }

    #[test]
    fn close_keeps_at_least_one_tab_and_selects_neighbor() {
        let mut state = WorkspaceTabState::new(vec!["batch", "history", "settings"], "history");

        // Closing active middle tab falls back to left neighbor ("batch").
        assert!(state.close(&"history"));
        assert_eq!(state.open_tabs(), &["batch", "settings"]);
        assert_eq!(state.active(), &"batch");

        // Closing active first tab selects the remaining tab ("settings").
        assert!(state.close(&"batch"));
        assert_eq!(state.open_tabs(), &["settings"]);
        assert_eq!(state.active(), &"settings");

        // Last remaining tab cannot be closed.
        assert!(!state.close(&"settings"));
        assert!(!state.close_active());
        assert_eq!(state.open_tabs(), &["settings"]);

        // Closing an unknown tab returns false.
        assert!(!state.close(&"nonexistent"));
    }

    #[test]
    fn closing_inactive_tab_preserves_active_and_back_reopens_closed_tab() {
        let mut state = WorkspaceTabState::new(vec!["batch"], "batch");
        state.open_or_activate("history");
        state.open_or_activate("settings");

        // Close inactive "history" tab while "settings" stays active.
        assert!(state.close(&"history"));
        assert_eq!(state.open_tabs(), &["batch", "settings"]);
        assert_eq!(state.active(), &"settings");

        // Stepping back re-opens the closed "history" tab cleanly.
        assert_eq!(state.go_back(), Some("history"));
        assert_eq!(state.active(), &"history");
        assert!(state.open_tabs().contains(&"history"));
    }

    #[test]
    fn evict_matching_closes_last_tab_and_scrubs_back_forward_history() {
        // 1. Evicting the sole remaining tab falls back cleanly to `fallback`.
        let mut single = WorkspaceTabState::new(vec!["hssk"], "hssk");
        assert!(single.evict_matching(|t| *t == "hssk", "tool-manager"));
        assert_eq!(single.open_tabs(), &["tool-manager"]);
        assert_eq!(single.active(), &"tool-manager");
        assert_eq!(single.history, vec!["tool-manager"]);
        assert_eq!(single.cursor, 0);
        assert!(!single.can_go_back());
        assert!(!single.can_go_forward());

        // 2. Evicting a tab present in both back and forward history scrubs all occurrences.
        let mut branched = WorkspaceTabState::new(vec!["hssk"], "hssk");
        branched.open_or_activate("tool-manager");
        branched.open_or_activate("hssk");
        assert_eq!(branched.go_back(), Some("tool-manager"));
        assert!(branched.can_go_back());
        assert!(branched.can_go_forward());

        assert!(branched.evict_matching(|t| *t == "hssk", "tool-manager"));
        assert_eq!(branched.open_tabs(), &["tool-manager"]);
        assert_eq!(branched.active(), &"tool-manager");
        assert_eq!(branched.history, vec!["tool-manager"]);
        assert!(!branched.can_go_back());
        assert!(!branched.can_go_forward());

        // 3. Evicting an active tab while other tabs remain keeps remaining tabs and scrubs history.
        let mut multi = WorkspaceTabState::new(vec!["history"], "history");
        multi.open_or_activate("hssk");
        multi.open_or_activate("settings");
        assert_eq!(multi.go_back(), Some("hssk"));
        assert!(multi.evict_matching(|t| *t == "hssk", "tool-manager"));
        assert_eq!(multi.open_tabs(), &["history", "settings"]);
        assert_eq!(multi.active(), &"history");
        assert_eq!(multi.history, vec!["history", "settings"]);
        assert!(!multi.can_go_back());
        assert!(multi.can_go_forward());
        assert_eq!(multi.go_forward(), Some("settings"));

        // 4. Non-matching predicate is a no-op and returns false.
        assert!(!multi.evict_matching(|t| *t == "nonexistent", "tool-manager"));
        assert_eq!(multi.active(), &"settings");
    }
}
