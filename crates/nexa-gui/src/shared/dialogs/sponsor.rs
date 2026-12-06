use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, Window, div,
    img, px, relative,
};
use nexa_platform::events::Language;

use crate::i18n::{TextKey, tr};
use crate::shared::assets::ASSET_SPONSOR_MOMO;
use crate::shared::theme::qr_quiet_zone_bg;

pub fn open_sponsor_dialog(lang: Language, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let radius_lg = theme.radius_tokens().lg;
        let momo_details = tr(lang, TextKey::SponsorMomoDetails);

        dialog
            .title(tr(lang, TextKey::SponsorTitle))
            // Documented API exception: Dialog::width requires Pixels.
            .width(px(400.0))
            .centered()
            .keyboard(true)
            .child(
                v_flex()
                    .items_center()
                    .gap_3p5()
                    .py_0p5()
                    .child(
                        div()
                            .text_sm()
                            .text_center()
                            .line_height(relative(1.5))
                            .text_color(theme.foreground)
                            .child(tr(lang, TextKey::SponsorIntro)),
                    )
                    .child(
                        div()
                            .p_2p5()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(qr_quiet_zone_bg())
                            .child(
                                // Documented raster exception: fixed QR bitmap dimensions for scannability.
                                img(ASSET_SPONSOR_MOMO)
                                    .w(px(220.0))
                                    .h(px(220.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .items_center()
                            .gap_1()
                            .px_3()
                            .py_2p5()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.secondary)
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::SponsorMomoCaption)),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(momo_details),
                                    )
                                    .child(
                                        Button::new("sponsor-copy-momo")
                                            .ghost()
                                            .compact()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .label(tr(lang, TextKey::BtnCopy))
                                            .on_click(move |_, _window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    momo_details.to_string(),
                                                ));
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(theme.primary)
                            .child(tr(lang, TextKey::SponsorThanks)),
                    ),
            )
            .footer(
                DialogFooter::new().child(
                    Button::new("sponsor-close")
                        .secondary()
                        .label(tr(lang, TextKey::BtnClose))
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                ),
            )
    });
}
