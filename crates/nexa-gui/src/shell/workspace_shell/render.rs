use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, ElementId, ExternalPaths, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, ObjectFit, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, rems,
};

use crate::i18n::{TextKey, tr};
use crate::shared::actions::{
    CheckForUpdates, CloseTab, CopySelection, ExportSupportBundle, NavigateBack, NavigateForward,
    NextTab, OpenAbout, OpenFile, OpenPreferences, OpenPrivacy, OpenReportsRoot, OpenSecurity,
    OpenSponsor, OpenTerms, OpenToolManager, OpenUserGuide, PrevTab, PurgeOldReports, QuitApp,
    StartAction, StopAction, ToggleSidebar, ValidateAction, WORKSPACE_KEY_CONTEXT,
};
use crate::shared::assets::ASSET_APP_ICON;
use crate::shared::components::{
    BannerAction, ErrorBanner, NAV_RAIL_WIDTH_REMS, NavHelpAction, NavRail, TitlebarTabStrip,
    WorkspaceTabItem, build_help_nav_section, build_workspace_nav_sections, nav_target_element_id,
    tool_icon_to_icon_name,
};
use crate::shared::dialogs::{
    about::open_about_dialog, legal::open_legal_dialog, sponsor::open_sponsor_dialog,
};
use crate::shell::guide_view::GuideTab;
use crate::tools::{NavTarget, ToolCommand, ToolNavEntry, ToolStatusSlot};

use super::{ShellNoticeAction, WorkspaceShellView};

impl WorkspaceShellView {
    fn render_titlebar(
        &self,
        nav_entries: &[ToolNavEntry],
        cx: &mut Context<Self>,
    ) -> TitlebarTabStrip {
        let lang = self.lang;
        let collapsed = self.sidebar_collapsed;
        let can_back = self.tab_state.can_go_back();
        let can_fwd = self.tab_state.can_go_forward();
        let open_tabs = self.tab_state.open_tabs();
        let closable = open_tabs.len() > 1;

        let ws_toggle = cx.entity().downgrade();
        let ws_back = cx.entity().downgrade();
        let ws_fwd = cx.entity().downgrade();

        let tabs: Vec<WorkspaceTabItem> = open_tabs
            .iter()
            .map(|target| {
                let (label, icon) = self.tab_meta(target);
                let active = *target == self.nav_target;
                let ws_select = cx.entity().downgrade();
                let ws_close = cx.entity().downgrade();
                let target_select = target.clone();
                let target_close = target.clone();

                let item = WorkspaceTabItem::new(
                    ElementId::Name(nav_target_element_id(target)),
                    label,
                    icon,
                    active,
                    move |window, cx| {
                        let _ = ws_select.update(cx, |v, cx| {
                            v.select_nav_target(target_select.clone(), window, cx);
                        });
                    },
                )
                .closable(closable);

                if closable {
                    item.on_close(move |window, cx| {
                        let _ = ws_close.update(cx, |v, cx| {
                            v.close_tab(target_close.clone(), window, cx);
                        });
                    })
                } else {
                    item
                }
            })
            .collect();

        let tools_for_plus: Vec<(NavTarget, String, IconName, bool)> = nav_entries
            .iter()
            .map(|entry| {
                let disabled = entry.disabled || !self.can_switch_to(&entry.target, cx);
                (
                    entry.target.clone(),
                    entry.label.clone(),
                    tool_icon_to_icon_name(entry.icon),
                    disabled,
                )
            })
            .collect();
        let ws_plus = cx.entity().downgrade();

        let plus_btn = div()
            .id("titlebar-new-tab-wrap")
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                Button::new("titlebar-new-tab")
                    .ghost()
                    .compact()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip(tr(lang, TextKey::TooltipNewTab))
                    .accessibility_label(tr(lang, TextKey::TooltipNewTab))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (target, label, icon, disabled) in &tools_for_plus {
                            let ws_m = ws_plus.clone();
                            let nav_target = target.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label.clone())
                                    .icon(Icon::new(*icon))
                                    .disabled(*disabled)
                                    .on_click(move |_, window, cx| {
                                        let _ = ws_m.update(cx, |v, cx| {
                                            v.select_nav_target(nav_target.clone(), window, cx);
                                        });
                                    }),
                            );
                        }
                        if !tools_for_plus.is_empty() {
                            menu = menu.separator();
                        }
                        let ws_m = ws_plus.clone();
                        let ws_h = ws_plus.clone();
                        let ws_s = ws_plus.clone();
                        let ws_g = ws_plus.clone();
                        menu.item(
                            PopupMenuItem::new(tr(lang, TextKey::NavToolManager))
                                .icon(Icon::new(IconName::SlidersHorizontal))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_m.update(cx, |v, cx| {
                                        v.select_nav_target(NavTarget::ToolManager, window, cx);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::NavHistory))
                                .icon(Icon::new(IconName::Clock))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_h.update(cx, |v, cx| {
                                        v.select_nav_target(NavTarget::History, window, cx);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::NavSettings))
                                .icon(Icon::new(IconName::Settings))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_s.update(cx, |v, cx| {
                                        v.select_nav_target(NavTarget::Settings, window, cx);
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr(lang, TextKey::MenuUserGuide))
                                .icon(Icon::new(IconName::BookOpen))
                                .on_click(move |_, window, cx| {
                                    let _ = ws_g.update(cx, |v, cx| {
                                        v.open_guide_tab(GuideTab::Core, window, cx);
                                    });
                                }),
                        )
                    }),
            );

        TitlebarTabStrip::new()
            .when(!collapsed, |strip| {
                strip.leading_zone_width(rems(NAV_RAIL_WIDTH_REMS))
            })
            .sidebar_toggle(
                collapsed,
                tr(
                    lang,
                    if collapsed {
                        TextKey::TooltipExpandSidebar
                    } else {
                        TextKey::TooltipCollapseSidebar
                    },
                ),
                move |_, cx| {
                    let _ = ws_toggle.update(cx, |v, cx| v.toggle_sidebar(cx));
                },
            )
            .nav_history(
                can_back,
                can_fwd,
                tr(lang, TextKey::TooltipBack),
                tr(lang, TextKey::TooltipForward),
                move |window, cx| {
                    let _ = ws_back.update(cx, |v, cx| v.go_back(window, cx));
                },
                move |window, cx| {
                    let _ = ws_fwd.update(cx, |v, cx| v.go_forward(window, cx));
                },
            )
            .tabs(tabs)
            .plus_slot(plus_btn)
    }

    fn render_default_sidebar_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let collapsed = self.sidebar_collapsed;

        let badge = h_flex()
            .id("sidebar-nexa-badge")
            .h_7()
            .items_center()
            .when(collapsed, |el| el.justify_center().px_0())
            .when(!collapsed, |el| el.gap_2().px_2())
            .when(collapsed, |el| {
                el.tooltip(|window, cx| Tooltip::new("Nexa").build(window, cx))
            })
            .child(
                img(ASSET_APP_ICON)
                    .size(rems(1.125))
                    .object_fit(ObjectFit::Contain)
                    .flex_shrink_0(),
            )
            .when(!collapsed, |row| {
                row.child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .truncate()
                        .child("Nexa"),
                )
            });

        h_flex()
            .w_full()
            .items_center()
            .when(collapsed, |el| el.justify_center())
            .when(!collapsed, |el| el.justify_between())
            .child(badge)
            .into_any_element()
    }
}

impl Render for WorkspaceShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Render active mounted tool chrome & content before immutable shell helpers.
        let (tool_banners, tool_status_slot, tool_content) = if let Some(tid) =
            self.nav_target.tool_id()
            && let Some(inst) = self.mounted_tools.get_mut(tid)
        {
            (
                inst.render_banners(window, cx),
                inst.render_status_bar_items(window, cx),
                Some(inst.render_content(window, cx)),
            )
        } else {
            (Vec::new(), ToolStatusSlot::default(), None)
        };

        let mut nav_entries = self.enabled_nav_entries();
        for entry in &mut nav_entries {
            if !self.can_switch_to(&entry.target, cx) {
                entry.disabled = true;
            }
        }

        let titlebar = self.render_titlebar(&nav_entries, cx);
        let sidebar_header = self.render_default_sidebar_header(cx);
        let status_bar = self.render_status_bar(tool_status_slot, cx);

        let theme = cx.theme();
        let lang = self.lang;
        let drop_target_bg = theme.drop_target;

        let notice_el = self.shell_notice.clone().map(|(kind, text, action)| {
            let ws = cx.entity().downgrade();
            let mut banner =
                ErrorBanner::new(kind, text).on_dismiss("ws-notice-dismiss", move |_, cx| {
                    let _ = ws.update(cx, |v, cx| {
                        v.shell_notice = None;
                        cx.notify();
                    });
                });
            if let Some(act) = action {
                match act {
                    ShellNoticeAction::EnableToolAndLoadHistory(req) => {
                        let ws_enable = cx.entity().downgrade();
                        banner = banner.primary_action(BannerAction {
                            id: ElementId::Name("ws-notice-enable-tool-history".into()),
                            label: tr(lang, TextKey::HistBtnEnableAndLoad).into(),
                            icon: Some(IconName::RotateCcw),
                            on_click: Rc::new(move |window, cx| {
                                let req = req.clone();
                                let _ = ws_enable.update(cx, |v, cx| {
                                    v.enable_tool_and_load_history(req, window, cx);
                                });
                            }),
                        });
                    }
                }
            }
            banner.into_any_element()
        });

        let has_banners = notice_el.is_some() || !tool_banners.is_empty();

        let ws_nav = cx.entity().downgrade();
        let mut nav_sections = build_workspace_nav_sections(
            &self.tool_snapshots,
            &nav_entries,
            lang,
            &self.nav_target,
            false,
            Rc::new(move |target, window, cx| {
                let _ = ws_nav.update(cx, |v, cx| {
                    v.select_nav_target(target, window, cx);
                });
            }),
        );
        let ws_help = cx.entity().downgrade();
        nav_sections.push(build_help_nav_section(
            lang,
            &self.nav_target,
            Rc::new(move |action, window, cx| {
                let _ = ws_help.update(cx, |v, cx| match action {
                    NavHelpAction::UserGuide => v.open_guide_tab(GuideTab::Core, window, cx),
                    NavHelpAction::SupportBundle => v.open_support_bundle(window, cx),
                    NavHelpAction::Legal => open_legal_dialog(v.lang, 0, window, cx),
                    NavHelpAction::About => open_about_dialog(v.lang, window, cx),
                });
            }),
        ));

        let sidebar_update_footer = self.render_sidebar_update_slot(cx);

        let nav_rail = NavRail::new(nav_sections)
            .collapsed(self.sidebar_collapsed)
            .header(sidebar_header)
            .when_some(sidebar_update_footer, |rail, footer| rail.footer(footer));

        let active_content = match &self.nav_target {
            NavTarget::Tool { .. } => {
                tool_content.unwrap_or_else(|| self.tool_manager_view.clone().into_any_element())
            }
            NavTarget::ToolManager => self.tool_manager_view.clone().into_any_element(),
            NavTarget::History => self.history_view.clone().into_any_element(),
            NavTarget::Settings => self.settings_view.clone().into_any_element(),
            NavTarget::Guide => self.guide_view.clone().into_any_element(),
        };

        v_flex()
            .id("nexa-workspace-root")
            .key_context(WORKSPACE_KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &QuitApp, window, cx| {
                if this.is_busy(cx) {
                    this.cancel_all_for_close(window, cx);
                    cx.stop_propagation();
                } else {
                    this.persist_state(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _window, cx| {
                this.toggle_sidebar(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenToolManager, window, cx| {
                this.select_nav_target(NavTarget::ToolManager, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                this.close_active_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NavigateBack, window, cx| {
                this.go_back(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NavigateForward, window, cx| {
                this.go_forward(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                this.select_next_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevTab, window, cx| {
                this.select_prev_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| {
                this.route_tool_command(ToolCommand::OpenFile, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPreferences, window, cx| {
                this.select_nav_target(NavTarget::Settings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ValidateAction, window, cx| {
                this.route_tool_command(ToolCommand::Validate, window, cx);
            }))
            .on_action(cx.listener(|this, _: &StartAction, window, cx| {
                this.route_tool_command(ToolCommand::StartAction, window, cx);
            }))
            .on_action(cx.listener(|this, _: &StopAction, window, cx| {
                this.route_tool_command(ToolCommand::StopAction, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopySelection, window, cx| {
                this.route_tool_command(ToolCommand::CopySelection, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenReportsRoot, _window, cx| {
                this.open_reports_root(cx);
            }))
            .on_action(cx.listener(|this, _: &PurgeOldReports, window, cx| {
                this.purge_old_reports_prompt(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenUserGuide, window, cx| {
                this.open_guide_tab(GuideTab::Core, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExportSupportBundle, window, cx| {
                this.open_support_bundle(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenTerms, window, cx| {
                open_legal_dialog(this.lang, 0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenPrivacy, window, cx| {
                open_legal_dialog(this.lang, 1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSecurity, window, cx| {
                open_legal_dialog(this.lang, 2, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSponsor, window, cx| {
                open_sponsor_dialog(this.lang, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenAbout, window, cx| {
                open_about_dialog(this.lang, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CheckForUpdates, window, cx| {
                this.trigger_manual_update_check(window, cx);
            }))
            .drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| style.bg(drop_target_bg))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.route_dropped_paths(paths, window, cx);
            }))
            // Zone 1: 38px Linear Titlebar Tab Strip
            .child(titlebar)
            // Zone 2 + Zone 3: Sidebar + Inset Rounded Main Sheet
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .items_stretch()
                    .child(nav_rail)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .mr_2()
                            .mb_0p5()
                            .rounded(theme.radius_tokens().lg)
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.popover)
                            .overflow_hidden()
                            .when(has_banners, |sheet| {
                                sheet.child(
                                    v_flex()
                                        .px_3p5()
                                        .pt_2p5()
                                        .pb_2()
                                        .gap_1p5()
                                        .border_b_1()
                                        .border_color(theme.border)
                                        .when_some(notice_el, |this, el| this.child(el))
                                        .children(tool_banners),
                                )
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .min_h_0()
                                    .child(active_content),
                            ),
                    ),
            )
            // Zone 4: 28px Bottom Status Bar
            .child(status_bar)
    }
}
