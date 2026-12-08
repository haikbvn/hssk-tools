use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::{Sizable as _, WindowExt as _};
use gpui_kit::{AnyElement, Context, IntoElement, Styled as _, Window};
use nexa_platform::events::Language;
use nexa_platform::ui_settings::ThemePreference;

use crate::i18n::{TextKey, tr};
use crate::shared::dialogs::sponsor::open_sponsor_dialog;
use crate::shell::controllers::UpdateBannerState as UpdateState;
use crate::shell::update_widget::{
    format_version_tag, open_update_details_dialog, render_sidebar_update_footer,
};
use crate::tools::ToolStatusSlot;

use super::WorkspaceShellView;

pub(super) fn next_theme(pref: ThemePreference) -> ThemePreference {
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

impl WorkspaceShellView {
    pub(super) fn handle_downloaded_update(
        &mut self,
        path: std::path::PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::info!(path = %path.display(), "verified update package ready to install");
        let version = match self.updater.read(cx).state() {
            UpdateState::ReadyToInstall { version, .. } => format_version_tag(version),
            _ => String::new(),
        };
        let msg = if version.is_empty() {
            tr(self.lang, TextKey::UpdateDownloaded).to_string()
        } else {
            match self.lang {
                Language::Vi => format!("Bản cập nhật {version} đã sẵn sàng cài đặt."),
                Language::En => format!("Update {version} is ready to install."),
            }
        };
        window.push_notification(Notification::info(msg), cx);
        cx.notify();
    }

    pub(super) fn handle_manual_update_check_completed(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.updater.read(cx).state().clone();
        match state {
            UpdateState::UpToDate { version } => {
                let msg = format!(
                    "{} ({})",
                    tr(self.lang, TextKey::UpdateUpToDate),
                    format_version_tag(&version)
                );
                window.push_notification(Notification::info(msg), cx);
            }
            UpdateState::CheckFailed => {
                window.push_notification(
                    Notification::warning(tr(self.lang, TextKey::UpdateCheckFailed)),
                    cx,
                );
            }
            UpdateState::AvailableDownload { .. }
            | UpdateState::AvailableLink { .. }
            | UpdateState::ReadyToInstall { .. } => {
                open_update_details_dialog(
                    self.lang,
                    self.updater.clone(),
                    cx.entity().downgrade(),
                    window,
                    cx,
                );
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn trigger_manual_update_check(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.updater.read(cx).state() {
            UpdateState::AvailableDownload { .. }
            | UpdateState::AvailableLink { .. }
            | UpdateState::Downloading { .. }
            | UpdateState::ReadyToInstall { .. } => {
                open_update_details_dialog(
                    self.lang,
                    self.updater.clone(),
                    cx.entity().downgrade(),
                    window,
                    cx,
                );
            }
            UpdateState::Checking { manual: true } => {
                window.push_notification(
                    Notification::info(tr(self.lang, TextKey::UpdateChecking)),
                    cx,
                );
            }
            UpdateState::Idle
            | UpdateState::Checking { manual: false }
            | UpdateState::UpToDate { .. }
            | UpdateState::CheckFailed
            | UpdateState::DownloadFailed { .. } => {
                self.updater.update(cx, |u, cx| {
                    u.check_for_updates(nexa_platform::crate_version(), true, cx);
                });
            }
        }
    }

    pub(super) fn render_sidebar_update_slot(&self, cx: &Context<Self>) -> Option<AnyElement> {
        render_sidebar_update_footer(
            self.lang,
            self.sidebar_collapsed,
            &self.updater,
            cx.entity().downgrade(),
            cx,
        )
    }

    pub(super) fn render_status_bar(
        &self,
        tool_slot: ToolStatusSlot,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let lang = self.lang;
        let current_theme = self.services.current_theme();

        let mut bar = StatusBar::new().h_7().flex_shrink_0().px_3();

        let has_left_tool_items = !tool_slot.left_items.is_empty();
        for (idx, item) in tool_slot.left_items.into_iter().enumerate() {
            if idx > 0 {
                bar = bar.left(Separator::vertical().h_3p5().w_px());
            }
            bar = bar.left(item);
        }
        if has_left_tool_items {
            bar = bar.left(Separator::vertical().h_3p5().w_px());
        }
        bar = bar.left(
            Button::new("ws-status-sponsor")
                .ghost()
                .compact()
                .xsmall()
                .icon(IconName::Heart)
                .label(tr(lang, TextKey::FooterSponsor))
                .on_click(cx.listener(|this, _, window, cx| {
                    open_sponsor_dialog(this.lang, window, cx);
                })),
        );

        bar = bar
            .right(
                Button::new("ws-status-theme")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(theme_icon(current_theme))
                    .label(theme_label(lang, current_theme))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cycle_theme(window, cx);
                    })),
            )
            .right(
                Button::new("ws-status-lang")
                    .ghost()
                    .compact()
                    .xsmall()
                    .label(tr(lang, TextKey::LangSwitchLabel))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_language(window, cx);
                    })),
            );

        for item in tool_slot.right_items {
            bar = bar.right(Separator::vertical().h_3p5().w_px()).right(item);
        }

        bar
    }
}
