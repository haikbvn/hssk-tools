#![allow(dead_code)]

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, DefiniteLength, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, rems,
};

use crate::shared::theme::{SemanticTone, surface_tint, tone_color};

type PillClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Single option rendered inside [`PillTabBar`].
pub struct PillTabItem {
    pub id: ElementId,
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub count: Option<usize>,
    pub active: bool,
    pub disabled: bool,
    pub warning_dot: bool,
    pub on_click: PillClickHandler,
}

impl PillTabItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            count: None,
            active,
            disabled: false,
            warning_dot: false,
            on_click: Rc::new(on_click),
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn warning_dot(mut self, show: bool) -> Self {
        self.warning_dot = show;
        self
    }
}

/// Linear-style compact rounded pill sub-tab bar (mode tabs, results tabs,
/// history scope filters, settings sub-tabs, terms tabs).
#[derive(IntoElement)]
pub struct PillTabBar {
    items: Vec<PillTabItem>,
    gap: Option<Pixels>,
    compact: bool,
}

impl PillTabBar {
    pub fn new(items: Vec<PillTabItem>) -> Self {
        Self {
            items,
            gap: None,
            compact: false,
        }
    }

    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = Some(gap);
        self
    }

    /// Compact 24px (1.5rem) height variant (e.g. results sub-bar tabs).
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }
}

impl RenderOnce for PillTabBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let active_bg = theme.tab_active;
        let active_border = if is_dark { theme.input } else { theme.border };
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let hover_bg = theme.secondary_hover;
        let warning = theme.warning;
        let radius_md = theme.radius_tokens().md;
        let radius_full = theme.radius_full();
        let gap: DefiniteLength = self
            .gap
            .map(DefiniteLength::from)
            .unwrap_or_else(|| rems(0.25).into());

        let focus_handles: Vec<_> = self
            .items
            .iter()
            .map(|item| {
                let disabled = item.disabled;
                window
                    .use_keyed_state((item.id.clone(), "focus"), cx, |_, cx| {
                        cx.focus_handle().tab_stop(!disabled)
                    })
                    .read(cx)
                    .clone()
                    .tab_stop(!disabled)
            })
            .collect();
        let enabled_handles: Vec<_> = self
            .items
            .iter()
            .zip(focus_handles.iter())
            .filter(|(item, _)| !item.disabled)
            .map(|(_, h)| h.clone())
            .collect();
        let mut enabled_pos = Vec::with_capacity(self.items.len());
        let mut cursor = 0usize;
        for item in &self.items {
            if item.disabled {
                enabled_pos.push(None);
            } else {
                enabled_pos.push(Some(cursor));
                cursor += 1;
            }
        }

        let container_id = self
            .items
            .first()
            .map(|item| (item.id.clone(), "tablist"))
            .unwrap_or_else(|| (ElementId::Name("pill-tab-bar".into()), "tablist"));

        h_flex()
            .id(container_id)
            .role(Role::TabList)
            .items_center()
            .gap(gap)
            .children(self.items.into_iter().enumerate().map(|(ix, item)| {
                let active = item.active;
                let disabled = item.disabled;
                let on_click = item.on_click;
                let on_click_key = on_click.clone();
                let aria_label = item.label.clone();
                let focus_handle = focus_handles[ix].clone();
                let enabled_ix = enabled_pos[ix];
                let nav_handles = enabled_handles.clone();
                let is_focused = focus_handle.is_focused(window) && window.is_window_active();
                let text_color = if disabled {
                    muted_fg.alpha(0.45)
                } else if active {
                    fg
                } else {
                    muted_fg
                };

                h_flex()
                    .id(item.id)
                    .track_focus(&focus_handle)
                    .role(Role::Tab)
                    .aria_label(aria_label)
                    .aria_selected(active)
                    .items_center()
                    .gap_1p5()
                    .map(|el| if self.compact { el.h_6() } else { el.h_7() })
                    .px_2()
                    .rounded(radius_md)
                    .border_1()
                    .border_color(if active {
                        active_border
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .bg(if active {
                        active_bg
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(text_color)
                    .when(is_focused, |el| el.focus_ring_style(window, cx))
                    .when(!disabled, |el| {
                        el.when(!active, |el| {
                            el.hover(move |s| s.bg(hover_bg).text_color(fg))
                        })
                        .on_click(move |_, window, cx| {
                            on_click(window, cx);
                        })
                        .on_key_down(move |event, window, cx| {
                            if event.keystroke.modifiers.modified() {
                                return;
                            }
                            let count = nav_handles.len();
                            match event.keystroke.key.as_str() {
                                "enter" | "space" => {
                                    cx.stop_propagation();
                                    on_click_key(window, cx);
                                }
                                "left" if count > 1 => {
                                    if let Some(pos) = enabled_ix {
                                        cx.stop_propagation();
                                        let prev = if pos == 0 { count - 1 } else { pos - 1 };
                                        nav_handles[prev].focus(window, cx);
                                    }
                                }
                                "right" if count > 1 => {
                                    if let Some(pos) = enabled_ix {
                                        cx.stop_propagation();
                                        let next = (pos + 1) % count;
                                        nav_handles[next].focus(window, cx);
                                    }
                                }
                                "home" if count > 1 => {
                                    cx.stop_propagation();
                                    nav_handles[0].focus(window, cx);
                                }
                                "end" if count > 1 => {
                                    cx.stop_propagation();
                                    nav_handles[count - 1].focus(window, cx);
                                }
                                _ => {}
                            }
                        })
                    })
                    .when_some(item.icon, |el, icon| {
                        el.child(
                            Icon::new(icon)
                                .with_size(Size::XSmall)
                                .text_color(text_color),
                        )
                    })
                    .child(div().whitespace_nowrap().child(item.label))
                    .when_some(item.count, |el, count| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(muted_fg.alpha(0.75))
                                .child(count.to_string()),
                        )
                    })
                    .when(item.warning_dot, |el| {
                        el.child(div().size_1p5().rounded(radius_full).bg(warning))
                    })
            }))
    }
}

/// Single option rendered inside [`SegmentedControl`].
pub struct SegmentedOption {
    pub id: ElementId,
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub active: bool,
    pub disabled: bool,
    pub tone: Option<SemanticTone>,
    pub primary_accent: bool,
    pub on_click: PillClickHandler,
}

impl SegmentedOption {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            active,
            disabled: false,
            tone: None,
            primary_accent: false,
            on_click: Rc::new(on_click),
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Highlight the active state using a semantic tone (e.g. `SemanticTone::Danger` for Live mode).
    pub fn tone(mut self, tone: SemanticTone) -> Self {
        self.tone = Some(tone);
        self
    }

    /// Highlight the active state using the primary clinical teal accent (e.g. Dry-run mode).
    pub fn primary_accent(mut self) -> Self {
        self.primary_accent = true;
        self
    }
}

/// Linear-style compact segmented toggle container (used for Dry-run/Live safety switch,
/// Theme preference selector, and Language selector).
#[derive(IntoElement)]
pub struct SegmentedControl {
    options: Vec<SegmentedOption>,
    disabled: bool,
}

impl SegmentedControl {
    pub fn new(options: Vec<SegmentedOption>) -> Self {
        Self {
            options,
            disabled: false,
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let all_disabled = self.disabled;
        let focus_handles: Vec<_> = self
            .options
            .iter()
            .map(|opt| {
                let disabled = all_disabled || opt.disabled;
                window
                    .use_keyed_state((opt.id.clone(), "focus"), cx, |_, cx| {
                        cx.focus_handle().tab_stop(!disabled)
                    })
                    .read(cx)
                    .clone()
                    .tab_stop(!disabled)
            })
            .collect();

        let enabled_handles: Vec<_> = self
            .options
            .iter()
            .zip(focus_handles.iter())
            .filter(|(opt, _)| !(all_disabled || opt.disabled))
            .map(|(_, h)| h.clone())
            .collect();
        let mut enabled_pos = Vec::with_capacity(self.options.len());
        let mut cursor = 0usize;
        for opt in &self.options {
            if all_disabled || opt.disabled {
                enabled_pos.push(None);
            } else {
                enabled_pos.push(Some(cursor));
                cursor += 1;
            }
        }

        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let container_bg = theme.secondary;
        let container_border = if is_dark { theme.input } else { theme.border };
        let active_neutral_bg = theme.tab_active;
        let active_neutral_border = if is_dark { theme.input } else { theme.border };
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let hover_bg = theme.secondary_hover;
        let primary = theme.primary;
        let radius_lg = theme.radius_tokens().lg;
        let radius_md = theme.radius_tokens().md;

        let container_id = self
            .options
            .first()
            .map(|opt| (opt.id.clone(), "radiogroup"))
            .unwrap_or_else(|| (ElementId::Name("segmented-control".into()), "radiogroup"));

        h_flex()
            .id(container_id)
            .role(Role::RadioGroup)
            .items_center()
            .h_7()
            .p_0p5()
            .gap_0p5()
            .rounded(radius_lg)
            .border_1()
            .border_color(container_border)
            .bg(container_bg)
            .children(self.options.into_iter().zip(focus_handles).enumerate().map(
                |(ix, (opt, focus_handle))| {
                    let active = opt.active;
                    let disabled = all_disabled || opt.disabled;
                    let on_click = opt.on_click;
                    let on_click_key = on_click.clone();
                    let enabled_ix = enabled_pos[ix];
                    let nav_handles = enabled_handles.clone();
                    let aria_label = opt.label.clone();
                    let is_focused = focus_handle.is_focused(window) && window.is_window_active();

                    let (bg, border, text_fg) = if active {
                        if let Some(tone) = opt.tone {
                            let c = tone_color(theme, tone);
                            let alpha = if tone == SemanticTone::Danger {
                                0.45
                            } else {
                                0.40
                            };
                            (surface_tint(c, is_dark), c.alpha(alpha), c)
                        } else if opt.primary_accent {
                            (active_neutral_bg, primary.alpha(0.42), primary)
                        } else {
                            (active_neutral_bg, active_neutral_border, fg)
                        }
                    } else {
                        (
                            gpui_kit::transparent_black(),
                            gpui_kit::transparent_black(),
                            muted_fg,
                        )
                    };

                    let final_fg = if disabled {
                        text_fg.alpha(0.45)
                    } else {
                        text_fg
                    };

                    h_flex()
                        .id(opt.id)
                        .track_focus(&focus_handle)
                        .role(Role::RadioButton)
                        .aria_label(aria_label)
                        .aria_selected(active)
                        .items_center()
                        .gap_1()
                        .h_full()
                        .px_2()
                        .rounded(radius_md)
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(final_fg)
                        .when(is_focused, |el| el.focus_ring_style(window, cx))
                        .when(!disabled, |el| {
                            el.when(!active, |el| {
                                el.hover(move |s| s.bg(hover_bg).text_color(fg))
                            })
                            .on_click(move |_, window, cx| {
                                on_click(window, cx);
                            })
                            .on_key_down(move |event, window, cx| {
                                if event.keystroke.modifiers.modified() {
                                    return;
                                }
                                let count = nav_handles.len();
                                match event.keystroke.key.as_str() {
                                    "enter" | "space" => {
                                        cx.stop_propagation();
                                        on_click_key(window, cx);
                                    }
                                    "left" if count > 1 => {
                                        if let Some(pos) = enabled_ix {
                                            cx.stop_propagation();
                                            let prev = if pos == 0 { count - 1 } else { pos - 1 };
                                            nav_handles[prev].focus(window, cx);
                                        }
                                    }
                                    "right" if count > 1 => {
                                        if let Some(pos) = enabled_ix {
                                            cx.stop_propagation();
                                            let next = (pos + 1) % count;
                                            nav_handles[next].focus(window, cx);
                                        }
                                    }
                                    "home" if count > 1 => {
                                        cx.stop_propagation();
                                        nav_handles[0].focus(window, cx);
                                    }
                                    "end" if count > 1 => {
                                        cx.stop_propagation();
                                        nav_handles[count - 1].focus(window, cx);
                                    }
                                    _ => {}
                                }
                            })
                        })
                        .when_some(opt.icon, |el, icon| {
                            el.child(Icon::new(icon).with_size(Size::XSmall).text_color(final_fg))
                        })
                        .child(div().whitespace_nowrap().child(opt.label))
                },
            ))
    }
}
