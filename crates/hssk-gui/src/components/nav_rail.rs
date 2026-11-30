use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, IntoElement, Length,
    ParentElement as _, Pixels, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, rems,
};
use hssk_app::{ModuleRegistry, NavGroup};
use hssk_platform::events::Language;

use crate::app::root::NavTarget;
use crate::i18n::{TextKey, tr};

type NavClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type NavSelectHandler = Rc<dyn Fn(NavTarget, &mut Window, &mut App) + 'static>;
type HelpActionHandler = Rc<dyn Fn(NavHelpAction, &mut Window, &mut App) + 'static>;

/// Help & legal sidebar actions exposed by [`build_help_nav_section`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavHelpAction {
    UserGuide,
    SupportBundle,
    Legal,
    About,
}

/// Single clickable destination inside [`NavRail`].
pub struct NavRailItem {
    pub id: ElementId,
    pub label: SharedString,
    pub icon: IconName,
    pub badge: Option<SharedString>,
    pub active: bool,
    pub disabled: bool,
    pub on_click: NavClickHandler,
}

/// Named group of [`NavRailItem`] entries (e.g. `Hồ sơ lâm sàng`, `Công cụ`, `Hỗ trợ & Pháp lý`).
pub struct NavRailSection {
    pub title: SharedString,
    pub items: Vec<NavRailItem>,
}

/// Linear-for-macOS monochrome left navigation sidebar supporting dynamic [`ModuleRegistry`]
/// clinical modules, utility views (*Lịch sử chạy*, *Cài đặt*), help items, and collapsed icon rail mode.
#[derive(IntoElement)]
pub struct NavRail {
    sections: Vec<NavRailSection>,
    header: Option<AnyElement>,
    footer: Option<AnyElement>,
    width: Option<Pixels>,
    collapsed: bool,
}

impl NavRail {
    pub fn new(sections: Vec<NavRailSection>) -> Self {
        Self {
            sections,
            header: None,
            footer: None,
            width: None,
            collapsed: false,
        }
    }

    #[allow(dead_code)]
    pub fn width(mut self, width: Pixels) -> Self {
        self.width = Some(width);
        self
    }

    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    #[allow(dead_code)]
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl RenderOnce for NavRail {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let sidebar_bg = theme.sidebar;
        let sidebar_fg = theme.sidebar_foreground;
        let sidebar_accent = theme.sidebar_accent;
        let sidebar_accent_fg = theme.sidebar_accent_foreground;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let secondary_hover = theme.secondary_hover;
        let muted = theme.muted;
        let border = theme.border;
        let radius_md = theme.radius_tokens().md;
        let radius_full = theme.radius_full();
        let collapsed = self.collapsed;
        let rail_width: Length = if collapsed {
            rems(3.25).into()
        } else {
            self.width
                .map(Length::from)
                .unwrap_or_else(|| rems(13.75).into())
        };
        let has_header = self.header.is_some();

        v_flex()
            .w(rail_width)
            .flex_shrink_0()
            .h_full()
            .bg(sidebar_bg)
            .when_some(self.header, |this, header| {
                this.child(
                    div()
                        .px_2()
                        .pt_0p5()
                        .pb(if collapsed { rems(0.625) } else { rems(0.875) })
                        .child(header),
                )
            })
            .child(
                div()
                    .id("nav-rail-sections-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .px_2()
                            .pb_2()
                            .when(!has_header, |el| el.pt_0p5())
                            .when(has_header, |el| el.pt_1())
                            .gap(if collapsed { rems(0.625) } else { rems(0.875) })
                            .children(self.sections.into_iter().enumerate().map(
                                |(sec_idx, section)| {
                                    v_flex()
                                        .gap_0p5()
                                        .when(!collapsed, |this| {
                                            this.child(
                                                div()
                                                    .px_2p5()
                                                    .pb_0p5()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(muted_fg.alpha(0.75))
                                                    .child(section.title),
                                            )
                                        })
                                        .when(collapsed && sec_idx > 0, |this| {
                                            this.child(
                                                div()
                                                    .mx_1p5()
                                                    .mb_1()
                                                    // 1px physical hairline divider.
                                                    .h(px(1.0))
                                                    .bg(border.alpha(0.8)),
                                            )
                                        })
                                        .children(section.items.into_iter().map(|item| {
                                            let on_click = item.on_click.clone();
                                            let active = item.active;
                                            let disabled = item.disabled;
                                            let tooltip_label = item.label.clone();
                                            let aria_label = item.label.clone();
                                            let focus_handle = window
                                                .use_keyed_state(
                                                    (item.id.clone(), "focus"),
                                                    cx,
                                                    |_, cx| cx.focus_handle().tab_stop(!disabled),
                                                )
                                                .read(cx)
                                                .clone()
                                                .tab_stop(!disabled);
                                            let is_focused = focus_handle.is_focused(window)
                                                && window.is_window_active();
                                            let item_fg = if disabled {
                                                sidebar_fg.alpha(0.45)
                                            } else if active {
                                                sidebar_accent_fg
                                            } else {
                                                sidebar_fg
                                            };

                                            h_flex()
                                                .id(item.id)
                                                .track_focus(&focus_handle)
                                                .role(Role::TreeItem)
                                                .aria_label(aria_label)
                                                .aria_selected(active)
                                                .w_full()
                                                .h_7()
                                                .items_center()
                                                .when(collapsed, |el| el.justify_center().px_0())
                                                .when(!collapsed, |el| {
                                                    el.justify_between().gap_2().px_2p5()
                                                })
                                                .rounded(radius_md)
                                                .bg(if active {
                                                    sidebar_accent
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .when(is_focused, |el| {
                                                    el.focus_ring_style(window, cx)
                                                })
                                                .when(collapsed, |el| {
                                                    el.tooltip(move |window, cx| {
                                                        Tooltip::new(tooltip_label.clone())
                                                            .build(window, cx)
                                                    })
                                                })
                                                .when(!disabled, |this| {
                                                    let on_click_key = on_click.clone();
                                                    this.when(!active, |el| {
                                                        el.hover(move |s| {
                                                            s.bg(secondary_hover).text_color(fg)
                                                        })
                                                    })
                                                    .on_click(move |_, window, cx| {
                                                        on_click(window, cx);
                                                    })
                                                    .on_key_down(move |event, window, cx| {
                                                        if !event.keystroke.modifiers.modified()
                                                            && matches!(
                                                                event.keystroke.key.as_str(),
                                                                "enter" | "space"
                                                            )
                                                        {
                                                            cx.stop_propagation();
                                                            on_click_key(window, cx);
                                                        }
                                                    })
                                                })
                                                .child(
                                                    h_flex()
                                                        .items_center()
                                                        .when(!collapsed, |el| el.gap_2().min_w_0())
                                                        .child(
                                                            Icon::new(item.icon)
                                                                .with_size(Size::Small)
                                                                .text_color(item_fg),
                                                        )
                                                        .when(!collapsed, |el| {
                                                            el.child(
                                                                div()
                                                                    .truncate()
                                                                    .text_sm()
                                                                    .font_weight(if active {
                                                                        FontWeight::MEDIUM
                                                                    } else {
                                                                        FontWeight::NORMAL
                                                                    })
                                                                    .text_color(item_fg)
                                                                    .child(item.label),
                                                            )
                                                        }),
                                                )
                                                .when(!collapsed, |this| {
                                                    this.when_some(item.badge, |el, badge| {
                                                        el.child(
                                                            div()
                                                                .px_1p5()
                                                                .py(rems(0.0625))
                                                                .rounded(radius_full)
                                                                .bg(muted)
                                                                .text_xs()
                                                                .text_color(muted_fg)
                                                                .child(badge),
                                                        )
                                                    })
                                                })
                                        }))
                                },
                            )),
                    ),
            )
            .when_some(self.footer, |this, footer| {
                this.child(
                    div()
                        .px_2()
                        .pb_2()
                        .child(div().pt_2().border_t_1().border_color(border).child(footer)),
                )
            })
    }
}

/// Build the grouped clinical + tools navigation sections from [`ModuleRegistry`].
pub fn build_workspace_nav_sections(
    registry: &ModuleRegistry,
    lang: Language,
    active: &NavTarget,
    disabled: bool,
    on_select: NavSelectHandler,
) -> Vec<NavRailSection> {
    let mut clinical_items = Vec::new();
    let mut tool_module_items = Vec::new();

    for module in registry.list() {
        let id = module.id();
        let target = NavTarget::ClinicalModule(id.to_string());
        let is_active = *active == target;
        let cb = on_select.clone();
        let item = NavRailItem {
            id: ElementId::Name(format!("nav-mod-{id}").into()),
            label: SharedString::from(module.display_name(lang)),
            icon: IconName::Stethoscope,
            badge: None,
            active: is_active,
            disabled,
            on_click: Rc::new(move |window, cx| cb(target.clone(), window, cx)),
        };
        match module.nav_group() {
            NavGroup::ClinicalWorkflow => clinical_items.push(item),
            NavGroup::Tools => tool_module_items.push(item),
        }
    }

    let cb_hist = on_select.clone();
    tool_module_items.push(NavRailItem {
        id: ElementId::Name("nav-history".into()),
        label: SharedString::from(tr(lang, TextKey::NavHistory)),
        icon: IconName::Clock,
        badge: None,
        active: *active == NavTarget::History,
        disabled: false,
        on_click: Rc::new(move |window, cx| cb_hist(NavTarget::History, window, cx)),
    });

    let cb_settings = on_select;
    tool_module_items.push(NavRailItem {
        id: ElementId::Name("nav-settings".into()),
        label: SharedString::from(tr(lang, TextKey::NavSettings)),
        icon: IconName::Settings,
        badge: None,
        active: *active == NavTarget::Settings,
        disabled: false,
        on_click: Rc::new(move |window, cx| cb_settings(NavTarget::Settings, window, cx)),
    });

    vec![
        NavRailSection {
            title: SharedString::from(tr(lang, TextKey::NavGroupClinical)),
            items: clinical_items,
        },
        NavRailSection {
            title: SharedString::from(tr(lang, TextKey::NavGroupTools)),
            items: tool_module_items,
        },
    ]
}

/// Build the Linear sidebar "Help & Legal" navigation section (`User Guide`, `Support Bundle`,
/// `Legal & Security`, `About`).
pub fn build_help_nav_section(
    lang: Language,
    active: &NavTarget,
    on_select: HelpActionHandler,
) -> NavRailSection {
    let entries = [
        (
            "nav-help-guide",
            TextKey::MenuUserGuide,
            IconName::BookOpen,
            NavHelpAction::UserGuide,
            *active == NavTarget::Guide,
        ),
        (
            "nav-help-support",
            TextKey::MenuSupportBundle,
            IconName::Download,
            NavHelpAction::SupportBundle,
            false,
        ),
        (
            "nav-help-legal",
            TextKey::TabLegalSupport,
            IconName::ShieldCheck,
            NavHelpAction::Legal,
            false,
        ),
        (
            "nav-help-about",
            TextKey::MenuAbout,
            IconName::Info,
            NavHelpAction::About,
            false,
        ),
    ];

    let items = entries
        .into_iter()
        .map(|(id, key, icon, action, is_active)| {
            let cb = on_select.clone();
            NavRailItem {
                id: ElementId::Name(id.into()),
                label: SharedString::from(tr(lang, key)),
                icon,
                badge: None,
                active: is_active,
                disabled: false,
                on_click: Rc::new(move |window, cx| cb(action, window, cx)),
            }
        })
        .collect();

    NavRailSection {
        title: SharedString::from(tr(lang, TextKey::NavGroupHelp)),
        items,
    }
}
