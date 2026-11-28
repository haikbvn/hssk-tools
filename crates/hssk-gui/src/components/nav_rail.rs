use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px,
};
use hssk_app::{ModuleRegistry, NavGroup};
use hssk_platform::events::Language;

use crate::app::root::NavTarget;
use crate::app::theme::surface_tint;
use crate::i18n::{TextKey, tr};

type NavClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
type NavSelectHandler = Rc<dyn Fn(NavTarget, &mut Window, &mut App) + 'static>;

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

/// Named group of [`NavRailItem`] entries (e.g. `Hồ sơ lâm sàng`, `Công cụ`).
pub struct NavRailSection {
    pub title: SharedString,
    pub items: Vec<NavRailItem>,
}

/// Grouped left navigation rail supporting dynamic [`ModuleRegistry`] clinical modules
/// and fixed utility views (*Lịch sử chạy*, *Cài đặt*).
#[derive(IntoElement)]
pub struct NavRail {
    sections: Vec<NavRailSection>,
    footer: Option<AnyElement>,
    width: Pixels,
}

impl NavRail {
    pub fn new(sections: Vec<NavRailSection>) -> Self {
        Self {
            sections,
            footer: None,
            width: px(228.0),
        }
    }

    pub fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl RenderOnce for NavRail {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let primary = theme.primary;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let secondary_hover = theme.secondary_hover;
        let muted = theme.muted;
        let border = theme.border;
        let popover = theme.popover;

        v_flex()
            .w(self.width)
            .flex_shrink_0()
            .h_full()
            .justify_between()
            .p(px(12.0))
            .border_r_1()
            .border_color(border)
            .bg(popover)
            .child(
                v_flex()
                    .gap(px(16.0))
                    .children(self.sections.into_iter().map(|section| {
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .px(px(10.0))
                                    .py(px(2.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(muted_fg)
                                    .child(section.title),
                            )
                            .children(section.items.into_iter().map(|item| {
                                let on_click = item.on_click.clone();
                                let active = item.active;
                                let disabled = item.disabled;
                                let item_fg = if active {
                                    primary
                                } else if disabled {
                                    muted_fg.alpha(0.5)
                                } else {
                                    fg
                                };

                                h_flex()
                                    .id(item.id)
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(px(8.0))
                                    .border_1()
                                    .border_color(if active {
                                        primary.alpha(0.35)
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .bg(if active {
                                        surface_tint(primary, is_dark)
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .when(!disabled, |this| {
                                        this.cursor_pointer().hover(move |s| {
                                            if active { s } else { s.bg(secondary_hover) }
                                        })
                                    })
                                    .when(!disabled, |this| {
                                        this.on_click(move |_, window, cx| {
                                            on_click(window, cx);
                                        })
                                    })
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .min_w_0()
                                            .child(
                                                Icon::new(item.icon)
                                                    .with_size(Size::Small)
                                                    .text_color(item_fg),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_sm()
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(item_fg)
                                                    .child(item.label),
                                            ),
                                    )
                                    .when_some(item.badge, |this, badge| {
                                        this.child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(999.0))
                                                .bg(muted)
                                                .text_xs()
                                                .text_color(muted_fg)
                                                .child(badge),
                                        )
                                    })
                            }))
                    })),
            )
            .when_some(self.footer, |this, footer| {
                this.child(
                    div()
                        .pt(px(12.0))
                        .border_t_1()
                        .border_color(border)
                        .child(footer),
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
            icon: IconName::FileSpreadsheet,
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
        icon: IconName::BookOpen,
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
