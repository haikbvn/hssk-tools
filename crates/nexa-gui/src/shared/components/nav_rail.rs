use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, ThemeStyled as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    Length, ParentElement as _, Pixels, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use nexa_app::ManagedToolSnapshot;
use nexa_platform::events::Language;
use nexa_sdk::{ToolCategory, ToolIcon};

use crate::i18n::{TextKey, tr};
use crate::tools::{NavTarget, ToolNavEntry};

/// Default expanded left sidebar width in `rem` units (shared with `TitlebarTabStrip`).
pub const NAV_RAIL_WIDTH_REMS: f32 = 13.75;
/// Collapsed icon-only sidebar width in `rem` units.
pub const NAV_RAIL_COLLAPSED_WIDTH_REMS: f32 = 3.25;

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
            rems(NAV_RAIL_COLLAPSED_WIDTH_REMS).into()
        } else {
            self.width
                .map(Length::from)
                .unwrap_or_else(|| rems(NAV_RAIL_WIDTH_REMS).into())
        };
        let has_header = self.header.is_some();

        let item_focus_handles: Vec<Vec<FocusHandle>> = self
            .sections
            .iter()
            .map(|sec| {
                sec.items
                    .iter()
                    .map(|item| {
                        window
                            .use_keyed_state((item.id.clone(), "focus"), cx, |_, cx| {
                                cx.focus_handle().tab_stop(!item.disabled)
                            })
                            .read(cx)
                            .clone()
                            .tab_stop(!item.disabled)
                    })
                    .collect()
            })
            .collect();
        let enabled_handles: Vec<FocusHandle> = self
            .sections
            .iter()
            .zip(item_focus_handles.iter())
            .flat_map(|(sec, handles)| {
                sec.items
                    .iter()
                    .zip(handles.iter())
                    .filter(|(item, _)| !item.disabled)
                    .map(|(_, h)| h.clone())
            })
            .collect();
        let mut flat_enabled_pos: Vec<Vec<Option<usize>>> = Vec::with_capacity(self.sections.len());
        let mut cursor = 0usize;
        for sec in &self.sections {
            let mut row = Vec::with_capacity(sec.items.len());
            for item in &sec.items {
                if item.disabled {
                    row.push(None);
                } else {
                    row.push(Some(cursor));
                    cursor += 1;
                }
            }
            flat_enabled_pos.push(row);
        }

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
                                                    .h_px()
                                                    .bg(border.alpha(0.8)),
                                            )
                                        })
                                        .children(section.items.into_iter().enumerate().map(
                                            |(item_idx, item)| {
                                                let on_click = item.on_click.clone();
                                                let active = item.active;
                                                let disabled = item.disabled;
                                                let tooltip_label = item.label.clone();
                                                let aria_label = item.label.clone();
                                                let focus_handle =
                                                    item_focus_handles[sec_idx][item_idx].clone();
                                                let enabled_idx =
                                                    flat_enabled_pos[sec_idx][item_idx];
                                                let nav_handles = enabled_handles.clone();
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
                                                    .when(collapsed, |el| {
                                                        el.justify_center().px_0()
                                                    })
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
                                                            if event.keystroke.modifiers.modified()
                                                            {
                                                                return;
                                                            }
                                                            let count = nav_handles.len();
                                                            match event.keystroke.key.as_str() {
                                                                "enter" | "space" => {
                                                                    cx.stop_propagation();
                                                                    on_click_key(window, cx);
                                                                }
                                                                "up" if count > 1 => {
                                                                    if let Some(ix) = enabled_idx {
                                                                        cx.stop_propagation();
                                                                        let prev = if ix == 0 {
                                                                            count - 1
                                                                        } else {
                                                                            ix - 1
                                                                        };
                                                                        nav_handles[prev]
                                                                            .focus(window, cx);
                                                                    }
                                                                }
                                                                "down" if count > 1 => {
                                                                    if let Some(ix) = enabled_idx {
                                                                        cx.stop_propagation();
                                                                        let next = (ix + 1) % count;
                                                                        nav_handles[next]
                                                                            .focus(window, cx);
                                                                    }
                                                                }
                                                                "home" if count > 1 => {
                                                                    cx.stop_propagation();
                                                                    nav_handles[0]
                                                                        .focus(window, cx);
                                                                }
                                                                "end" if count > 1 => {
                                                                    cx.stop_propagation();
                                                                    nav_handles[count - 1]
                                                                        .focus(window, cx);
                                                                }
                                                                _ => {}
                                                            }
                                                        })
                                                    })
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .when(!collapsed, |el| {
                                                                el.gap_2().min_w_0()
                                                            })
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
                                            },
                                        ))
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

/// Build dynamic **`Pinned`** and [`ToolCategory`] sections (hiding empty categories and
/// disabled tools, deduplicating [`NavTarget`]s) followed by the workspace utility section
/// (*Run History*, *Settings*, *Manage Tools*).
pub fn build_workspace_nav_sections(
    snapshots: &[ManagedToolSnapshot],
    entries: &[ToolNavEntry],
    lang: Language,
    active: &NavTarget,
    disabled: bool,
    on_select: NavSelectHandler,
) -> Vec<NavRailSection> {
    let mut sections = Vec::new();
    let mut seen_targets = HashSet::new();

    let make_item = |entry: &ToolNavEntry| {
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
    };

    let mut pinned_snaps: Vec<&ManagedToolSnapshot> = snapshots
        .iter()
        .filter(|snap| snap.enabled && snap.pinned)
        .collect();
    pinned_snaps.sort_by_key(|snap| (snap.sort_order.unwrap_or(i64::MAX), snap.registration_index));

    let mut pinned_items = Vec::new();
    for snap in pinned_snaps {
        for entry in entries
            .iter()
            .filter(|e| e.target.tool_id() == Some(snap.id()))
        {
            if seen_targets.insert(entry.target.clone()) {
                pinned_items.push(make_item(entry));
            }
        }
    }
    if !pinned_items.is_empty() {
        sections.push(NavRailSection {
            title: SharedString::from(tr(lang, TextKey::NavCategoryPinned)),
            items: pinned_items,
        });
    }

    for category in CATEGORY_ORDER {
        let mut cat_snaps: Vec<&ManagedToolSnapshot> = snapshots
            .iter()
            .filter(|snap| snap.enabled && !snap.pinned && snap.category() == category)
            .collect();
        cat_snaps
            .sort_by_key(|snap| (snap.sort_order.unwrap_or(i64::MAX), snap.registration_index));

        let mut items = Vec::new();
        for snap in cat_snaps {
            for entry in entries
                .iter()
                .filter(|e| e.target.tool_id() == Some(snap.id()))
            {
                if seen_targets.insert(entry.target.clone()) {
                    items.push(make_item(entry));
                }
            }
        }

        if !items.is_empty() {
            sections.push(NavRailSection {
                title: SharedString::from(tr(lang, tool_category_title_key(category))),
                items,
            });
        }
    }

    let cb_hist = on_select.clone();
    let cb_settings = on_select.clone();
    let cb_mgr = on_select;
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
        NavRailItem {
            id: nav_rail_element_id(&NavTarget::ToolManager),
            label: SharedString::from(tr(lang, TextKey::NavToolManager)),
            icon: IconName::SlidersHorizontal,
            badge: None,
            active: *active == NavTarget::ToolManager,
            disabled: false,
            on_click: Rc::new(move |window, cx| cb_mgr(NavTarget::ToolManager, window, cx)),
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
    use std::path::PathBuf;

    use nexa_sdk::{AuthRequirement, ToolAuthStatus, ToolCapabilities, ToolDescriptor};

    use super::*;

    fn test_snapshot(
        id: &'static str,
        category: ToolCategory,
        icon: ToolIcon,
        enabled: bool,
        pinned: bool,
        sort_order: Option<i64>,
        registration_index: usize,
    ) -> ManagedToolSnapshot {
        ManagedToolSnapshot {
            descriptor: ToolDescriptor {
                id,
                cli_command: id,
                category,
                icon,
                auth: AuthRequirement::None,
                capabilities: ToolCapabilities {
                    runs_offline: true,
                    uses_network: false,
                    supports_batch_jobs: false,
                    records_run_history: false,
                    has_cli: true,
                    has_gui: true,
                },
            },
            display_name: id.to_string(),
            description: String::new(),
            enabled,
            pinned,
            sort_order,
            registration_index,
            auth_status: ToolAuthStatus::NotRequired,
            workflows: Vec::new(),
            cached_catalog_count: 0,
            kv_entry_count: 0,
            config_dir: PathBuf::new(),
            output_dir: PathBuf::new(),
        }
    }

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
        let snapshots = vec![
            test_snapshot(
                "pdf-merge",
                ToolCategory::LocalUtilities,
                ToolIcon::FileText,
                true,
                false,
                None,
                0,
            ),
            test_snapshot(
                "hssk",
                ToolCategory::PortalIntegrations,
                ToolIcon::Stethoscope,
                true,
                false,
                None,
                1,
            ),
        ];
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
            &snapshots,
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
        assert_eq!(sections[2].items.len(), 3);
        assert_eq!(sections[2].items[0].label.as_ref(), "Run History");
        assert_eq!(sections[2].items[1].label.as_ref(), "Settings");
        assert_eq!(sections[2].items[2].label.as_ref(), "Manage Tools");
        assert_eq!(sections[2].items[2].icon, IconName::SlidersHorizontal);
        assert_eq!(
            sections[2].items[2].id,
            ElementId::Name("nav-tool-manager".into())
        );
    }

    #[test]
    fn build_workspace_nav_sections_curates_pinned_order_hides_disabled_and_keeps_utilities() {
        let snapshots = vec![
            test_snapshot(
                "local-b",
                ToolCategory::LocalUtilities,
                ToolIcon::FolderOpen,
                true,
                false,
                Some(1),
                0,
            ),
            test_snapshot(
                "local-a",
                ToolCategory::LocalUtilities,
                ToolIcon::FileText,
                true,
                false,
                Some(0),
                1,
            ),
            test_snapshot(
                "pinned-tool",
                ToolCategory::PortalIntegrations,
                ToolIcon::Globe,
                true,
                true,
                Some(0),
                2,
            ),
            test_snapshot(
                "disabled-pinned",
                ToolCategory::PortalIntegrations,
                ToolIcon::ShieldCheck,
                false,
                true,
                Some(1),
                3,
            ),
            test_snapshot(
                "disabled-report",
                ToolCategory::DataAndReports,
                ToolIcon::Table,
                false,
                false,
                None,
                4,
            ),
        ];
        let entries = vec![
            ToolNavEntry {
                target: NavTarget::tool("local-b", None),
                category: ToolCategory::LocalUtilities,
                label: "Local B".into(),
                icon: ToolIcon::FolderOpen,
                disabled: false,
            },
            ToolNavEntry {
                target: NavTarget::tool("local-a", None),
                category: ToolCategory::LocalUtilities,
                label: "Local A".into(),
                icon: ToolIcon::FileText,
                disabled: false,
            },
            ToolNavEntry {
                target: NavTarget::tool("pinned-tool", None),
                category: ToolCategory::PortalIntegrations,
                label: "Pinned Portal".into(),
                icon: ToolIcon::Globe,
                disabled: false,
            },
            ToolNavEntry {
                target: NavTarget::tool("disabled-pinned", None),
                category: ToolCategory::PortalIntegrations,
                label: "Disabled Pinned".into(),
                icon: ToolIcon::ShieldCheck,
                disabled: false,
            },
            ToolNavEntry {
                target: NavTarget::tool("disabled-report", None),
                category: ToolCategory::DataAndReports,
                label: "Disabled Report".into(),
                icon: ToolIcon::Table,
                disabled: false,
            },
        ];

        let sections = build_workspace_nav_sections(
            &snapshots,
            &entries,
            Language::En,
            &NavTarget::ToolManager,
            false,
            Rc::new(|_, _, _| {}),
        );

        // Expect: Pinned + LocalUtilities + Tools (PortalIntegrations empty after pinning; DataAndReports disabled).
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].title.as_ref(), "Pinned");
        assert_eq!(sections[0].items.len(), 1);
        assert_eq!(sections[0].items[0].label.as_ref(), "Pinned Portal");

        assert_eq!(sections[1].title.as_ref(), "Local Utilities");
        assert_eq!(sections[1].items.len(), 2);
        // Preserves sort_order: local-a (0) before local-b (1).
        assert_eq!(sections[1].items[0].label.as_ref(), "Local A");
        assert_eq!(sections[1].items[1].label.as_ref(), "Local B");

        assert_eq!(sections[2].title.as_ref(), "Tools");
        assert_eq!(sections[2].items.len(), 3);
        assert!(sections[2].items[2].active); // ToolManager is active

        // When zero tools are enabled, Manage Tools / History / Settings remain accessible.
        let all_disabled: Vec<ManagedToolSnapshot> = snapshots
            .into_iter()
            .map(|mut s| {
                s.enabled = false;
                s
            })
            .collect();
        let empty_sections = build_workspace_nav_sections(
            &all_disabled,
            &entries,
            Language::Vi,
            &NavTarget::ToolManager,
            false,
            Rc::new(|_, _, _| {}),
        );
        assert_eq!(empty_sections.len(), 1);
        assert_eq!(empty_sections[0].items.len(), 3);
        assert_eq!(empty_sections[0].items[2].label.as_ref(), "Quản lý công cụ");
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

    #[test]
    fn nav_rail_width_constants_match_desktop_defaults() {
        const { assert!(NAV_RAIL_COLLAPSED_WIDTH_REMS > 0.0) };
        const { assert!(NAV_RAIL_WIDTH_REMS > NAV_RAIL_COLLAPSED_WIDTH_REMS) };
        assert_eq!(NAV_RAIL_WIDTH_REMS.to_bits(), 13.75_f32.to_bits());
    }
}
