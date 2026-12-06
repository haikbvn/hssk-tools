use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
};

use crate::shared::theme::{SemanticTone, production_banner_colors, surface_tint, tone_color};

/// Severity style for [`ErrorBanner`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorBannerKind {
    Info,
    Success,
    Warning,
    Error,
    Production,
}

type BannerClickHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// Optional inline action button rendered at the trailing edge of [`ErrorBanner`].
pub struct BannerAction {
    pub id: ElementId,
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub on_click: BannerClickHandler,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BannerActionStyle {
    Secondary,
    Primary,
    DangerOutline,
}

struct StyledBannerAction {
    action: BannerAction,
    style: BannerActionStyle,
}

/// Inline status, warning, error, or high-contrast live-mode banner.
#[derive(IntoElement)]
pub struct ErrorBanner {
    id: ElementId,
    kind: ErrorBannerKind,
    message: SharedString,
    actions: Vec<StyledBannerAction>,
    on_dismiss: Option<(ElementId, BannerClickHandler)>,
}

impl ErrorBanner {
    #[track_caller]
    pub fn new(kind: ErrorBannerKind, message: impl Into<SharedString>) -> Self {
        Self {
            id: ElementId::CodeLocation(*std::panic::Location::caller()),
            kind,
            message: message.into(),
            actions: Vec::new(),
            on_dismiss: None,
        }
    }

    #[allow(dead_code)]
    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }

    pub fn action(mut self, action: BannerAction) -> Self {
        self.actions.push(StyledBannerAction {
            action,
            style: BannerActionStyle::Secondary,
        });
        self
    }

    #[allow(dead_code)]
    pub fn primary_action(mut self, action: BannerAction) -> Self {
        self.actions.push(StyledBannerAction {
            action,
            style: BannerActionStyle::Primary,
        });
        self
    }

    #[allow(dead_code)]
    pub fn danger_action(mut self, action: BannerAction) -> Self {
        self.actions.push(StyledBannerAction {
            action,
            style: BannerActionStyle::DangerOutline,
        });
        self
    }

    pub fn on_dismiss(
        mut self,
        id: impl Into<ElementId>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_dismiss = Some((id.into(), Rc::new(handler)));
        self
    }
}

impl RenderOnce for ErrorBanner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let radius_md = theme.radius_tokens().md;

        let (bg, fg, border, icon) = match self.kind {
            ErrorBannerKind::Production => {
                let (bg, fg, border) = production_banner_colors(theme);
                (bg, fg, border, IconName::TriangleAlert)
            }
            ErrorBannerKind::Error => {
                let c = tone_color(theme, SemanticTone::Danger);
                (
                    surface_tint(c, is_dark),
                    c,
                    c.alpha(0.35),
                    IconName::CircleAlert,
                )
            }
            ErrorBannerKind::Warning => {
                let c = tone_color(theme, SemanticTone::Warning);
                (
                    surface_tint(c, is_dark),
                    c,
                    c.alpha(0.35),
                    IconName::TriangleAlert,
                )
            }
            ErrorBannerKind::Success => {
                let c = tone_color(theme, SemanticTone::Success);
                (
                    surface_tint(c, is_dark),
                    c,
                    c.alpha(0.35),
                    IconName::CircleCheck,
                )
            }
            ErrorBannerKind::Info => {
                let c = tone_color(theme, SemanticTone::Info);
                (surface_tint(c, is_dark), c, c.alpha(0.35), IconName::Info)
            }
        };

        h_flex()
            .id(self.id)
            .role(Role::Alert)
            .items_center()
            .justify_between()
            .gap_2p5()
            .px_3()
            .py_1p5()
            .rounded(radius_md)
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(Icon::new(icon).with_size(Size::XSmall).text_color(fg))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_weight(if self.kind == ErrorBannerKind::Production {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(fg)
                            .child(self.message),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .children(self.actions.into_iter().map(|styled| {
                        let act = styled.action;
                        let cb = act.on_click.clone();
                        let mut btn = match styled.style {
                            BannerActionStyle::Secondary => Button::new(act.id).secondary(),
                            BannerActionStyle::Primary => Button::new(act.id).primary(),
                            BannerActionStyle::DangerOutline => {
                                Button::new(act.id).danger().outline()
                            }
                        }
                        .compact()
                        .xsmall()
                        .label(act.label);
                        if let Some(ic) = act.icon {
                            btn = btn.icon(ic);
                        }
                        btn.on_click(move |_, window, cx| cb(window, cx))
                    }))
                    .when_some(self.on_dismiss, |this, (id, cb)| {
                        this.child(
                            Button::new(id)
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::Close)
                                .accessibility_label("Dismiss")
                                .on_click(move |_, window, cx| cb(window, cx)),
                        )
                    }),
            )
    }
}
