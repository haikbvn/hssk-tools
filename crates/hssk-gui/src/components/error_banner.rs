use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

use crate::app::theme::{SemanticTone, production_banner_colors, surface_tint, tone_color};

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

/// Inline status, warning, error, or high-contrast PRODUCTION banner.
#[derive(IntoElement)]
pub struct ErrorBanner {
    kind: ErrorBannerKind,
    message: SharedString,
    action: Option<BannerAction>,
    on_dismiss: Option<(ElementId, BannerClickHandler)>,
}

impl ErrorBanner {
    pub fn new(kind: ErrorBannerKind, message: impl Into<SharedString>) -> Self {
        Self {
            kind,
            message: message.into(),
            action: None,
            on_dismiss: None,
        }
    }

    pub fn action(mut self, action: BannerAction) -> Self {
        self.action = Some(action);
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
                    c.alpha(0.45),
                    IconName::CircleAlert,
                )
            }
            ErrorBannerKind::Warning => {
                let c = tone_color(theme, SemanticTone::Warning);
                (
                    surface_tint(c, is_dark),
                    c,
                    c.alpha(0.45),
                    IconName::TriangleAlert,
                )
            }
            ErrorBannerKind::Success => {
                let c = tone_color(theme, SemanticTone::Success);
                (
                    surface_tint(c, is_dark),
                    c,
                    c.alpha(0.45),
                    IconName::CircleCheck,
                )
            }
            ErrorBannerKind::Info => {
                let c = tone_color(theme, SemanticTone::Info);
                (surface_tint(c, is_dark), c, c.alpha(0.45), IconName::Info)
            }
        };

        h_flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(bg)
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .min_w_0()
                    .child(Icon::new(icon).with_size(Size::Small).text_color(fg))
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
                    .items_center()
                    .gap(px(6.0))
                    .when_some(self.action, |this, act| {
                        let cb = act.on_click.clone();
                        let mut btn = Button::new(act.id)
                            .secondary()
                            .compact()
                            .small()
                            .label(act.label);
                        if let Some(ic) = act.icon {
                            btn = btn.icon(ic);
                        }
                        this.child(btn.on_click(move |_, window, cx| cb(window, cx)))
                    })
                    .when_some(self.on_dismiss, |this, (id, cb)| {
                        this.child(
                            Button::new(id)
                                .ghost()
                                .compact()
                                .small()
                                .icon(IconName::Close)
                                .on_click(move |_, window, cx| cb(window, cx)),
                        )
                    }),
            )
    }
}
