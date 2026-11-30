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

/// Linear-style inline horizontal safety stepper showing clinical readiness stages
/// (`Login — File — Validated — Dry-run / Commit`) with 14px status dots and 12px hairline connectors.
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
        let primary = theme.primary;
        let primary_fg = theme.primary_foreground;
        let danger = theme.danger;
        let danger_fg = theme.danger_foreground;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let connector = theme.input;
        let radius_full = theme.radius_full();

        let mut row = h_flex().items_center().gap_2();

        let total = self.steps.len();
        for (idx, step) in self.steps.into_iter().enumerate() {
            let dot_fill = if step.danger_active {
                danger
            } else if step.completed {
                primary
            } else {
                gpui_kit::transparent_black()
            };
            let dot_border = if step.danger_active {
                danger
            } else if step.completed {
                primary
            } else {
                connector
            };
            let text_fg = if step.danger_active {
                danger
            } else if step.completed {
                fg
            } else {
                muted_fg
            };

            row = row.child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .size_3p5()
                            .rounded(radius_full)
                            .border_1()
                            .border_color(dot_border)
                            .bg(dot_fill)
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(step.completed, |this| {
                                this.child(
                                    Icon::new(IconName::Check)
                                        .with_size(Size::XSmall)
                                        .text_color(primary_fg),
                                )
                            })
                            .when(!step.completed && step.danger_active, |this| {
                                this.child(
                                    Icon::new(IconName::TriangleAlert)
                                        .with_size(Size::XSmall)
                                        .text_color(danger_fg),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .whitespace_nowrap()
                            .font_weight(if step.completed || step.danger_active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(text_fg)
                            .child(step.label),
                    ),
            );

            if idx + 1 < total {
                row = row.child(
                    div()
                        .w_3()
                        // 1px physical hairline connector.
                        .h(px(1.0))
                        .bg(connector),
                );
            }
        }

        row
    }
}
