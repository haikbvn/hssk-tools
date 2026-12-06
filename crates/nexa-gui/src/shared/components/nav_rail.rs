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
use nexa_platform::events::Language;
use nexa_sdk::{ToolCategory, ToolIcon};

use crate::i18n::{TextKey, tr};
use crate::tools::{NavTarget, ToolNavEntry};

type NavClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type NavSelectHandler = Rc<dyn Fn(NavTarget, &mut Window, &mut App) + 'static>;
type HelpActionHandler = Rc<dyn Fn(NavHelpAction, &mut Window, &mut App) + 'static>;

/// Help & legal sidebar actions exposed by [`build_help_nav_section`].
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavHelpAction {
    UserGuide,
    SupportBundle,
    Legal,
    About,
}

/// Map a tool-agnostic [`ToolIcon`] to its verified `gpui-kit` [`IconName`].
pub fn tool_icon_to_icon_name(icon: ToolIcon) -> IconName {
    match icon {
        ToolIcon::Stethoscope => IconName::Stethoscope,
        ToolIcon::FileSpreadsheet => IconName::FileSpreadsheet,
        ToolIcon::FileText => IconName::FileText,
        ToolIcon::FileCheck => IconName::FileCheck,
        ToolIcon::FolderOpen => IconName::FolderOpen,
        ToolIcon::WandSparkles => IconName::WandSparkles,
        ToolIcon::Download => IconName::Download,
        ToolIcon::Globe => IconName::Globe,
        ToolIcon::SlidersHorizontal => IconName::SlidersHorizontal,
        ToolIcon::Terminal => IconName::Terminal,
        ToolIcon::Table => IconName::Table,
        ToolIcon::ShieldCheck => IconName::ShieldCheck,
    }
}

/// Resolve the localized sidebar section heading [`TextKey`] for a [`ToolCategory`].
pub fn tool_category_title_key(category: ToolCategory) -> TextKey {
    match category {
        ToolCategory::PortalIntegrations => TextKey::NavCategoryPortalIntegrations,
        ToolCategory::LocalUtilities => TextKey::NavCategoryLocalUtilities,
        ToolCategory::DataAndReports => TextKey::NavCategoryDataAndReports,
    }
}

/// Deterministic titlebar tab [`ElementId`] name for a [`NavTarget`].
pub fn nav_target_element_id(target: &NavTarget) -> SharedString {
    match target {
        NavTarget::Tool {
            tool_id,
            workflow_id: Some(workflow_id),
        } => format!("ws-tab-tool-{tool_id}-{workflow_id}").into(),
        NavTarget::Tool {
            tool_id,
            workflow_id: None,
        } => format!("ws-tab-tool-{tool_id}").into(),
        NavTarget::ToolManager => "ws-tab-tool-manager".into(),
        NavTarget::History => "ws-tab-history".into(),
        NavTarget::Settings => "ws-tab-settings".into(),
        NavTarget::Guide => "ws-tab-guide".into(),
    }
}

/// Deterministic sidebar navigation [`ElementId`] for a [`NavTarget`].
pub fn nav_rail_element_id(target: &NavTarget) -> ElementId {
    match target {
        NavTarget::Tool {
            tool_id,
            workflow_id: Some(workflow_id),
        } => ElementId::Name(format!("nav-tool-{tool_id}-{workflow_id}").into()),
        NavTarget::Tool {
            tool_id,
            workflow_id: None,
        } => ElementId::Name(format!("nav-tool-{tool_id}").into()),
        NavTarget::ToolManager => ElementId::Name("nav-tool-manager".into()),
        NavTarget::History => ElementId::Name("nav-history".into()),
        NavTarget::Settings => ElementId::Name("nav-settings".into()),
        NavTarget::Guide => ElementId::Name("nav-help-guide".into()),
    }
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

/// Named group of [`NavRailItem`] entries (e.g. dynamic [`ToolCategory`] sections, `Tools`, `Help`).
pub struct NavRailSection {
    pub title: SharedString,
    pub items: Vec<NavRailItem>,
}

/// Linear-for-macOS monochrome left navigation sidebar supporting dynamic [`ToolCategory`]
/// sections, utility views (*Run History*, *Settings*), help items, and collapsed icon rail mode.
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

const CATEGORY_ORDER: [ToolCategory; 3] = [
    ToolCategory::PortalIntegrations,
    ToolCategory::LocalUtilities,
    ToolCategory::DataAndReports,
];

/// Build dynamic [`ToolCategory`] sections (hiding empty categories) followed by the
/// workspace utility section (*Run History*, *Settings*).
pub fn build_workspace_nav_sections(
    entries: &[ToolNavEntry],
    lang: Language,
    active: &NavTarget,
    disabled: bool,
    on_select: NavSelectHandler,
) -> Vec<NavRailSection> {
    let mut sections = Vec::new();

    for category in CATEGORY_ORDER {
        let items: Vec<NavRailItem> = entries
            .iter()
            .filter(|entry| entry.category == category)
            .map(|entry| {
                let target = entry.target.clone();
                let is_active = *active == target;
                let cb = on_select.clone();
                NavRailItem {
                    id: nav_rail_element_id(&target),
                    label: SharedString::from(entry.label.clone()),
                    icon: tool_icon_to_icon_name(entry.icon),
                    badge: None,
                    active: is_active,
                    disabled: disabled || entry.disabled,
                    on_click: Rc::new(move |window, cx| cb(target.clone(), window, cx)),
                }
            })
            .collect();

        if !items.is_empty() {
            sections.push(NavRailSection {
                title: SharedString::from(tr(lang, tool_category_title_key(category))),
                items,
            });
        }
    }

    let cb_hist = on_select.clone();
    let cb_settings = on_select;
    let utility_items = vec![
        NavRailItem {
            id: nav_rail_element_id(&NavTarget::History),
            label: SharedString::from(tr(lang, TextKey::NavHistory)),
            icon: IconName::Clock,
            badge: None,
            active: *active == NavTarget::History,
            disabled: false,
            on_click: Rc::new(move |window, cx| cb_hist(NavTarget::History, window, cx)),
        },
        NavRailItem {
            id: nav_rail_element_id(&NavTarget::Settings),
            label: SharedString::from(tr(lang, TextKey::NavSettings)),
            icon: IconName::Settings,
            badge: None,
            active: *active == NavTarget::Settings,
            disabled: false,
            on_click: Rc::new(move |window, cx| cb_settings(NavTarget::Settings, window, cx)),
        },
    ];

    sections.push(NavRailSection {
        title: SharedString::from(tr(lang, TextKey::NavGroupTools)),
        items: utility_items,
    });

    sections
}

/// Build the Linear sidebar "Help" navigation section (`User Guide`).
pub fn build_help_nav_section(
    lang: Language,
    active: &NavTarget,
    on_select: HelpActionHandler,
) -> NavRailSection {
    let entries = [(
        "nav-help-guide",
        TextKey::MenuUserGuide,
        IconName::BookOpen,
        NavHelpAction::UserGuide,
        *active == NavTarget::Guide,
    )];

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_target_element_id_is_deterministic_per_target() {
        assert_eq!(
            nav_target_element_id(&NavTarget::Tool {
                tool_id: "hssk".into(),
                workflow_id: Some("health-checkup".into()),
            })
            .as_ref(),
            "ws-tab-tool-hssk-health-checkup"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::Tool {
                tool_id: "pdf-merge".into(),
                workflow_id: None,
            })
            .as_ref(),
            "ws-tab-tool-pdf-merge"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::ToolManager).as_ref(),
            "ws-tab-tool-manager"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::History).as_ref(),
            "ws-tab-history"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::Settings).as_ref(),
            "ws-tab-settings"
        );
        assert_eq!(
            nav_target_element_id(&NavTarget::Guide).as_ref(),
            "ws-tab-guide"
        );
    }

    #[test]
    fn build_workspace_nav_sections_groups_by_category_and_hides_empty_categories() {
        let entries = vec![
            ToolNavEntry {
                target: NavTarget::Tool {
                    tool_id: "pdf-merge".into(),
                    workflow_id: None,
                },
                category: ToolCategory::LocalUtilities,
                label: "PDF Merger".into(),
                icon: ToolIcon::FileText,
                disabled: false,
            },
            ToolNavEntry {
                target: NavTarget::Tool {
                    tool_id: "hssk".into(),
                    workflow_id: Some("health-checkup".into()),
                },
                category: ToolCategory::PortalIntegrations,
                label: "Health Checkup".into(),
                icon: ToolIcon::Stethoscope,
                disabled: false,
            },
        ];

        let active = NavTarget::Tool {
            tool_id: "pdf-merge".into(),
            workflow_id: None,
        };
        let sections = build_workspace_nav_sections(
            &entries,
            Language::En,
            &active,
            false,
            Rc::new(|_, _, _| {}),
        );

        // PortalIntegrations + LocalUtilities + Tools (DataAndReports is omitted because empty).
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].title.as_ref(), "Portal Integrations");
        assert_eq!(sections[0].items.len(), 1);
        assert_eq!(sections[0].items[0].icon, IconName::Stethoscope);
        assert!(!sections[0].items[0].active);

        assert_eq!(sections[1].title.as_ref(), "Local Utilities");
        assert_eq!(sections[1].items.len(), 1);
        assert_eq!(sections[1].items[0].icon, IconName::FileText);
        assert!(sections[1].items[0].active);

        assert_eq!(sections[2].title.as_ref(), "Tools");
        assert_eq!(sections[2].items.len(), 2);
        assert_eq!(sections[2].items[0].label.as_ref(), "Run History");
        assert_eq!(sections[2].items[1].label.as_ref(), "Settings");
    }

    #[test]
    fn tool_icon_to_icon_name_covers_all_variants() {
        let pairs = [
            (ToolIcon::Stethoscope, IconName::Stethoscope),
            (ToolIcon::FileSpreadsheet, IconName::FileSpreadsheet),
            (ToolIcon::FileText, IconName::FileText),
            (ToolIcon::FileCheck, IconName::FileCheck),
            (ToolIcon::FolderOpen, IconName::FolderOpen),
            (ToolIcon::WandSparkles, IconName::WandSparkles),
            (ToolIcon::Download, IconName::Download),
            (ToolIcon::Globe, IconName::Globe),
            (ToolIcon::SlidersHorizontal, IconName::SlidersHorizontal),
            (ToolIcon::Terminal, IconName::Terminal),
            (ToolIcon::Table, IconName::Table),
            (ToolIcon::ShieldCheck, IconName::ShieldCheck),
        ];
        for (tool_icon, expected) in pairs {
            assert_eq!(tool_icon_to_icon_name(tool_icon), expected);
        }
    }
}
