use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, px,
};

/// Centered clinical empty-state panel with icon, title, description, and optional action slot.
#[derive(IntoElement)]
pub struct EmptyState {
    icon: IconName,
    title: SharedString,
    description: Option<SharedString>,
    action: Option<AnyElement>,
}

impl EmptyState {
    pub fn new(icon: IconName, title: impl Into<SharedString>) -> Self {
        Self {
            icon,
            title: title.into(),
            description: None,
            action: None,
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }
}

impl RenderOnce for EmptyState {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();

        v_flex()
            .w_full()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .p(px(28.0))
            .rounded(px(12.0))
            .border_1()
            .border_dashed()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_center()
            .child(
                div()
                    .size(px(40.0))
                    .rounded(px(999.0))
                    .bg(theme.muted)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(self.icon)
                            .with_size(Size::Medium)
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(self.title),
            )
            .when_some(self.description, |this, desc| {
                this.child(
                    div()
                        .max_w(px(420.0))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(desc),
                )
            })
            .when_some(self.action, |this, action| {
                this.child(div().pt(px(4.0)).child(action))
            })
    }
}
