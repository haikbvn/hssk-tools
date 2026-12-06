use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Window, div, rems,
};

/// Centered Linear-style empty-state panel with icon, title, description, and optional action slot.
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
        let radius_lg = theme.radius_tokens().lg;

        v_flex()
            .w_full()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .p_6()
            .text_center()
            .child(
                div()
                    .size_9()
                    .rounded(radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(self.icon)
                            .with_size(Size::Small)
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground)
                    .child(self.title),
            )
            .when_some(self.description, |this, desc| {
                this.child(
                    div()
                        .max_w(rems(25.0))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(desc),
                )
            })
            .when_some(self.action, |this, action| {
                this.child(div().pt_1().child(action))
            })
    }
}
