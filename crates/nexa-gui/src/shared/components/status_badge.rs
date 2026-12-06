use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div,
};

use crate::shared::theme::{SemanticTone, pill_bg, tone_color};

/// Compact clinical status pill with semantic tone coloring and optional dot or icon.
#[derive(IntoElement)]
pub struct StatusBadge {
    label: SharedString,
    tone: SemanticTone,
    icon: Option<IconName>,
    show_dot: bool,
}

impl StatusBadge {
    pub fn new(label: impl Into<SharedString>, tone: SemanticTone) -> Self {
        Self {
            label: label.into(),
            tone,
            icon: None,
            show_dot: false,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn dot(mut self) -> Self {
        self.show_dot = true;
        self
    }
}

impl RenderOnce for StatusBadge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let fg = tone_color(theme, self.tone);
        let bg = pill_bg(theme, self.tone);
        let radius_full = theme.radius_full();

        h_flex()
            .items_center()
            .h_5()
            .gap_1p5()
            .px_2()
            .rounded(radius_full)
            .border_1()
            .border_color(fg.alpha(0.28))
            .bg(bg)
            .when(self.show_dot && self.icon.is_none(), |this| {
                this.child(div().size_1p5().rounded(radius_full).bg(fg))
            })
            .when_some(self.icon, |this, icon| {
                this.child(Icon::new(icon).with_size(Size::XSmall).text_color(fg))
            })
            .child(
                div()
                    .text_xs()
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .child(self.label),
            )
    }
}
