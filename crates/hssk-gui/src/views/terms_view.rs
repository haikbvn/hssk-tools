use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, px,
};
use hssk_platform::events::Language;

use crate::app::theme::surface_tint;
use crate::i18n::{TextKey, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermsEvent {
    Accepted,
    Declined,
    LanguageChanged(Language),
}

pub struct TermsView {
    lang: Language,
    active_tab: usize,
}

impl EventEmitter<TermsEvent> for TermsView {}

impl TermsView {
    pub fn new(lang: Language) -> Self {
        Self {
            lang,
            active_tab: 0,
        }
    }

    fn toggle_language(&mut self, cx: &mut Context<Self>) {
        self.lang = self.lang.toggled();
        cx.emit(TermsEvent::LanguageChanged(self.lang));
        cx.notify();
    }

    fn current_body(&self) -> &'static str {
        match self.active_tab {
            0 => tr(self.lang, TextKey::TermsBodyResponsibility),
            1 => tr(self.lang, TextKey::TermsBodyPrivacy),
            _ => tr(self.lang, TextKey::TermsBodySecurity),
        }
    }
}

impl Render for TermsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let lang = self.lang;

        let tab_bar = TabBar::new("terms-tabs")
            .segmented()
            .with_size(Size::Small)
            .selected_index(self.active_tab)
            .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                this.active_tab = *idx;
                cx.notify();
            }))
            .child(Tab::new().label(tr(lang, TextKey::TermsTabResponsibility)))
            .child(Tab::new().label(tr(lang, TextKey::TermsTabPrivacy)))
            .child(Tab::new().label(tr(lang, TextKey::TermsTabSecurity)));

        div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .p(px(28.0))
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(720.0))
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_md()
                    .overflow_hidden()
                    // Header
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .px(px(24.0))
                            .py(px(20.0))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(38.0))
                                            .rounded(px(10.0))
                                            .bg(surface_tint(theme.primary, is_dark))
                                            .text_color(theme.primary)
                                            .child(
                                                Icon::new(IconName::CircleCheck)
                                                    .with_size(Size::Medium),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_base()
                                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                    .child(tr(lang, TextKey::TermsTitle)),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(theme.muted_foreground)
                                                    .child(tr(lang, TextKey::TermsSubtitle)),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("terms-lang-toggle")
                                    .ghost()
                                    .compact()
                                    .icon(IconName::Globe)
                                    .label(tr(lang, TextKey::LangSwitchLabel))
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.toggle_language(cx);
                                    })),
                            ),
                    )
                    // Tab strip + scrollable content
                    .child(
                        v_flex().p(px(24.0)).gap(px(16.0)).child(tab_bar).child(
                            div()
                                .id("terms-body-scroll")
                                .h(px(230.0))
                                .p(px(16.0))
                                .rounded(px(10.0))
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.background)
                                .overflow_y_scrollbar()
                                .text_sm()
                                .line_height(px(22.0))
                                .child(self.current_body()),
                        ),
                    )
                    // Footer
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .px(px(24.0))
                            .py(px(16.0))
                            .border_t_1()
                            .border_color(theme.border)
                            .bg(theme.background)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr(lang, TextKey::AppSubtitle)),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        Button::new("terms-decline")
                                            .secondary()
                                            .label(tr(lang, TextKey::TermsDecline))
                                            .on_click(cx.listener(|_this, _, _window, cx| {
                                                cx.emit(TermsEvent::Declined);
                                            })),
                                    )
                                    .child(
                                        Button::new("terms-accept")
                                            .primary()
                                            .icon(IconName::Check)
                                            .label(tr(lang, TextKey::TermsAccept))
                                            .on_click(cx.listener(|_this, _, _window, cx| {
                                                cx.emit(TermsEvent::Accepted);
                                            })),
                                    ),
                            ),
                    ),
            )
    }
}
