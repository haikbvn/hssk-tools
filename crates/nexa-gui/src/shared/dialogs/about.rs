use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::link::Link;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::{
    App, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, Window, div, img, relative,
    rems,
};
use nexa_platform::config::APP_BUNDLE_ID;
use nexa_platform::events::Language;
use nexa_platform::updater::RELEASES_PAGE_URL;

use crate::i18n::{TextKey, tr};
use crate::shared::assets::ASSET_APP_ICON;
use crate::shared::theme::dialog_width;

pub fn open_about_dialog(lang: Language, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let version = nexa_platform::crate_version();
    window.open_dialog(cx, move |dialog, window, cx| {
        let theme = cx.theme();
        let radius = theme.radius_tokens();

        dialog
            .title(tr(lang, TextKey::AboutTitle))
            // Documented API exception: Dialog::width requires Pixels.
            .width(dialog_width(420.0, window))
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
                            .object_fit(ObjectFit::Contain),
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
                                    .child(format!("Nexa v{version}")),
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
                                    Link::new("about-open-releases")
                                        .href(RELEASES_PAGE_URL)
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap_1()
                                                .text_xs()
                                                .child(
                                                    Icon::new(IconName::ExternalLink)
                                                        .with_size(Size::XSmall),
                                                )
                                                .child(tr(lang, TextKey::AboutOpenReleases)),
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
