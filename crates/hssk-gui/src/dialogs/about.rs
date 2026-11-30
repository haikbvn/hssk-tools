use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::link::Link;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, Window, div, img, px,
    relative, rems,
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
        let radius = theme.radius_tokens();

        dialog
            .title(tr(lang, TextKey::AboutTitle))
            // Documented API exception: Dialog::width requires Pixels.
            .width(px(420.0))
            .centered()
            .keyboard(true)
            .child(
                v_flex()
                    .items_center()
                    .gap_3p5()
                    .py_1()
                    .child(
                        img(ASSET_APP_ICON)
                            .size(rems(3.75))
                            .object_fit(ObjectFit::Contain)
                            .rounded(radius.xl),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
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
                        v_flex()
                            .w_full()
                            .items_center()
                            .gap_3()
                            .p_3p5()
                            .rounded(radius.lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.secondary)
                            .child(
                                div()
                                    .text_sm()
                                    .text_center()
                                    .line_height(relative(1.5))
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::AboutDescription)),
                            )
                            .child(
                                h_flex().justify_center().child(
                                    Link::new("about-open-portal")
                                        .href(DEFAULT_LOGIN_URL)
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1()
                                                .text_xs()
                                                .child(
                                                    Icon::new(IconName::ExternalLink)
                                                        .with_size(Size::XSmall),
                                                )
                                                .child(tr(lang, TextKey::AboutOpenPortal)),
                                        ),
                                ),
                            ),
                    ),
            )
            .footer(
                DialogFooter::new().child(
                    Button::new("about-close")
                        .secondary()
                        .label(tr(lang, TextKey::BtnClose))
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                ),
            )
    });
}
