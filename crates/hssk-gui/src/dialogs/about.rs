use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, Window, div, img, px,
};
use hssk_platform::config::DEFAULT_LOGIN_URL;
use hssk_platform::events::Language;

use crate::app::assets::ASSET_APP_ICON;
use crate::i18n::{TextKey, tr};

pub const APP_BUNDLE_ID: &str = "vn.hososuckhoe.hssktools";

pub fn open_about_dialog(lang: Language, window: &mut Window, cx: &mut App) {
    let version = hssk_platform::crate_version();
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();

        dialog
            .title(tr(lang, TextKey::AboutTitle))
            .width(px(420.0))
            .centered()
            .keyboard(true)
            .child(
                v_flex()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(6.0))
                    .child(
                        img(ASSET_APP_ICON)
                            .w(px(64.0))
                            .h(px(64.0))
                            .object_fit(ObjectFit::Contain)
                            .rounded(px(14.0)),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .text_color(theme.foreground)
                                    .child(format!("HSSK Tools v{version}")),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!("Bundle ID: {APP_BUNDLE_ID}")),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_center()
                            .line_height(px(20.0))
                            .text_color(theme.foreground)
                            .child(tr(lang, TextKey::AboutDescription)),
                    )
                    .child(
                        h_flex().justify_center().child(
                            Button::new("about-open-portal")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::ExternalLink)
                                .label(tr(lang, TextKey::AboutOpenPortal))
                                .on_click(|_, _, _| {
                                    let _ = open::that(DEFAULT_LOGIN_URL);
                                }),
                        ),
                    ),
            )
            .footer(
                DialogFooter::new().child(
                    Button::new("about-close")
                        .primary()
                        .label(tr(lang, TextKey::BtnClose))
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                ),
            )
    });
}
