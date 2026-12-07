use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::alert::Alert;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, relative,
};
use nexa_platform::config::AppSettings;
use nexa_platform::events::Language;
use nexa_platform::support_bundle::build_support_bundle;
use serde_json::Value;

use crate::i18n::{TextKey, tr};
use crate::shared::theme::dialog_width;

fn format_utc_compact(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // Howard Hinnant civil-from-days algorithm (UTC).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}{m:02}{d:02}-{hour:02}{min:02}{sec:02}")
}

pub fn default_support_bundle_filename() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("nexa-support-{}.zip", format_utc_compact(secs))
}

type OnSavedCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

struct SupportDialogState {
    lang: Language,
    settings: AppSettings,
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
            .gap_3p5()
            .child(
                div()
                    .text_sm()
                    .line_height(relative(1.5))
                    .text_color(theme.foreground)
                    .child(tr(lang, TextKey::MsgSupportIntro)),
            )
            .child(
                div()
                    .p_3()
                    .rounded(theme.radius_tokens().lg)
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .child(
                        Checkbox::new("support-include-events")
                            .label(tr(lang, TextKey::ChkSupportEvents))
                            .checked(self.include_events)
                            .disabled(self.busy)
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
    settings: AppSettings,
    ui_snapshot: Value,
    on_saved: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let state = cx.new(|_| SupportDialogState {
        lang,
        settings,
        ui_snapshot,
        include_events: false,
        busy: false,
        status_error: None,
        on_saved: Rc::new(on_saved),
    });

    window.open_dialog(cx, move |dialog, window, cx| {
        let busy = state.read(cx).busy;
        let state_cancel = state.clone();
        let state_for_save = state.clone();

        dialog
            .title(tr(lang, TextKey::DlgSupportTitle))
            // Documented API exception: Dialog::width requires Pixels.
            .width(dialog_width(500.0, window))
            .centered()
            .keyboard(!busy)
            .overlay_closable(!busy)
            .close_button(!busy)
            .on_cancel(move |_, _, cx| !state_cancel.read(cx).busy)
            .child(state.clone())
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("support-cancel")
                            .secondary()
                            .disabled(busy)
                            .label(tr(lang, TextKey::BtnCancel))
                            .on_click(|_, window, cx| {
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("support-save")
                            .primary()
                            .loading(busy)
                            .disabled(busy)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_support_bundle_filename_uses_nexa_prefix() {
        let name = default_support_bundle_filename();
        assert!(name.starts_with("nexa-support-"), "unexpected name: {name}");
        assert!(name.ends_with(".zip"), "unexpected name: {name}");
    }
}
