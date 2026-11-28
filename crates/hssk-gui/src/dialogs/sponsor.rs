use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, ClipboardItem, ObjectFit, ParentElement as _, Styled as _, StyledImage as _, Window, div,
    img, px,
};
use hssk_platform::events::Language;

use crate::app::assets::ASSET_SPONSOR_MOMO;
use crate::i18n::{TextKey, tr};

pub fn open_sponsor_dialog(lang: Language, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = cx.theme();
        let momo_details = tr(lang, TextKey::SponsorMomoDetails);

        dialog
            .title(tr(lang, TextKey::SponsorTitle))
            .width(px(400.0))
            .centered()
            .keyboard(true)
            .child(
                v_flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_sm()
                            .text_center()
                            .text_color(theme.foreground)
                            .child(tr(lang, TextKey::SponsorIntro)),
                    )
                    .child(
                        div()
                            .p(px(10.0))
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(theme.border)
                            .bg(gpui_kit::rgb(0xFFFFFF))
                            .child(
                                img(ASSET_SPONSOR_MOMO)
                                    .w(px(220.0))
                                    .h(px(220.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    )
                    .child(
                        v_flex()
                            .items_center()
                            .gap(px(4.0))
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
                                    .gap(px(6.0))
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
                        .primary()
                        .label(tr(lang, TextKey::BtnClose))
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                ),
            )
    });
}
