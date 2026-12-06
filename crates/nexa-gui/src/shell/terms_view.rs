use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, Render, Styled as _, StyledImage as _, Window, div, img,
    relative, rems,
};
use nexa_platform::events::Language;
use nexa_platform::ui_settings::ThemePreference;

use crate::i18n::{TextKey, tr};
use crate::shared::assets::ASSET_APP_ICON;
use crate::shared::components::TitlebarTabStrip;
use crate::shared::theme::{recessed_bg, strong_border};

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
    focus_handle: FocusHandle,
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
    pub fn new(lang: Language, theme_pref: ThemePreference, cx: &mut Context<Self>) -> Self {
        Self {
            lang,
            theme_pref,
            focus_handle: cx.focus_handle().tab_stop(false),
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
}

fn render_terms_section(
    icon: IconName,
    title: &'static str,
    body: &'static str,
    with_bottom_hairline: bool,
    theme: &gpui_kit::component::Theme,
) -> impl IntoElement {
    let mut section = v_flex()
        .gap_2()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::new(icon)
                        .with_size(Size::Small)
                        .text_color(theme.primary),
                )
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(title),
                ),
        )
        .child(
            div()
                .text_sm()
                .line_height(relative(1.55))
                .text_color(theme.foreground)
                .child(body),
        );

    if with_bottom_hairline {
        section = section.pb_4().border_b_1().border_color(theme.border);
    }

    section
}

impl Render for TermsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let theme_pref = self.theme_pref;

        v_flex()
            .id("nexa-terms-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitlebarTabStrip::new().center_title("Nexa"))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(rems(41.25))
                            .max_h_full()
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
                                                    .flex_shrink_0(),
                                            )
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::SEMIBOLD)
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
                            // Single scrollable card showing all 3 safety sections stacked cleanly
                            .child(
                                div()
                                    .id("terms-body-scroll")
                                    .flex_1()
                                    .min_h(rems(10.0))
                                    .max_h(rems(24.0))
                                    .overflow_y_scrollbar()
                                    .child(
                                        v_flex()
                                            .p_5()
                                            .gap_4()
                                            .child(render_terms_section(
                                                IconName::ShieldCheck,
                                                tr(lang, TextKey::TermsTabResponsibility),
                                                tr(lang, TextKey::TermsBodyResponsibility),
                                                true,
                                                theme,
                                            ))
                                            .child(render_terms_section(
                                                IconName::Lock,
                                                tr(lang, TextKey::TermsTabPrivacy),
                                                tr(lang, TextKey::TermsBodyPrivacy),
                                                true,
                                                theme,
                                            ))
                                            .child(render_terms_section(
                                                IconName::KeyRound,
                                                tr(lang, TextKey::TermsTabSecurity),
                                                tr(lang, TextKey::TermsBodySecurity),
                                                false,
                                                theme,
                                            )),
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
