use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _,
    Window, div, px,
};

/// Single label/value pair displayed inside [`KeyValueGrid`].
#[derive(Debug, Clone)]
pub struct KeyValueItem {
    pub label: SharedString,
    pub value: SharedString,
    pub muted: bool,
}

impl KeyValueItem {
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            muted: false,
        }
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

/// Responsive key-value summary grid for facility metadata, autofill results, and run details.
#[derive(IntoElement)]
pub struct KeyValueGrid {
    items: Vec<KeyValueItem>,
    columns: usize,
}

impl KeyValueGrid {
    pub fn new(items: Vec<KeyValueItem>) -> Self {
        Self { items, columns: 2 }
    }

    pub fn columns(mut self, columns: usize) -> Self {
        self.columns = columns.max(1);
        self
    }
}

impl RenderOnce for KeyValueGrid {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let bg = theme.popover;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;

        let mut grid = v_flex()
            .w_full()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(border)
            .bg(bg);

        for chunk in self.items.chunks(self.columns) {
            let mut row = h_flex().w_full().gap(px(12.0));
            for item in chunk {
                row = row.child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .truncate()
                                .child(item.label.clone()),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if item.muted { muted_fg } else { fg })
                                .truncate()
                                .child(item.value.clone()),
                        ),
                );
            }
            grid = grid.child(row);
        }

        grid
    }
}
