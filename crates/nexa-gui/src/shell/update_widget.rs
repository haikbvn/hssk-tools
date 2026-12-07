use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::link::Link;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, WeakEntity, Window, div, relative, rems,
};
use nexa_platform::events::Language;
use nexa_platform::updater::RELEASES_PAGE_URL;

use crate::i18n::{TextKey, tr};
use crate::shared::theme::{dialog_width, recessed_bg};
use crate::shell::controllers::updater::{UpdateState, UpdaterController};
use crate::shell::workspace_shell::WorkspaceShellView;

const DIALOG_NOTES_MAX_CHARS: usize = 4096;

/// Ensure a version tag has a single leading `v` prefix (e.g. `2.1.0` -> `v2.1.0`).
pub fn format_version_tag(version: &str) -> String {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    format!("v{stripped}")
}

/// Normalize plain-text release notes for scrollable preview: unify line endings,
/// collapse excessive blank lines, and cap cleanly at `max_chars` Unicode scalar values.
pub fn normalize_release_notes(notes: &str, max_chars: usize) -> Option<String> {
    let unified = notes.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = unified.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut normalized = String::with_capacity(trimmed.len());
    let mut consecutive_newlines = 0usize;
    for ch in trimmed.chars() {
        if ch == '\n' {
            consecutive_newlines += 1;
            if consecutive_newlines <= 2 {
                normalized.push('\n');
            }
        } else {
            consecutive_newlines = 0;
            normalized.push(ch);
        }
    }

    let char_count = normalized.chars().count();
    if char_count <= max_chars {
        return Some(normalized);
    }
    let mut truncated: String = normalized.chars().take(max_chars).collect();
    let trimmed_end = truncated.trim_end().to_string();
    truncated = trimmed_end;
    truncated.push('…');
    Some(truncated)
}

/// Pure helper returning the localized tooltip for the collapsed sidebar update icon button.
pub fn collapsed_tooltip_text(lang: Language, state: &UpdateState) -> Option<String> {
    match state {
        UpdateState::AvailableLink { version, .. }
        | UpdateState::AvailableDownload { version, .. } => Some(format!(
            "{} · {}",
            tr(lang, TextKey::UpdateAvailableShort),
            format_version_tag(version)
        )),
        UpdateState::Downloading { version, pct, .. } => Some(format!(
            "{} {} ({pct}%)",
            tr(lang, TextKey::UpdateDownloadingShort),
            format_version_tag(version)
        )),
        UpdateState::ReadyToInstall { version, .. } => {
            let label = if cfg!(target_os = "windows") {
                tr(lang, TextKey::UpdateRestartToUpdate)
            } else {
                tr(lang, TextKey::UpdateReadyShort)
            };
            Some(format!("{label} · {}", format_version_tag(version)))
        }
        UpdateState::DownloadFailed { verify_error, .. } => Some(
            tr(
                lang,
                if *verify_error {
                    TextKey::UpdateVerifyFailed
                } else {
                    TextKey::UpdateDownloadFailed
                },
            )
            .to_string(),
        ),
        UpdateState::Idle
        | UpdateState::Checking { .. }
        | UpdateState::UpToDate { .. }
        | UpdateState::CheckFailed => None,
    }
}

/// Render the quiet sidebar-footer update card (expanded) or indicator icon button (collapsed).
///
/// Returns `None` for idle/quiet/dismissed states so the sidebar stays calm.
pub fn render_sidebar_update_footer(
    lang: Language,
    collapsed: bool,
    updater: &Entity<UpdaterController>,
    shell: WeakEntity<WorkspaceShellView>,
    cx: &App,
) -> Option<AnyElement> {
    let ctrl = updater.read(cx);
    if !ctrl.should_show_sidebar_card() {
        return None;
    }
    let state = ctrl.state().clone();
    let can_retry = ctrl.can_retry_download();
    let theme = cx.theme();
    let radius_md = theme.radius_tokens().md;
    let radius_full = theme.radius_full();

    if collapsed {
        let tooltip = collapsed_tooltip_text(lang, &state)?;
        let (icon, dot_color) = match &state {
            UpdateState::ReadyToInstall { .. } => (IconName::RefreshCw, theme.primary),
            UpdateState::DownloadFailed { .. } => (IconName::TriangleAlert, theme.warning),
            _ => (IconName::Download, theme.primary),
        };
        let updater_click = updater.clone();
        let shell_click = shell.clone();
        let btn = Button::new("sidebar-upd-collapsed-btn")
            .ghost()
            .compact()
            .small()
            .icon(icon)
            .accessibility_label(tooltip.clone())
            .tooltip(tooltip)
            .on_click(move |_, window, cx| {
                open_update_details_dialog(
                    lang,
                    updater_click.clone(),
                    shell_click.clone(),
                    window,
                    cx,
                );
            });

        return Some(
            h_flex()
                .w_full()
                .justify_center()
                .child(
                    div().relative().child(btn).child(
                        div()
                            .absolute()
                            .top_0p5()
                            .right_0p5()
                            .size_1p5()
                            .rounded(radius_full)
                            .bg(dot_color),
                    ),
                )
                .into_any_element(),
        );
    }

    let card_bg = theme.sidebar_accent;
    let is_failed = matches!(state, UpdateState::DownloadFailed { .. });
    let border_col = if is_failed {
        theme.warning.alpha(0.45)
    } else {
        theme.border
    };

    let card = match state {
        UpdateState::AvailableDownload {
            version,
            asset,
            html_url,
            notes,
        } => {
            let title = format!(
                "{} · {}",
                tr(lang, TextKey::UpdateAvailableShort),
                format_version_tag(&version)
            );
            let updater_info = updater.clone();
            let shell_info = shell.clone();
            let updater_dismiss = updater.downgrade();
            let updater_dl = updater.downgrade();
            let ver_dl = version.clone();
            let asset_dl = asset.clone();
            let url_dl = html_url.clone();
            let notes_dl = notes.clone();

            v_flex()
                .w_full()
                .p_2p5()
                .gap_1p5()
                .rounded(radius_md)
                .border_1()
                .border_color(border_col)
                .bg(card_bg)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().child(
                                Button::new("sidebar-upd-avail-details")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .label(title)
                                    .tooltip(tr(lang, TextKey::UpdateDetailsBtn))
                                    .on_click(move |_, window, cx| {
                                        open_update_details_dialog(
                                            lang,
                                            updater_info.clone(),
                                            shell_info.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                        )
                        .child(
                            Button::new("sidebar-upd-dismiss-dl")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::X)
                                .accessibility_label(tr(lang, TextKey::UpdateDismiss))
                                .tooltip(tr(lang, TextKey::UpdateDismiss))
                                .on_click(move |_, _, cx| {
                                    let _ = updater_dismiss.update(cx, |u, cx| u.dismiss_card(cx));
                                }),
                        ),
                )
                .child(
                    Button::new("sidebar-upd-download-btn")
                        .primary()
                        .compact()
                        .small()
                        .w_full()
                        .icon(IconName::Download)
                        .label(tr(lang, TextKey::UpdateLink))
                        .on_click(move |_, _, cx| {
                            let _ = updater_dl.update(cx, |u, cx| {
                                u.start_download(
                                    ver_dl.clone(),
                                    asset_dl.clone(),
                                    url_dl.clone(),
                                    notes_dl.clone(),
                                    cx,
                                );
                            });
                        }),
                )
        }
        UpdateState::AvailableLink {
            version, html_url, ..
        } => {
            let title = format!(
                "{} · {}",
                tr(lang, TextKey::UpdateAvailableShort),
                format_version_tag(&version)
            );
            let updater_info = updater.clone();
            let shell_info = shell.clone();
            let updater_dismiss = updater.downgrade();

            v_flex()
                .w_full()
                .p_2p5()
                .gap_1p5()
                .rounded(radius_md)
                .border_1()
                .border_color(border_col)
                .bg(card_bg)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().child(
                                Button::new("sidebar-upd-link-details")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .label(title)
                                    .tooltip(tr(lang, TextKey::UpdateDetailsBtn))
                                    .on_click(move |_, window, cx| {
                                        open_update_details_dialog(
                                            lang,
                                            updater_info.clone(),
                                            shell_info.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                        )
                        .child(
                            Button::new("sidebar-upd-dismiss-link")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::X)
                                .accessibility_label(tr(lang, TextKey::UpdateDismiss))
                                .tooltip(tr(lang, TextKey::UpdateDismiss))
                                .on_click(move |_, _, cx| {
                                    let _ = updater_dismiss.update(cx, |u, cx| u.dismiss_card(cx));
                                }),
                        ),
                )
                .child(
                    h_flex().w_full().justify_start().px_1().child(
                        Link::new("sidebar-upd-ext-releases").href(html_url).child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .text_xs()
                                .child(Icon::new(IconName::ExternalLink).with_size(Size::XSmall))
                                .child(tr(lang, TextKey::UpdateOpenInBrowser)),
                        ),
                    ),
                )
        }
        UpdateState::Downloading { version, pct, .. } => {
            let label = format!("{} · {pct}%", format_version_tag(&version));
            let updater_cancel = updater.downgrade();
            let updater_info = updater.clone();
            let shell_info = shell.clone();

            v_flex()
                .w_full()
                .p_2p5()
                .gap_1p5()
                .rounded(radius_md)
                .border_1()
                .border_color(border_col)
                .bg(card_bg)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().child(
                                Button::new("sidebar-upd-dl-details")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .label(format!(
                                        "{} {}",
                                        tr(lang, TextKey::UpdateDownloadingShort),
                                        label
                                    ))
                                    .on_click(move |_, window, cx| {
                                        open_update_details_dialog(
                                            lang,
                                            updater_info.clone(),
                                            shell_info.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                        )
                        .child(
                            Button::new("sidebar-upd-cancel-dl")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::X)
                                .accessibility_label(tr(lang, TextKey::UpdateCancel))
                                .tooltip(tr(lang, TextKey::UpdateCancel))
                                .on_click(move |_, _, cx| {
                                    let _ =
                                        updater_cancel.update(cx, |u, cx| u.cancel_download(cx));
                                }),
                        ),
                )
                .child(
                    Progress::new("sidebar-upd-progress")
                        .with_size(Size::Small)
                        .value(pct as f32)
                        .color(theme.primary),
                )
        }
        UpdateState::ReadyToInstall { version, .. } => {
            let title = format!(
                "{} · {}",
                tr(lang, TextKey::UpdateReadyShort),
                format_version_tag(&version)
            );
            let action_label = if cfg!(target_os = "windows") {
                tr(lang, TextKey::UpdateRestartToUpdate)
            } else {
                tr(lang, TextKey::UpdateInstallMacAction)
            };
            let updater_info = updater.clone();
            let shell_info = shell.clone();
            let updater_install = updater.clone();
            let shell_install = shell.clone();
            let updater_dismiss = updater.downgrade();

            v_flex()
                .w_full()
                .p_2p5()
                .gap_1p5()
                .rounded(radius_md)
                .border_1()
                .border_color(border_col)
                .bg(card_bg)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().overflow_hidden().child(
                                Button::new("sidebar-upd-ready-details")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .label(title)
                                    .tooltip(tr(lang, TextKey::UpdateDetailsBtn))
                                    .on_click(move |_, window, cx| {
                                        open_update_details_dialog(
                                            lang,
                                            updater_info.clone(),
                                            shell_info.clone(),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                        )
                        .child(
                            Button::new("sidebar-upd-dismiss-ready")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::X)
                                .accessibility_label(tr(lang, TextKey::UpdateDismiss))
                                .tooltip(tr(lang, TextKey::UpdateDismiss))
                                .on_click(move |_, _, cx| {
                                    let _ = updater_dismiss.update(cx, |u, cx| u.dismiss_card(cx));
                                }),
                        ),
                )
                .child(
                    Button::new("sidebar-upd-install-btn")
                        .primary()
                        .compact()
                        .small()
                        .w_full()
                        .icon(IconName::RefreshCw)
                        .label(action_label)
                        .on_click(move |_, window, cx| {
                            open_update_details_dialog(
                                lang,
                                updater_install.clone(),
                                shell_install.clone(),
                                window,
                                cx,
                            );
                        }),
                )
        }
        UpdateState::DownloadFailed {
            verify_error,
            html_url,
            ..
        } => {
            let short_err = tr(
                lang,
                if verify_error {
                    TextKey::UpdateVerifyFailed
                } else {
                    TextKey::UpdateDownloadFailed
                },
            );
            let updater_dismiss = updater.downgrade();
            let updater_retry = updater.downgrade();
            let updater_info = updater.clone();
            let shell_info = shell.clone();

            v_flex()
                .w_full()
                .p_2p5()
                .gap_1p5()
                .rounded(radius_md)
                .border_1()
                .border_color(border_col)
                .bg(card_bg)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .with_size(Size::XSmall)
                                        .text_color(theme.warning),
                                )
                                .child(
                                    div().flex_1().min_w_0().overflow_hidden().child(
                                        Button::new("sidebar-upd-failed-details")
                                            .ghost()
                                            .compact()
                                            .xsmall()
                                            .label(tr(lang, TextKey::UpdateDownloadFailedShort))
                                            .tooltip(short_err)
                                            .on_click(move |_, window, cx| {
                                                open_update_details_dialog(
                                                    lang,
                                                    updater_info.clone(),
                                                    shell_info.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                    ),
                                ),
                        )
                        .child(
                            Button::new("sidebar-upd-dismiss-failed")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::X)
                                .accessibility_label(tr(lang, TextKey::UpdateDismiss))
                                .tooltip(tr(lang, TextKey::UpdateDismiss))
                                .on_click(move |_, _, cx| {
                                    let _ = updater_dismiss.update(cx, |u, cx| u.dismiss_card(cx));
                                }),
                        ),
                )
                .child(if can_retry {
                    Button::new("sidebar-upd-retry-btn")
                        .secondary()
                        .compact()
                        .small()
                        .w_full()
                        .icon(IconName::RefreshCw)
                        .label(tr(lang, TextKey::UpdateRetry))
                        .on_click(move |_, _, cx| {
                            let _ = updater_retry.update(cx, |u, cx| {
                                if !u.retry_download(cx) {
                                    u.check_for_updates(nexa_platform::crate_version(), true, cx);
                                }
                            });
                        })
                        .into_any_element()
                } else {
                    h_flex()
                        .w_full()
                        .px_1()
                        .child(
                            Link::new("sidebar-upd-failed-releases")
                                .href(html_url)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .child(
                                            Icon::new(IconName::ExternalLink)
                                                .with_size(Size::XSmall),
                                        )
                                        .child(tr(lang, TextKey::UpdateOpenInBrowser)),
                                ),
                        )
                        .into_any_element()
                })
        }
        UpdateState::Idle
        | UpdateState::Checking { .. }
        | UpdateState::UpToDate { .. }
        | UpdateState::CheckFailed => return None,
    };

    Some(card.into_any_element())
}

/// Open the update details & "What's new" modal dialog on explicit user click.
///
/// Guarded by `window.has_active_dialog(cx)`, uses a Cancel/Later-first focused footer,
/// and checks `WorkspaceShellView::is_busy(cx)` before launching an installer & quitting.
pub fn open_update_details_dialog(
    lang: Language,
    updater: Entity<UpdaterController>,
    shell: WeakEntity<WorkspaceShellView>,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }

    let current_ver = nexa_platform::crate_version();
    let cancel_focus = cx.focus_handle().tab_stop(true);
    let initial_focus = Rc::new(Cell::new(true));

    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            cancel_focus.focus(window, cx);
        }

        let state = updater.read(cx).state().clone();
        let can_retry = updater.read(cx).can_retry_download();
        let theme = cx.theme();
        let radius_md = theme.radius_tokens().md;
        let radius_full = theme.radius_full();
        let recessed = recessed_bg(theme);

        let (title_text, target_version, html_url, notes_raw, verified_badge, status_detail) =
            match &state {
                UpdateState::AvailableDownload {
                    version,
                    html_url,
                    notes,
                    ..
                } => (
                    tr(lang, TextKey::UpdateAvailableShort),
                    Some(version.clone()),
                    html_url.clone(),
                    notes.clone(),
                    false,
                    None,
                ),
                UpdateState::AvailableLink {
                    version,
                    html_url,
                    notes,
                } => (
                    tr(lang, TextKey::UpdateAvailableShort),
                    Some(version.clone()),
                    html_url.clone(),
                    notes.clone(),
                    false,
                    None,
                ),
                UpdateState::Downloading {
                    version,
                    pct,
                    html_url,
                    notes,
                } => (
                    tr(lang, TextKey::UpdateDownloadingShort),
                    Some(version.clone()),
                    html_url.clone(),
                    notes.clone(),
                    false,
                    Some(format!(
                        "{} ({pct}%)",
                        tr(lang, TextKey::UpdateDownloadingShort)
                    )),
                ),
                UpdateState::ReadyToInstall {
                    version,
                    html_url,
                    notes,
                    ..
                } => {
                    let hint = if cfg!(target_os = "windows") {
                        tr(lang, TextKey::UpdateInstallWinConfirm)
                    } else if cfg!(target_os = "macos") {
                        tr(lang, TextKey::UpdateInstallMacHint)
                    } else {
                        tr(lang, TextKey::UpdateDownloaded)
                    };
                    (
                        tr(lang, TextKey::UpdateReadyShort),
                        Some(version.clone()),
                        html_url.clone(),
                        notes.clone(),
                        true,
                        Some(hint.to_string()),
                    )
                }
                UpdateState::DownloadFailed {
                    verify_error,
                    html_url,
                    version,
                } => (
                    tr(lang, TextKey::UpdateDownloadFailedShort),
                    version.clone(),
                    html_url.clone(),
                    None,
                    false,
                    Some(
                        tr(
                            lang,
                            if *verify_error {
                                TextKey::UpdateVerifyFailed
                            } else {
                                TextKey::UpdateDownloadFailed
                            },
                        )
                        .to_string(),
                    ),
                ),
                UpdateState::UpToDate { .. } => (
                    tr(lang, TextKey::UpdateUpToDate),
                    None,
                    RELEASES_PAGE_URL.to_string(),
                    None,
                    false,
                    Some(tr(lang, TextKey::UpdateUpToDate).to_string()),
                ),
                UpdateState::CheckFailed => (
                    tr(lang, TextKey::UpdateCheckFailed),
                    None,
                    RELEASES_PAGE_URL.to_string(),
                    None,
                    false,
                    Some(tr(lang, TextKey::UpdateCheckFailed).to_string()),
                ),
                UpdateState::Idle | UpdateState::Checking { .. } => (
                    tr(lang, TextKey::UpdateChecking),
                    None,
                    RELEASES_PAGE_URL.to_string(),
                    None,
                    false,
                    None,
                ),
            };

        let version_heading = match &target_version {
            Some(ver) => format!("Nexa v{current_ver} → {}", format_version_tag(ver)),
            None => format!("Nexa v{current_ver}"),
        };
        let normalized_notes = notes_raw
            .as_deref()
            .and_then(|raw| normalize_release_notes(raw, DIALOG_NOTES_MAX_CHARS));
        let releases_url = if html_url.trim().is_empty() {
            RELEASES_PAGE_URL.to_string()
        } else {
            html_url
        };

        let later_btn = Button::new("upd-dlg-later")
            .secondary()
            .track_focus(&cancel_focus)
            .label(tr(lang, TextKey::BtnLater))
            .on_click(|_, window, cx| {
                window.close_dialog(cx);
            });

        let mut footer = DialogFooter::new().child(later_btn);
        match &state {
            UpdateState::AvailableDownload {
                version,
                asset,
                html_url,
                notes,
            } => {
                let updater_dl = updater.downgrade();
                let ver = version.clone();
                let asset = asset.clone();
                let url = html_url.clone();
                let notes = notes.clone();
                footer = footer.child(
                    Button::new("upd-dlg-download")
                        .primary()
                        .icon(IconName::Download)
                        .label(tr(lang, TextKey::UpdateLink))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = updater_dl.update(cx, |u, cx| {
                                u.start_download(
                                    ver.clone(),
                                    asset.clone(),
                                    url.clone(),
                                    notes.clone(),
                                    cx,
                                );
                            });
                        }),
                );
            }
            UpdateState::Downloading { .. } => {
                let updater_cancel = updater.downgrade();
                footer = footer.child(
                    Button::new("upd-dlg-cancel-dl")
                        .secondary()
                        .label(tr(lang, TextKey::UpdateCancel))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = updater_cancel.update(cx, |u, cx| u.cancel_download(cx));
                        }),
                );
            }
            UpdateState::ReadyToInstall { path, .. } => {
                if cfg!(target_os = "macos") {
                    let path_only = path.clone();
                    let shell_only = shell.clone();
                    let path_quit = path.clone();
                    let shell_quit = shell.clone();
                    footer = footer
                        .child(
                            Button::new("upd-dlg-open-only")
                                .secondary()
                                .label(tr(lang, TextKey::UpdateOpenOnlyMac))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    launch_installer_and_maybe_quit(
                                        lang,
                                        &path_only,
                                        false,
                                        &shell_only,
                                        window,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new("upd-dlg-open-quit")
                                .primary()
                                .label(tr(lang, TextKey::UpdateOpenAndQuitMac))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    launch_installer_and_maybe_quit(
                                        lang,
                                        &path_quit,
                                        true,
                                        &shell_quit,
                                        window,
                                        cx,
                                    );
                                }),
                        );
                } else if cfg!(target_os = "windows") {
                    let path_win = path.clone();
                    let shell_win = shell.clone();
                    footer = footer.child(
                        Button::new("upd-dlg-restart")
                            .primary()
                            .label(tr(lang, TextKey::UpdateRestartToUpdate))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                launch_installer_and_maybe_quit(
                                    lang, &path_win, true, &shell_win, window, cx,
                                );
                            }),
                    );
                } else {
                    let path_other = path.clone();
                    let shell_other = shell.clone();
                    footer = footer.child(
                        Button::new("upd-dlg-open-pkg")
                            .primary()
                            .label(tr(lang, TextKey::UpdateInstallMacAction))
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                launch_installer_and_maybe_quit(
                                    lang,
                                    &path_other,
                                    false,
                                    &shell_other,
                                    window,
                                    cx,
                                );
                            }),
                    );
                }
            }
            UpdateState::DownloadFailed { .. } if can_retry => {
                let updater_retry = updater.downgrade();
                footer = footer.child(
                    Button::new("upd-dlg-retry")
                        .primary()
                        .icon(IconName::RefreshCw)
                        .label(tr(lang, TextKey::UpdateRetry))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = updater_retry.update(cx, |u, cx| {
                                if !u.retry_download(cx) {
                                    u.check_for_updates(nexa_platform::crate_version(), true, cx);
                                }
                            });
                        }),
                );
            }
            _ => {}
        }

        let downloading_pct = match &state {
            UpdateState::Downloading { pct, .. } => Some(*pct),
            _ => None,
        };

        dialog
            .title(title_text)
            .width(dialog_width(480.0, window))
            .centered()
            .keyboard(true)
            .child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(version_heading),
                            )
                            .when(verified_badge, |row| {
                                row.child(
                                    h_flex()
                                        .items_center()
                                        .gap_1()
                                        .px_2()
                                        .py_0p5()
                                        .rounded(radius_full)
                                        .border_1()
                                        .border_color(theme.border)
                                        .bg(theme.secondary)
                                        .child(
                                            Icon::new(IconName::ShieldCheck)
                                                .with_size(Size::XSmall)
                                                .text_color(theme.primary),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(tr(lang, TextKey::UpdateVerifiedBadge)),
                                        ),
                                )
                            }),
                    )
                    .when_some(downloading_pct, |body, pct| {
                        body.child(
                            Progress::new("upd-dlg-progress")
                                .with_size(Size::Small)
                                .value(pct as f32)
                                .color(theme.primary),
                        )
                    })
                    .when_some(status_detail, |body, detail| {
                        body.child(
                            div()
                                .text_xs()
                                .line_height(relative(1.5))
                                .text_color(theme.muted_foreground)
                                .child(detail),
                        )
                    })
                    .when_some(normalized_notes, |body, notes| {
                        body.child(
                            v_flex()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.muted_foreground)
                                        .child(tr(lang, TextKey::UpdateReleaseNotesTitle)),
                                )
                                .child(
                                    div()
                                        .id("upd-dlg-notes-scroll")
                                        .w_full()
                                        .max_h(rems(13.0))
                                        .overflow_y_scrollbar()
                                        .p_3()
                                        .rounded(radius_md)
                                        .border_1()
                                        .border_color(theme.border)
                                        .bg(recessed)
                                        .child(
                                            div()
                                                .text_xs()
                                                .line_height(relative(1.5))
                                                .text_color(theme.foreground)
                                                .child(notes),
                                        ),
                                ),
                        )
                    })
                    .child(
                        h_flex().w_full().justify_start().child(
                            Link::new("upd-dlg-releases-link").href(releases_url).child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .text_xs()
                                    .child(
                                        Icon::new(IconName::ExternalLink).with_size(Size::XSmall),
                                    )
                                    .child(tr(lang, TextKey::AboutOpenReleases)),
                            ),
                        ),
                    ),
            )
            .footer(footer)
    });
}

fn launch_installer_and_maybe_quit(
    lang: Language,
    path: &Path,
    quit_after_launch: bool,
    shell: &WeakEntity<WorkspaceShellView>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(shell_entity) = shell.upgrade() else {
        return;
    };
    if quit_after_launch && shell_entity.read(cx).is_busy(cx) {
        let msg = tr(lang, TextKey::UpdateBusyCannotRestart).to_string();
        shell_entity.update(cx, |view, cx| {
            view.show_shell_warning(msg.clone(), cx);
        });
        window.push_notification(Notification::warning(msg), cx);
        return;
    }
    if quit_after_launch {
        shell_entity.read(cx).persist_state(cx);
    }
    match open::that_detached(path) {
        Ok(()) => {
            if quit_after_launch {
                cx.quit();
            } else if cfg!(target_os = "macos") {
                window.push_notification(
                    Notification::info(tr(lang, TextKey::UpdateInstallMacHint)),
                    cx,
                );
            }
        }
        Err(err) => {
            let msg = match lang {
                Language::Vi => format!("Không thể mở trình cài đặt bản cập nhật: {err}"),
                Language::En => format!("Could not launch the update installer: {err}"),
            };
            shell_entity.update(cx, |view, cx| {
                view.show_shell_error(msg.clone(), cx);
            });
            window.push_notification(Notification::error(msg), cx);
        }
    }
}

/// Pure helper mirroring sidebar card visibility for widget unit tests.
#[cfg(test)]
pub fn sidebar_card_visible(
    state: &UpdateState,
    dismissed_version: Option<&str>,
    dismissed_failed: bool,
) -> bool {
    crate::shell::controllers::updater::should_show_sidebar_card_for_state(
        state,
        dismissed_version,
        dismissed_failed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_platform::updater::Asset;
    use std::path::PathBuf;

    #[test]
    fn sidebar_card_visibility_covers_all_update_state_variants() {
        let asset = Asset {
            name: "Nexa-2.1.0-apple-silicon.dmg".into(),
            url: "https://github.com/haikbvn/hssk-tools/releases/download/v2.1.0/a.dmg".into(),
            size: 42,
            sha256: Some("abcd".into()),
        };

        // Quiet states stay hidden in sidebar
        assert!(!sidebar_card_visible(&UpdateState::Idle, None, false));
        assert!(!sidebar_card_visible(
            &UpdateState::Checking { manual: false },
            None,
            false
        ));
        assert!(!sidebar_card_visible(
            &UpdateState::Checking { manual: true },
            None,
            false
        ));
        assert!(!sidebar_card_visible(
            &UpdateState::UpToDate {
                version: "2.0.0".into(),
            },
            None,
            false
        ));
        assert!(!sidebar_card_visible(
            &UpdateState::CheckFailed,
            None,
            false
        ));

        // Actionable states appear unless dismissed for that version
        let avail_dl = UpdateState::AvailableDownload {
            version: "v2.1.0".into(),
            asset,
            html_url: RELEASES_PAGE_URL.into(),
            notes: Some("Release notes".into()),
        };
        assert!(sidebar_card_visible(&avail_dl, None, false));
        assert!(!sidebar_card_visible(&avail_dl, Some("v2.1.0"), false));

        let avail_link = UpdateState::AvailableLink {
            version: "v2.1.0".into(),
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(sidebar_card_visible(&avail_link, None, false));
        assert!(!sidebar_card_visible(&avail_link, Some("v2.1.0"), false));

        let downloading = UpdateState::Downloading {
            version: "v2.1.0".into(),
            pct: 55,
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(sidebar_card_visible(&downloading, Some("v2.1.0"), false));

        let ready = UpdateState::ReadyToInstall {
            version: "v2.1.0".into(),
            path: PathBuf::from("/tmp/Nexa.dmg"),
            html_url: RELEASES_PAGE_URL.into(),
            notes: None,
        };
        assert!(sidebar_card_visible(&ready, None, false));
        assert!(!sidebar_card_visible(&ready, Some("v2.1.0"), false));

        let failed_versioned = UpdateState::DownloadFailed {
            verify_error: true,
            html_url: RELEASES_PAGE_URL.into(),
            version: Some("v2.1.0".into()),
        };
        assert!(sidebar_card_visible(&failed_versioned, None, false));
        assert!(!sidebar_card_visible(
            &failed_versioned,
            Some("v2.1.0"),
            false
        ));

        let failed_unversioned = UpdateState::DownloadFailed {
            verify_error: false,
            html_url: RELEASES_PAGE_URL.into(),
            version: None,
        };
        assert!(sidebar_card_visible(&failed_unversioned, None, false));
        assert!(!sidebar_card_visible(&failed_unversioned, None, true));
    }

    #[test]
    fn release_notes_normalization_and_truncation_work_cleanly() {
        assert_eq!(normalize_release_notes("   \r\n\t  ", 100), None);
        assert_eq!(
            normalize_release_notes("  Line 1\r\n\r\n\r\n\r\nLine 2  ", 100).as_deref(),
            Some("Line 1\n\nLine 2")
        );
        let truncated = normalize_release_notes("Cập nhật giao diện mới", 8).unwrap();
        assert!(truncated.ends_with('…'));
        assert!(truncated.chars().count() <= 9);
    }

    #[test]
    fn format_version_tag_normalizes_prefix() {
        assert_eq!(format_version_tag("2.1.0"), "v2.1.0");
        assert_eq!(format_version_tag("v2.1.0"), "v2.1.0");
        assert_eq!(format_version_tag("V2.1.0"), "v2.1.0");
        assert_eq!(format_version_tag("  "), "");
    }
}
