use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, IntoElement as _, ParentElement as _, Styled as _, div, relative,
    rems,
};
use nexa_sdk::GuideSection;

use crate::shared::components::EmptyState;
use crate::shared::theme::recessed_bg;

/// Render a centered list of [`GuideSection`] cards, or an [`EmptyState`] when empty.
pub fn render_guide_sections(
    sections: &[GuideSection],
    empty_title: &'static str,
    cx: &App,
) -> AnyElement {
    let root = v_flex().w_full().max_w(rems(47.5)).mx_auto();
    if sections.is_empty() {
        return root
            .min_h_64()
            .child(EmptyState::new(IconName::BookOpen, empty_title))
            .into_any_element();
    }

    let theme = cx.theme();
    let recessed = recessed_bg(theme);
    let border = theme.border;
    let radius_lg = theme.radius_tokens().lg;

    root.gap_3()
        .children(sections.iter().map(|sec| {
            v_flex()
                .w_full()
                .p_4()
                .gap_2()
                .rounded(radius_lg)
                .border_1()
                .border_color(border)
                .bg(recessed)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary)
                        .child(sec.heading),
                )
                .child(
                    div()
                        .text_xs()
                        .line_height(relative(1.65))
                        .text_color(theme.foreground)
                        .child(sec.body),
                )
        }))
        .into_any_element()
}
