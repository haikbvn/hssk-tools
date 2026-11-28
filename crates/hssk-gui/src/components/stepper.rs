use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

/// Single step descriptor rendered by [`SafetyStepper`].
#[derive(Debug, Clone)]
pub struct SafetyStep {
    pub label: SharedString,
    pub completed: bool,
    pub danger_active: bool,
}

impl SafetyStep {
    pub fn new(label: impl Into<SharedString>, completed: bool, danger_active: bool) -> Self {
        Self {
            label: label.into(),
            completed,
            danger_active,
        }
    }
}

/// Horizontal pill stepper showing clinical safety readiness stages (`Login -> File -> Validated -> Dry-run / Commit`).
#[derive(IntoElement)]
pub struct SafetyStepper {
    steps: Vec<SafetyStep>,
}

impl SafetyStepper {
    pub fn new(steps: Vec<SafetyStep>) -> Self {
        Self { steps }
    }
}

impl RenderOnce for SafetyStepper {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let bg = theme.background;
        let primary = theme.primary;
        let danger = theme.danger;
        let muted = theme.muted;
        let muted_fg = theme.muted_foreground;

        let mut row = h_flex()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(5.0))
            .rounded(px(999.0))
            .border_1()
            .border_color(border)
            .bg(bg);

        let total = self.steps.len();
        for (idx, step) in self.steps.into_iter().enumerate() {
            let dot_bg = if step.danger_active {
                danger
            } else if step.completed {
                primary
            } else {
                muted
            };
            let text_fg = if step.danger_active {
                danger
            } else if step.completed {
                primary
            } else {
                muted_fg
            };

            row = row.child(
                h_flex()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .size(px(16.0))
                            .rounded(px(999.0))
                            .bg(dot_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(step.completed, |this| {
                                this.child(
                                    Icon::new(IconName::Check)
                                        .with_size(Size::XSmall)
                                        .text_color(gpui_kit::white()),
                                )
                            })
                            .when(!step.completed && step.danger_active, |this| {
                                this.child(
                                    Icon::new(IconName::TriangleAlert)
                                        .with_size(Size::XSmall)
                                        .text_color(gpui_kit::white()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if step.completed || step.danger_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(text_fg)
                            .child(step.label),
                    ),
            );

            if idx + 1 < total {
                row = row.child(div().text_xs().text_color(muted_fg.alpha(0.6)).child("→"));
            }
        }

        row
    }
}
