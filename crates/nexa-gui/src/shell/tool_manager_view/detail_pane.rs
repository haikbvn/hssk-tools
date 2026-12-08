use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, ElementId, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, relative, rems,
};
use nexa_app::{ManagedToolSnapshot, MoveDirection};
use nexa_sdk::{AuthRequirement, ToolAuthStatus};

use crate::i18n::{TextKey, format_ttl, tr};
use crate::shared::components::{
    EmptyState, StatusBadge, tool_category_title_key, tool_icon_to_icon_name,
};
use crate::shared::theme::{SemanticTone, recessed_bg};

use super::{ToolManagerEvent, ToolManagerView, elide_path_middle};

impl ToolManagerView {
    pub(super) fn render_inspector(
        &self,
        snap: Option<&ManagedToolSnapshot>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;

        let Some(snap) = snap else {
            return div()
                .flex_1()
                .h_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    EmptyState::new(
                        IconName::SlidersHorizontal,
                        tr(lang, TextKey::ToolMgrEmptyInspectorTitle),
                    )
                    .description(tr(lang, TextKey::ToolMgrEmptyInspectorDesc)),
                )
                .into_any_element();
        };

        let tool_id = snap.id().to_string();
        let enabled = snap.enabled;
        let pinned = snap.pinned;
        let is_busy = self.busy_tools.contains(snap.id());
        let (can_up, can_down) = self
            .move_caps
            .get(snap.id())
            .copied()
            .unwrap_or((false, false));

        let border = theme.border;
        let recessed = recessed_bg(theme);
        let radius_lg = theme.radius_tokens().lg;
        let mono_font = theme.mono_font_family.clone();

        let status_badge = if enabled {
            StatusBadge::new(
                tr(lang, TextKey::ToolMgrBadgeEnabled),
                SemanticTone::Success,
            )
            .dot()
        } else {
            StatusBadge::new(tr(lang, TextKey::ToolMgrBadgeDisabled), SemanticTone::Muted).dot()
        };

        // Identity + Action Row
        let tid_open = tool_id.clone();
        let tid_pin = tool_id.clone();
        let tid_up = tool_id.clone();
        let tid_down = tool_id.clone();
        let tid_guide = tool_id.clone();
        let view_menu = cx.entity().downgrade();

        let identity_header = h_flex()
            .w_full()
            .flex_wrap()
            .items_start()
            .justify_between()
            .gap_3()
            .child(
                h_flex()
                    .flex_1()
                    .min_w(rems(14.0))
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .size_10()
                            .flex_shrink_0()
                            .rounded(radius_lg)
                            .border_1()
                            .border_color(border)
                            .bg(recessed)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(tool_icon_to_icon_name(snap.icon()))
                                    .with_size(Size::Medium)
                                    .text_color(if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(snap.display_name.clone()),
                                    )
                                    .child(status_badge)
                                    .when(pinned, |row| {
                                        row.child(
                                            div()
                                                .px_2()
                                                .py(rems(0.125))
                                                .rounded(theme.radius_full())
                                                .bg(theme.muted)
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(tr(lang, TextKey::ToolMgrBadgePinned)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(relative(1.45))
                                    .text_color(theme.muted_foreground)
                                    .child(snap.description.clone()),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .child(
                        Button::new("tool-mgr-open")
                            .compact()
                            .small()
                            .icon(IconName::ArrowRight)
                            .label(tr(lang, TextKey::ToolMgrBtnOpen))
                            .disabled(!enabled)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ToolManagerEvent::OpenTool {
                                    tool_id: tid_open.clone(),
                                    workflow_id: None,
                                });
                            })),
                    )
                    .child(
                        Button::new("tool-mgr-pin")
                            .secondary()
                            .compact()
                            .small()
                            .icon(if pinned {
                                IconName::PinOff
                            } else {
                                IconName::Pin
                            })
                            .label(tr(
                                lang,
                                if pinned {
                                    TextKey::ToolMgrBtnUnpin
                                } else {
                                    TextKey::ToolMgrBtnPin
                                },
                            ))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ToolManagerEvent::TogglePinned {
                                    tool_id: tid_pin.clone(),
                                    pinned: !pinned,
                                });
                            })),
                    )
                    .child(
                        Button::new("tool-mgr-more")
                            .ghost()
                            .compact()
                            .small()
                            .icon(IconName::Ellipsis)
                            .tooltip(tr(lang, TextKey::ToolMgrOverflowTip))
                            .accessibility_label(tr(lang, TextKey::ToolMgrOverflowTip))
                            .dropdown_menu(move |menu, _, _| {
                                let v_up = view_menu.clone();
                                let v_down = view_menu.clone();
                                let v_guide = view_menu.clone();
                                let id_up = tid_up.clone();
                                let id_down = tid_down.clone();
                                let id_guide = tid_guide.clone();
                                menu.item(
                                    PopupMenuItem::new(tr(lang, TextKey::ToolMgrBtnMoveUp))
                                        .disabled(!can_up)
                                        .on_click(move |_, _, cx| {
                                            let _ = v_up.update(cx, |_, cx| {
                                                cx.emit(ToolManagerEvent::MoveInSidebar {
                                                    tool_id: id_up.clone(),
                                                    dir: MoveDirection::Up,
                                                });
                                            });
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new(tr(lang, TextKey::ToolMgrBtnMoveDown))
                                        .disabled(!can_down)
                                        .on_click(move |_, _, cx| {
                                            let _ = v_down.update(cx, |_, cx| {
                                                cx.emit(ToolManagerEvent::MoveInSidebar {
                                                    tool_id: id_down.clone(),
                                                    dir: MoveDirection::Down,
                                                });
                                            });
                                        }),
                                )
                                .separator()
                                .item(
                                    PopupMenuItem::new(tr(lang, TextKey::ToolMgrBtnOpenGuide))
                                        .icon(Icon::new(IconName::BookOpen))
                                        .on_click(move |_, _, cx| {
                                            let _ = v_guide.update(cx, |_, cx| {
                                                cx.emit(ToolManagerEvent::OpenGuide(
                                                    id_guide.clone(),
                                                ));
                                            });
                                        }),
                                )
                            }),
                    ),
            );

        // Capabilities & Workflows section
        let caps = snap.capabilities();
        let connectivity = match (caps.runs_offline, caps.uses_network) {
            (true, true) => tr(lang, TextKey::ToolMgrValOfflineAndNetwork),
            (true, false) => tr(lang, TextKey::ToolMgrValOffline),
            (false, true) => tr(lang, TextKey::ToolMgrValNetwork),
            (false, false) => tr(lang, TextKey::ToolMgrValOffline),
        };
        let cli_text = format!("nexa {}", snap.cli_command());
        let cli_copy = cli_text.clone();

        let capabilities_section = v_flex()
            .gap_2()
            .child(section_heading(
                tr(lang, TextKey::ToolMgrSecCapabilities),
                theme.muted_foreground,
            ))
            .child(
                v_flex()
                    .rounded(radius_lg)
                    .border_1()
                    .border_color(border)
                    .bg(recessed)
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblCategory),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(tr(lang, tool_category_title_key(snap.category()))),
                    ))
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblConnectivity),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(connectivity),
                    ))
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblCli),
                        !snap.workflows.is_empty(),
                        theme.muted_foreground,
                        border,
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(theme.foreground)
                                    .child(cli_text),
                            )
                            .child(
                                Clipboard::new("tool-mgr-copy-cli")
                                    .xsmall()
                                    .tooltip(tr(lang, TextKey::ToolMgrTipCopyCli))
                                    .accessibility_label(tr(lang, TextKey::ToolMgrTipCopyCli))
                                    .value(cli_copy),
                            ),
                    ))
                    .when(!snap.workflows.is_empty(), |card| {
                        let wf_len = snap.workflows.len();
                        card.children(snap.workflows.iter().enumerate().map(|(ix, wf)| {
                            let is_last = ix + 1 == wf_len;
                            let tid_wf = tool_id.clone();
                            let wid = wf.id.clone();
                            h_flex()
                                .id(ElementId::Name(
                                    format!("tool-mgr-wf-{tool_id}-{}", wf.id).into(),
                                ))
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_3p5()
                                .py_2p5()
                                .when(!is_last, |el| el.border_b_1().border_color(border))
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Icon::new(tool_icon_to_icon_name(wf.icon))
                                                .with_size(Size::XSmall)
                                                .text_color(theme.muted_foreground),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme.foreground)
                                                        .truncate()
                                                        .child(wf.display_name.clone()),
                                                )
                                                .when(!wf.description.is_empty(), |col| {
                                                    col.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .truncate()
                                                            .child(wf.description.clone()),
                                                    )
                                                }),
                                        ),
                                )
                                .child(
                                    Button::new(ElementId::Name(
                                        format!("tool-mgr-wf-open-{tool_id}-{}", wf.id).into(),
                                    ))
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .label(tr(lang, TextKey::ToolMgrBtnOpen))
                                    .disabled(!enabled)
                                    .on_click(cx.listener(
                                        move |_, _, _, cx| {
                                            cx.emit(ToolManagerEvent::OpenTool {
                                                tool_id: tid_wf.clone(),
                                                workflow_id: Some(wid.clone()),
                                            });
                                        },
                                    )),
                                )
                        }))
                    })
                    .when(snap.workflows.is_empty(), |card| {
                        card.child(
                            div()
                                .px_3p5()
                                .py_2p5()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(tr(lang, TextKey::ToolMgrNoWorkflows)),
                        )
                    }),
            );

        // Conditional Authentication section (AuthRequirement::Provider only)
        let auth_section = match snap.auth() {
            AuthRequirement::None => None,
            AuthRequirement::Provider { provider_name, .. } => {
                let (tone, status_label, account_summary, has_session) = match &snap.auth_status {
                    ToolAuthStatus::Authenticated {
                        identity,
                        organization,
                        expires_in_secs,
                    } => {
                        let tone = match expires_in_secs {
                            Some(s) if *s <= 0 => SemanticTone::Danger,
                            Some(s) if *s <= 300 => SemanticTone::Warning,
                            _ => SemanticTone::Success,
                        };
                        let label = match expires_in_secs {
                            Some(s) if *s <= 0 => tr(lang, TextKey::SessionExpired),
                            Some(s) if *s <= 300 => tr(lang, TextKey::SessionExpiring),
                            _ => tr(lang, TextKey::SessionOnline),
                        };
                        let mut parts = Vec::new();
                        if let Some(org) = organization.as_deref().filter(|s| !s.is_empty()) {
                            parts.push(org.to_string());
                        }
                        if let Some(id) = identity.as_deref().filter(|s| !s.is_empty()) {
                            parts.push(id.to_string());
                        }
                        if expires_in_secs.is_some() {
                            parts.push(format_ttl(lang, *expires_in_secs));
                        }
                        let summary = if parts.is_empty() {
                            "—".to_string()
                        } else {
                            parts.join(" · ")
                        };
                        (tone, label, summary, true)
                    }
                    ToolAuthStatus::Expired { identity } => {
                        let summary = identity.clone().unwrap_or_else(|| "—".to_string());
                        (
                            SemanticTone::Danger,
                            tr(lang, TextKey::SessionExpired),
                            summary,
                            true,
                        )
                    }
                    ToolAuthStatus::SignedOut => (
                        SemanticTone::Muted,
                        tr(lang, TextKey::SessionOffline),
                        tr(lang, TextKey::PhNotLoggedIn).to_string(),
                        false,
                    ),
                    ToolAuthStatus::NotRequired => {
                        (SemanticTone::Muted, "—", "—".to_string(), false)
                    }
                };

                let tid_auth = tool_id.clone();
                let tid_signout = tool_id.clone();

                Some(
                    v_flex()
                        .gap_2()
                        .child(section_heading(
                            tr(lang, TextKey::ToolMgrSecAuth),
                            theme.muted_foreground,
                        ))
                        .child(
                            v_flex()
                                .rounded(radius_lg)
                                .border_1()
                                .border_color(border)
                                .bg(recessed)
                                .child(inspector_row(
                                    tr(lang, TextKey::ToolMgrLblProvider),
                                    true,
                                    theme.muted_foreground,
                                    border,
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.foreground)
                                        .child(provider_name),
                                ))
                                .child(inspector_row(
                                    tr(lang, TextKey::ToolMgrLblAuthStatus),
                                    true,
                                    theme.muted_foreground,
                                    border,
                                    StatusBadge::new(status_label, tone).dot(),
                                ))
                                .child(inspector_row(
                                    tr(lang, TextKey::ToolMgrLblAccount),
                                    true,
                                    theme.muted_foreground,
                                    border,
                                    div()
                                        .text_xs()
                                        .text_color(theme.foreground)
                                        .truncate()
                                        .child(account_summary),
                                ))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_end()
                                        .gap_2()
                                        .px_3p5()
                                        .py_2p5()
                                        .when(has_session, |row| {
                                            row.child(
                                                Button::new("tool-mgr-sign-out")
                                                    .secondary()
                                                    .compact()
                                                    .small()
                                                    .label(tr(lang, TextKey::ToolMgrBtnSignOut))
                                                    .disabled(is_busy)
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.emit(ToolManagerEvent::SignOutTool(
                                                            tid_signout.clone(),
                                                        ));
                                                    })),
                                            )
                                        })
                                        .child(
                                            Button::new("tool-mgr-auth-dialog")
                                                .secondary()
                                                .compact()
                                                .small()
                                                .icon(IconName::KeyRound)
                                                .label(tr(
                                                    lang,
                                                    if has_session {
                                                        TextKey::ToolMgrBtnSwitchAccount
                                                    } else {
                                                        TextKey::ToolMgrBtnSignIn
                                                    },
                                                ))
                                                .disabled(is_busy)
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(ToolManagerEvent::OpenAuthDialog(
                                                        tid_auth.clone(),
                                                    ));
                                                })),
                                        ),
                                ),
                        ),
                )
            }
        };

        // Maintenance & Reset section
        let tid_cache = tool_id.clone();
        let snap_for_reset = snap.clone();
        let maintenance_section = v_flex()
            .gap_2()
            .child(section_heading(
                tr(lang, TextKey::ToolMgrSecMaintenance),
                theme.muted_foreground,
            ))
            .child(
                v_flex()
                    .rounded(radius_lg)
                    .border_1()
                    .border_color(border)
                    .bg(recessed)
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblCachedCatalogs),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .font_family(mono_font.clone())
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(snap.cached_catalog_count.to_string()),
                    ))
                    .child(inspector_row(
                        tr(lang, TextKey::ToolMgrLblKvEntries),
                        true,
                        theme.muted_foreground,
                        border,
                        div()
                            .font_family(mono_font)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(snap.kv_entry_count.to_string()),
                    ))
                    .child(self.directory_row(
                        &tool_id,
                        "config-dir",
                        tr(lang, TextKey::ToolMgrLblConfigDir),
                        &snap.config_dir,
                        true,
                        cx,
                    ))
                    .child(self.directory_row(
                        &tool_id,
                        "output-dir",
                        tr(lang, TextKey::ToolMgrLblOutputDir),
                        &snap.output_dir,
                        true,
                        cx,
                    ))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .px_3p5()
                            .py_2p5()
                            .child(
                                Button::new("tool-mgr-clear-cache")
                                    .secondary()
                                    .compact()
                                    .small()
                                    .icon(IconName::Trash)
                                    .label(tr(lang, TextKey::ToolMgrBtnClearCache))
                                    .disabled(is_busy || snap.cached_catalog_count == 0)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(ToolManagerEvent::ClearCache(tid_cache.clone()));
                                    })),
                            )
                            .child(
                                Button::new("tool-mgr-reset-prefs")
                                    .danger()
                                    .outline()
                                    .compact()
                                    .small()
                                    .icon(IconName::RotateCcw)
                                    .label(tr(lang, TextKey::ToolMgrBtnResetPrefs))
                                    .disabled(is_busy)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_reset_confirmation(&snap_for_reset, window, cx);
                                    })),
                            ),
                    ),
            );

        div()
            .id("tool-mgr-inspector-scroll")
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(46.0))
                    .p_5()
                    .gap_5()
                    .child(identity_header)
                    .child(capabilities_section)
                    .when_some(auth_section, |col, sec| col.child(sec))
                    .child(maintenance_section),
            )
            .into_any_element()
    }

    fn directory_row(
        &self,
        tool_id: &str,
        row_key: &'static str,
        label: &'static str,
        path: &Path,
        border_bottom: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let lang = self.lang;
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let mono_font = theme.mono_font_family.clone();

        let full_path = path.display().to_string();
        let display_path = elide_path_middle(&full_path, 44);
        let tip_path = full_path.clone();
        let copy_tip = tr(lang, TextKey::ToolMgrTipCopyPath);
        let open_tip = tr(lang, TextKey::ToolMgrTipOpenFolder);
        let open_path = path.to_path_buf();

        inspector_row(
            label,
            border_bottom,
            muted_fg,
            border,
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("tool-mgr-{tool_id}-{row_key}-path").into(),
                        ))
                        .min_w_0()
                        .truncate()
                        .font_family(mono_font)
                        .text_xs()
                        .text_color(muted_fg)
                        .tooltip(move |window, cx| Tooltip::new(tip_path.clone()).build(window, cx))
                        .child(display_path),
                )
                .child(
                    Clipboard::new(ElementId::Name(
                        format!("tool-mgr-{tool_id}-{row_key}-copy").into(),
                    ))
                    .xsmall()
                    .tooltip(copy_tip)
                    .accessibility_label(copy_tip)
                    .value(full_path),
                )
                .child(
                    Button::new(ElementId::Name(
                        format!("tool-mgr-{tool_id}-{row_key}-open").into(),
                    ))
                    .ghost()
                    .compact()
                    .xsmall()
                    .flex_shrink_0()
                    .icon(IconName::FolderOpen)
                    .tooltip(open_tip)
                    .accessibility_label(open_tip)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ToolManagerEvent::OpenFolder(open_path.clone()));
                    })),
                ),
        )
    }
}

fn section_heading(title: &'static str, color: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .px_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(title)
}

fn inspector_row(
    label: &'static str,
    border_bottom: bool,
    muted_fg: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    right: impl IntoElement,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_center()
        .justify_between()
        .gap_3()
        .px_3p5()
        .py_2p5()
        .when(border_bottom, |el| el.border_b_1().border_color(border))
        .child(
            div()
                .text_xs()
                .text_color(muted_fg)
                .flex_shrink_0()
                .child(label),
        )
        .child(div().flex_1().min_w_0().flex().justify_end().child(right))
}
