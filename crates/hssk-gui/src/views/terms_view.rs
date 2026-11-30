use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _,
    Render, Styled as _, StyledImage as _, Window, div, img, relative, rems,
};
use hssk_platform::events::Language;
use hssk_platform::ui_settings::ThemePreference;

use crate::app::assets::ASSET_APP_ICON;
use crate::app::theme::{recessed_bg, strong_border};
use crate::components::TitlebarTabStrip;
use crate::i18n::{TextKey, tr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermsEvent {
    Accepted,
    Declined,
    LanguageChanged(Language),
    ThemeChanged(ThemePreference),
}

pub struct TermsView {
    lang: Language,
    theme_pref: ThemePreference,
    active_tab: usize,
}

impl EventEmitter<TermsEvent> for TermsView {}

fn next_theme(pref: ThemePreference) -> ThemePreference {
    match pref {
        ThemePreference::System => ThemePreference::Light,
        ThemePreference::Light => ThemePreference::Dark,
        ThemePreference::Dark => ThemePreference::System,
    }
}

fn theme_icon(pref: ThemePreference) -> IconName {
    match pref {
        ThemePreference::System => IconName::Monitor,
        ThemePreference::Light => IconName::Sun,
        ThemePreference::Dark => IconName::Moon,
    }
}

fn theme_label(lang: Language, pref: ThemePreference) -> &'static str {
    match pref {
        ThemePreference::System => tr(lang, TextKey::ThemeSystem),
        ThemePreference::Light => tr(lang, TextKey::ThemeLight),
        ThemePreference::Dark => tr(lang, TextKey::ThemeDark),
    }
}

impl TermsView {
    pub fn new(lang: Language, theme_pref: ThemePreference) -> Self {
        Self {
            lang,
            theme_pref,
            active_tab: 0,
        }
    }

    fn toggle_language(&mut self, cx: &mut Context<Self>) {
        self.lang = self.lang.toggled();
        cx.emit(TermsEvent::LanguageChanged(self.lang));
        cx.notify();
    }

    fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_pref = next_theme(self.theme_pref);
        cx.emit(TermsEvent::ThemeChanged(self.theme_pref));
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
        let lang = self.lang;
        let theme_pref = self.theme_pref;
        let tabs = TabBar::new("terms-tabs")
            .underline()
            .with_size(Size::Small)
            .w_full()
            .px_5()
            .selected_index(self.active_tab)
            .on_click(cx.listener(|this, idx: &usize, _window, cx| {
                this.active_tab = *idx;
                cx.notify();
            }))
            .child(Tab::new().label(tr(lang, TextKey::TermsTabResponsibility)))
            .child(Tab::new().label(tr(lang, TextKey::TermsTabPrivacy)))
            .child(Tab::new().label(tr(lang, TextKey::TermsTabSecurity)));

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitlebarTabStrip::new().center_title("HSSK Tools"))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(rems(41.25))
                            .rounded(theme.radius_tokens().xl)
                            .border_1()
                            .border_color(strong_border(theme))
                            .bg(theme.popover)
                            .overflow_hidden()
                            // Header
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .px_5()
                                    .py_4()
                                    .border_b_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_3()
                                            .min_w_0()
                                            .flex_1()
                                            .child(
                                                img(ASSET_APP_ICON)
                                                    .size_9()
                                                    .object_fit(ObjectFit::Contain)
                                                    .rounded(theme.radius_tokens().lg)
                                                    .flex_shrink_0(),
                                            )
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(
                                                                gpui_kit::FontWeight::SEMIBOLD,
                                                            )
                                                            .text_color(theme.foreground)
                                                            .child(tr(lang, TextKey::TermsTitle)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(tr(
                                                                lang,
                                                                TextKey::TermsSubtitle,
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1()
                                            .flex_shrink_0()
                                            .child(
                                                Button::new("terms-theme-toggle")
                                                    .ghost()
                                                    .compact()
                                                    .xsmall()
                                                    .icon(theme_icon(theme_pref))
                                                    .label(theme_label(lang, theme_pref))
                                                    .on_click(cx.listener(
                                                        |this, _, _window, cx| {
                                                            this.cycle_theme(cx);
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("terms-lang-toggle")
                                                    .ghost()
                                                    .compact()
                                                    .xsmall()
                                                    .icon(IconName::Globe)
                                                    .label(tr(lang, TextKey::LangSwitchLabel))
                                                    .on_click(cx.listener(
                                                        |this, _, _window, cx| {
                                                            this.toggle_language(cx);
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                            // Underline tab strip (owns its bottom hairline)
                            .child(tabs)
                            // Scrollable reading body (padding on inner wrapper so scrollbar sits flush)
                            .child(
                                div()
                                    .id("terms-body-scroll")
                                    .h(rems(16.0))
                                    .overflow_y_scrollbar()
                                    .child(
                                        div()
                                            .p_5()
                                            .text_sm()
                                            .line_height(relative(1.55))
                                            .text_color(theme.foreground)
                                            .child(self.current_body()),
                                    ),
                            )
                            // Recessed footer
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .px_5()
                                    .py_3()
                                    .border_t_1()
                                    .border_color(theme.border)
                                    .bg(recessed_bg(theme))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(tr(lang, TextKey::AppSubtitle)),
                                    )
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_2()
                                            .flex_shrink_0()
                                            .child(
                                                Button::new("terms-decline")
                                                    .secondary()
                                                    .small()
                                                    .label(tr(lang, TextKey::TermsDecline))
                                                    .on_click(cx.listener(
                                                        |_this, _, _window, cx| {
                                                            cx.emit(TermsEvent::Declined);
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("terms-accept")
                                                    .primary()
                                                    .small()
                                                    .icon(IconName::Check)
                                                    .label(tr(lang, TextKey::TermsAccept))
                                                    .on_click(cx.listener(
                                                        |_this, _, _window, cx| {
                                                            cx.emit(TermsEvent::Accepted);
                                                        },
                                                    )),
                                            ),
                                    ),
                            ),
                    ),
            )
    }
}
