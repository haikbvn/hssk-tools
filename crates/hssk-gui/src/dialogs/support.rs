use std::rc::Rc;

use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, px,
};
use hssk_core::config::Settings;
use hssk_core::support_bundle::build_support_bundle;
use hssk_core::ui_settings::Language;
use serde_json::Value;

use crate::i18n::{TextKey, tr};

pub fn default_support_bundle_filename() -> String {
    format!("hssk-support-{}.zip", Local::now().format("%Y%m%d-%H%M%S"))
}

type OnSavedCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

struct SupportDialogState {
    lang: Language,
    settings: Settings,
    ui_snapshot: Value,
    include_events: bool,
    busy: bool,
    status_error: Option<String>,
    on_saved: OnSavedCallback,
}

impl SupportDialogState {
    fn save_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_error = None;
        cx.notify();

        let lang = self.lang;
        let settings = self.settings.clone();
        let include_events = self.include_events;
        let ui_snapshot = self.ui_snapshot.clone();
        let default_name = default_support_bundle_filename();
        let title = tr(lang, TextKey::DlgSupportTitle);

        let picker_fut = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_file_name(&default_name)
            .add_filter("Zip (*.zip)", &["zip"])
            .save_file();

        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Some(handle) = picker_fut.await else {
                let _ = this.update(cx, |st, cx| {
                    st.busy = false;
                    cx.notify();
                });
                return;
            };
            let mut dest = handle.path().to_path_buf();
            if dest
                .extension()
                .and_then(|e| e.to_str())
                .is_none_or(|e| !e.eq_ignore_ascii_case("zip"))
            {
                dest.set_extension("zip");
            }

            let res = cx
                .background_executor()
                .spawn(async move {
                    build_support_bundle(&settings, &dest, include_events, Some(ui_snapshot))
                })
                .await;

            let _ = cx.update_window(win_handle, |_, window, cx| {
                let _ = this.update(cx, |st, cx| {
                    st.busy = false;
                    match res {
                        Ok(saved) => {
                            let msg = match st.lang {
                                Language::Vi => {
                                    format!("Đã lưu gói hỗ trợ: {}", saved.display())
                                }
                                Language::En => {
                                    format!("Support bundle saved: {}", saved.display())
                                }
                            };
                            let cb = st.on_saved.clone();
                            window.close_dialog(cx);
                            cb(msg, window, cx);
                        }
                        Err(err) => {
                            st.status_error = Some(err.to_string());
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }
}

impl Render for SupportDialogState {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;

        v_flex()
            .gap(px(14.0))
            .child(
                div()
                    .text_sm()
                    .line_height(px(21.0))
                    .text_color(theme.foreground)
                    .child(tr(lang, TextKey::MsgSupportIntro)),
            )
            .child(
                div()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(
                        Checkbox::new("support-include-events")
                            .label(tr(lang, TextKey::ChkSupportEvents))
                            .checked(self.include_events)
                            .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                this.include_events = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when_some(self.status_error.clone(), |this, err| {
                this.child(Alert::error("support-error", err))
            })
    }
}

pub fn open_support_dialog(
    lang: Language,
    settings: Settings,
    ui_snapshot: Value,
    on_saved: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let state = cx.new(|_| SupportDialogState {
        lang,
        settings,
        ui_snapshot,
        include_events: false,
        busy: false,
        status_error: None,
        on_saved: Rc::new(on_saved),
    });

    window.open_dialog(cx, move |dialog, _window, cx| {
        let busy = state.read(cx).busy;
        let state_for_save = state.clone();

        dialog
            .title(tr(lang, TextKey::DlgSupportTitle))
            .width(px(500.0))
            .centered()
            .keyboard(true)
            .child(state.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("support-cancel")
                            .secondary()
                            .label(tr(lang, TextKey::BtnCancel))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("support-save")
                            .primary()
                            .loading(busy)
                            .icon(IconName::Download)
                            .label(tr(lang, TextKey::BtnExportSupport))
                            .on_click(move |_, window, cx| {
                                state_for_save.update(cx, |st, cx| {
                                    st.save_bundle(window, cx);
                                });
                            }),
                    ),
            )
    });
}
