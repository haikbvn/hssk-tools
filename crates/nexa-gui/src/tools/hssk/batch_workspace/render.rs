use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, rems,
};
use nexa_platform::events::Language;
use nexa_tool_hssk::{BatchMode, HSSK_TOOL_ID, HsskUiSettings};

use super::{
    BatchWorkspaceEvent, BatchWorkspaceView, StartBlockReason, WorkspaceTab, elide_middle,
    format_advanced_options_label_for_input, format_start_cta_label, hssk_inline_guide_sections,
    visible_workspace_tabs,
};
use crate::i18n::{TextKey, tr};
use crate::shared::actions::{StartAction, StopAction, ValidateAction, WORKSPACE_KEY_CONTEXT};
use crate::shared::components::{
    DropZone, PageHeader, SafetyStep, SafetyStepper, SegmentedControl, SegmentedOption,
    render_guide_sections,
};
use crate::shared::theme::{SemanticTone, production_banner_colors, recessed_bg, surface_tint};
use crate::tools::hssk::account_switcher::{
    AccountSwitcherCallbacks, render_hssk_account_switcher,
};
use crate::tools::hssk::module_config_panel::PendingConfigDiscard;

impl BatchWorkspaceView {
    fn render_band1_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let has_file = b.input_path().is_some();
        let module = b.active_module();
        let module_title = module.display_name(lang);
        let show_file_actions = has_file && matches!(self.active_tab, WorkspaceTab::Mode(_));

        let ws_signin = cx.entity().downgrade();
        let ws_switch = cx.entity().downgrade();
        let ws_retry = cx.entity().downgrade();
        let ws_signout = cx.entity().downgrade();
        let account_pill = render_hssk_account_switcher(
            lang,
            busy,
            self.services.runtime.hssk().config().login_url.clone(),
            &self.session,
            AccountSwitcherCallbacks {
                on_sign_in: Rc::new(move |_window, cx| {
                    let _ = ws_signin.update(cx, |_, cx| {
                        cx.emit(BatchWorkspaceEvent::RequestSignIn);
                    });
                }),
                on_switch_account: Rc::new(move |_window, cx| {
                    let _ = ws_switch.update(cx, |_, cx| {
                        cx.emit(BatchWorkspaceEvent::RequestSignIn);
                    });
                }),
                on_retry_profile: Rc::new(move |cx| {
                    let _ = ws_retry.update(cx, |_, cx| {
                        cx.emit(BatchWorkspaceEvent::RetryProfile);
                    });
                }),
                on_sign_out: Rc::new(move |_window, cx| {
                    let _ = ws_signout.update(cx, |this, cx| {
                        this.session.update(cx, |s, cx| s.sign_out(cx));
                    });
                }),
            },
            cx,
        );

        let trailing_cluster = h_flex()
            .items_center()
            .gap_1p5()
            .flex_shrink_0()
            .when(show_file_actions, |this| {
                this.child(
                    Button::new("ws-template")
                        .secondary()
                        .compact()
                        .small()
                        .icon(IconName::FileSpreadsheet)
                        .label(tr(lang, TextKey::BtnTemplate))
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.make_excel_template(cx);
                        })),
                )
                .child(Separator::vertical().h_4())
            })
            .child(account_pill);

        PageHeader::new(IconName::Stethoscope, module_title).trailing(trailing_cluster)
    }

    fn render_band2_mode_and_stepper(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let active_tab = self.active_tab;
        let caps = b.active_module().capabilities();
        let logged_in = self.has_valid_token(cx);
        let has_file = b.input_path().is_some();
        let validated = b.display_validated();
        let dry_run = b.dry_run();
        let show_stepper = matches!(active_tab, WorkspaceTab::Mode(_));

        let tabs = visible_workspace_tabs(&caps);
        let selected_ix = tabs.iter().position(|t| *t == active_tab).unwrap_or(0);

        let mut tab_bar = TabBar::new("ws-mode-tabs")
            .underline()
            .with_size(Size::Small)
            .w_full()
            .px_4()
            .selected_index(selected_ix);

        for tab in &tabs {
            let (label_key, icon) = match tab {
                WorkspaceTab::Mode(BatchMode::Create) => (TextKey::ModeCreate, IconName::FilePlus),
                WorkspaceTab::Mode(BatchMode::Update) => (TextKey::ModeUpdate, IconName::Pencil),
                WorkspaceTab::Mode(BatchMode::Delete) => (TextKey::ModeDelete, IconName::Trash),
                WorkspaceTab::Config => (TextKey::TabModuleConfig, IconName::SlidersHorizontal),
                WorkspaceTab::Guide => (TextKey::NavGuide, IconName::BookOpen),
            };
            tab_bar = tab_bar.child(
                Tab::new()
                    .prefix(Icon::new(icon).with_size(Size::XSmall))
                    .label(tr(lang, label_key))
                    .disabled(busy),
            );
        }

        let stepper = SafetyStepper::new(vec![
            SafetyStep::new(tr(lang, TextKey::StepperLogin), logged_in, false),
            SafetyStep::new(tr(lang, TextKey::StepperFile), has_file, false),
            SafetyStep::new(tr(lang, TextKey::StepperValidated), validated, false),
            SafetyStep::new(
                if dry_run {
                    tr(lang, TextKey::StepperDryRun)
                } else {
                    tr(lang, TextKey::StepperCommit)
                },
                false,
                !dry_run,
            ),
        ]);

        tab_bar
            .on_click(cx.listener(move |this, ix: &usize, window, cx| {
                let Some(&target) = tabs.get(*ix) else {
                    return;
                };
                if this.active_tab == target || this.is_busy(cx) {
                    return;
                }
                if this.active_tab == WorkspaceTab::Config && this.is_config_dirty(cx) {
                    match target {
                        WorkspaceTab::Mode(m) => {
                            this.config_panel.update(cx, |c, cx| {
                                c.prompt_discard_for(PendingConfigDiscard::Mode(m), cx);
                            });
                        }
                        WorkspaceTab::Guide => {
                            this.config_panel.update(cx, |c, cx| {
                                c.prompt_discard_for(PendingConfigDiscard::Guide, cx);
                            });
                        }
                        WorkspaceTab::Config => {}
                    }
                    return;
                }
                match target {
                    WorkspaceTab::Mode(m) => this.switch_to_mode(m, cx),
                    WorkspaceTab::Config => {
                        this.active_tab = WorkspaceTab::Config;
                        this.config_panel
                            .update(cx, |c, cx| c.on_opened(window, cx));
                        cx.notify();
                    }
                    WorkspaceTab::Guide => {
                        this.active_tab = WorkspaceTab::Guide;
                        cx.notify();
                    }
                }
            }))
            .when(show_stepper, |tb| {
                tb.suffix(div().flex_shrink_0().pr_2().child(stepper))
            })
    }

    fn render_hero_empty_state(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let mode = b.batch_mode();
        let radius = theme.radius_tokens();
        let drag_bg = theme.drop_target;
        let drag_border = theme.drag_border;

        let mode_note = match mode {
            BatchMode::Create => None,
            BatchMode::Update => Some(tr(lang, TextKey::MsgUpdateNeedsRecordId)),
            BatchMode::Delete => Some(tr(lang, TextKey::MsgDeleteNeedsRecordId)),
        };

        let recent_files: Vec<String> = self
            .services
            .ui_settings
            .lock()
            .map(|u| {
                u.get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                    .recent_files
                    .into_iter()
                    .take(4)
                    .collect()
            })
            .unwrap_or_default();

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                v_flex()
                    .id("ws-hero-drop-card")
                    .w_full()
                    .max_w(rems(36.0))
                    .p_6()
                    .gap_4()
                    .items_center()
                    .rounded(radius.lg)
                    .border_1()
                    .border_dashed()
                    .border_color(theme.input)
                    .bg(recessed_bg(theme))
                    .when(!busy, |this| {
                        this.drag_over::<ExternalPaths>(move |style, _paths, _window, _cx| {
                            style.border_color(drag_border).bg(drag_bg)
                        })
                        .on_drop::<ExternalPaths>(cx.listener(|this, paths, _, cx| {
                            let _ = this.handle_dropped_paths(paths, cx);
                        }))
                    })
                    .child(
                        v_flex()
                            .id("ws-hero-drop-target")
                            .w_full()
                            .items_center()
                            .gap_2()
                            .text_center()
                            .child(
                                div()
                                    .size_10()
                                    .rounded(radius.lg)
                                    .border_1()
                                    .border_color(theme.primary.alpha(0.28))
                                    .bg(surface_tint(theme.primary, theme.is_dark()))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(IconName::FileSpreadsheet)
                                            .with_size(Size::Small)
                                            .text_color(theme.primary),
                                    ),
                            )
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::HeroDropTitle)),
                            )
                            .child(
                                div()
                                    .max_w(rems(30.0))
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr(lang, TextKey::HeroDropSubtitle)),
                            )
                            .when_some(mode_note, |this, note| {
                                this.child(
                                    div()
                                        .max_w(rems(30.0))
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(note),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("ws-hero-choose-excel")
                                    .primary()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label(tr(lang, TextKey::BtnChooseExcel))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.choose_excel(cx);
                                    })),
                            )
                            .child(
                                Button::new("ws-hero-download-template")
                                    .secondary()
                                    .small()
                                    .icon(IconName::FileSpreadsheet)
                                    .label(tr(lang, TextKey::BtnDownloadTemplate))
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _window, cx| {
                                        this.make_excel_template(cx);
                                    })),
                            ),
                    )
                    .when(!recent_files.is_empty(), |this| {
                        this.child(Separator::horizontal()).child(
                            v_flex()
                                .w_full()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.muted_foreground)
                                        .child(tr(lang, TextKey::HeroRecentHeading)),
                                )
                                .children(recent_files.into_iter().map(|path_str| {
                                    let label = elide_middle(&path_str, 58);
                                    Button::new(gpui_kit::ElementId::Name(
                                        format!("ws-hero-recent-{path_str}").into(),
                                    ))
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::Clock)
                                    .label(label)
                                    .disabled(busy)
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.open_recent_file(path_str.clone(), cx);
                                        },
                                    ))
                                })),
                        )
                    }),
            )
    }

    fn render_band3_workbook_strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let show_validating = b.is_validation_indicator_visible();
        let mode = b.batch_mode();
        let caps = b.active_module().capabilities();
        let input_path = b.input_path().cloned();
        let has_file = input_path.is_some();
        let validated = b.display_validated();

        let (file_label, parent_label) = match input_path.as_ref() {
            Some(path) => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| elide_middle(n, 42))
                    .unwrap_or_else(|| elide_middle(&path.display().to_string(), 42));
                let parent = path
                    .parent()
                    .map(|p| p.display().to_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| elide_middle(&s, 48).into());
                (Some(name.into()), parent)
            }
            None => (None, None),
        };

        let recent_files: Vec<String> = self
            .services
            .ui_settings
            .lock()
            .map(|u| {
                u.get_tool_settings::<HsskUiSettings>(HSSK_TOOL_ID)
                    .recent_files
            })
            .unwrap_or_default();
        let ws = cx.entity().downgrade();

        let recent_btn = Button::new("ws-recent-files")
            .secondary()
            .compact()
            .small()
            .dropdown_caret(true)
            .disabled(busy)
            .label(tr(lang, TextKey::BtnRecentFiles))
            .dropdown_menu(move |mut menu, _, _| {
                if recent_files.is_empty() {
                    menu = menu.item(
                        PopupMenuItem::new(tr(lang, TextKey::MenuRecentEmpty)).disabled(true),
                    );
                } else {
                    for p in &recent_files {
                        let p_owned = p.clone();
                        let label = elide_middle(p, 54);
                        let ws_click = ws.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let _ = ws_click.update(cx, |v, cx| {
                                v.open_recent_file(p_owned.clone(), cx);
                            });
                        }));
                    }
                }
                menu
            });

        let drop_zone = DropZone::new("ws-excel-dropzone", tr(lang, TextKey::LblNoFile))
            .active_file(file_label)
            .secondary_text(parent_label)
            .tooltip(tr(lang, TextKey::TipDropZoneSwitch))
            .disabled(busy)
            .on_click({
                let ws_click = cx.entity().downgrade();
                move |_, cx| {
                    let _ = ws_click.update(cx, |v, cx| v.choose_excel(cx));
                }
            })
            .on_drop({
                let ws_drop = cx.entity().downgrade();
                move |paths, _, cx| {
                    let _ = ws_drop.update(cx, |v, cx| {
                        let _ = v.handle_dropped_paths(paths, cx);
                    });
                }
            });

        let show_autofill =
            caps.supports_autofill && matches!(mode, BatchMode::Update | BatchMode::Delete);

        let validate_disabled = !has_file || busy || show_validating;
        let validate_icon = if validated {
            IconName::CircleCheck
        } else {
            IconName::FileCheck
        };

        let validate_btn = Button::new("ws-validate")
            .secondary()
            .compact()
            .small()
            .icon(validate_icon)
            .label(tr(lang, TextKey::BtnRevalidate))
            .loading(show_validating)
            .tooltip_with_action(
                tr(lang, TextKey::TipValidate),
                &ValidateAction,
                Some(WORKSPACE_KEY_CONTEXT),
            )
            .disabled(validate_disabled)
            .on_click(cx.listener(|this, _, _window, cx| {
                this.start_validate(cx);
            }));

        h_flex()
            .min_h(rems(2.625))
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_1p5()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(recessed_bg(theme))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(rems(15.0))
                    .items_center()
                    .gap_1p5()
                    .child(drop_zone)
                    .child(recent_btn),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when_some(input_path, |this, path_to_open| {
                        this.child(
                            Button::new("ws-open-excel-file")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::ExternalLink)
                                .label(tr(lang, TextKey::BtnOpenExcelFile))
                                .disabled(busy)
                                .on_click(move |_, _, _| {
                                    let _ = open::that_detached(&path_to_open);
                                }),
                        )
                    })
                    .when(show_autofill, |this| {
                        this.child(
                            Button::new("ws-autofill-record-id")
                                .secondary()
                                .compact()
                                .small()
                                .icon(IconName::WandSparkles)
                                .label(tr(lang, TextKey::BtnAutofillRecordId))
                                .tooltip(tr(lang, TextKey::TipAutofillRecordId))
                                .disabled(!has_file || busy || show_validating)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.run_autofill(cx);
                                })),
                        )
                    })
                    .child(validate_btn),
            )
    }

    fn render_band4_execution_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let can_cancel = b.can_cancel();
        let mode = b.batch_mode();
        let dry_run = b.dry_run();
        let retry_pending = b.retry_pending();
        let show_retry_pending =
            mode == BatchMode::Create && (b.has_pending_verify() || retry_pending);
        let pending_count = b.pending_count();
        let parsed_limit = self.parsed_limit(cx);
        let delay_secs = self.parsed_delay(cx);
        let adv_label = format_advanced_options_label_for_input(lang, parsed_limit, delay_secs);
        let start_label = format_start_cta_label(
            lang,
            dry_run,
            mode,
            parsed_limit.ok().and_then(|_| b.display_validation()),
            parsed_limit.unwrap_or(0) as usize,
        );
        let visual_readiness = self.visual_start_readiness(cx);
        let start_tooltip = Self::start_tooltip_for(lang, visual_readiness, dry_run);

        let ws_dry = cx.entity().downgrade();
        let ws_live = cx.entity().downgrade();
        let safety_switch = SegmentedControl::new(vec![
            SegmentedOption::new(
                "ws-safety-dryrun",
                tr(lang, TextKey::SafetyModeDryRun),
                dry_run,
                move |_, cx| {
                    let _ = ws_dry.update(cx, |this, cx| {
                        this.batch.update(cx, |b, cx| b.set_dry_run(true, cx));
                        cx.notify();
                    });
                },
            )
            .icon(IconName::ShieldCheck)
            .primary_accent(),
            SegmentedOption::new(
                "ws-safety-live",
                tr(lang, TextKey::SafetyModeLive),
                !dry_run,
                move |_, cx| {
                    let _ = ws_live.update(cx, |this, cx| {
                        this.batch.update(cx, |b, cx| b.set_dry_run(false, cx));
                        cx.notify();
                    });
                },
            )
            .icon(IconName::TriangleAlert)
            .tone(SemanticTone::Danger),
        ])
        .disabled(busy);

        let adv_btn = Button::new("ws-advanced-options")
            .compact()
            .small()
            .icon(IconName::SlidersHorizontal)
            .label(adv_label)
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced_open = !this.advanced_open;
                cx.notify();
            }));
        let adv_btn = if self.advanced_open {
            adv_btn.secondary()
        } else {
            adv_btn.outline()
        };

        h_flex()
            .min_h_11()
            .flex_shrink_0()
            .px_4()
            .py_1p5()
            .items_center()
            .justify_between()
            .gap_2p5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(safety_switch)
                    .child(adv_btn)
                    .when(mode == BatchMode::Create && pending_count > 0, |this| {
                        this.child(
                            Button::new("ws-review-pending")
                                .compact()
                                .small()
                                .outline()
                                .label(
                                    tr(lang, TextKey::PendingReviewButton)
                                        .replace("{count}", &pending_count.to_string()),
                                )
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.review_pending(window, cx)
                                })),
                        )
                    })
                    .when(show_retry_pending, |this| {
                        this.child(
                            Checkbox::new("ws-retry-pending")
                                .xsmall()
                                .label(tr(lang, TextKey::ChkRetryPending))
                                .tooltip(tr(lang, TextKey::TipRetryPending))
                                .checked(retry_pending)
                                .disabled(busy)
                                .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                    this.batch
                                        .update(cx, |b, cx| b.set_retry_pending(*checked, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .child(
                        Button::new("ws-start-run")
                            .compact()
                            .small()
                            .when(dry_run, |b| b.primary().icon(IconName::Play))
                            .when(!dry_run, |b| b.danger().icon(IconName::TriangleAlert))
                            .label(start_label)
                            .tooltip_with_action(
                                start_tooltip,
                                &StartAction,
                                Some(WORKSPACE_KEY_CONTEXT),
                            )
                            .loading(self.retry_count_loading)
                            .disabled(
                                visual_readiness != StartBlockReason::Ready
                                    || self.retry_count_loading,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.request_start_run(window, cx);
                            })),
                    )
                    .child(
                        Button::new("ws-stop-run")
                            .secondary()
                            .compact()
                            .small()
                            .icon(IconName::Square)
                            .label(tr(lang, TextKey::BtnStop))
                            .tooltip_with_action(
                                tr(lang, TextKey::TipStop),
                                &StopAction,
                                Some(WORKSPACE_KEY_CONTEXT),
                            )
                            .disabled(!can_cancel)
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.stop_active_job(cx);
                            })),
                    ),
            )
    }

    fn render_advanced_drawer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let busy = self.batch.read(cx).is_busy();
        let parsed_limit = self.parsed_limit(cx);
        let limit = parsed_limit.ok().map(|v| v as usize);

        let make_preset = |id: &'static str, key: TextKey, val: &'static str| {
            let target = val.parse::<usize>().unwrap_or(0);
            let active = limit == Some(target);
            let btn = Button::new(id)
                .compact()
                .xsmall()
                .label(tr(lang, key))
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.limit_input.update(cx, |st, cx| {
                        st.set_value(val, window, cx);
                    });
                    this.batch.update(cx, |b, cx| b.set_limit(target, cx));
                    cx.notify();
                }));
            if active {
                btn.secondary()
            } else {
                btn.outline()
            }
        };

        h_flex()
            .flex_shrink_0()
            .flex_wrap()
            .px_4()
            .py_2()
            .items_center()
            .gap_4()
            .border_b_1()
            .border_color(theme.border)
            .bg(recessed_bg(theme))
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(tr(lang, TextKey::LblCanaryPresets)),
                    )
                    .child(make_preset("ws-preset-all", TextKey::PresetAllRows, "0"))
                    .child(make_preset("ws-preset-1", TextKey::PresetOneRow, "1"))
                    .child(make_preset("ws-preset-5", TextKey::PresetFiveRows, "5")),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("ws-limit-label")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .tooltip(move |window, cx| {
                                Tooltip::new(tr(lang, TextKey::TipLimit)).build(window, cx)
                            })
                            .child(tr(lang, TextKey::LblLimit)),
                    )
                    .child(
                        div().w(rems(3.75)).child(
                            Input::new(&self.limit_input)
                                .with_size(Size::Small)
                                .disabled(busy),
                        ),
                    )
                    .when(parsed_limit.is_err(), |this| {
                        this.child(div().text_xs().text_color(theme.danger).child(match lang {
                            Language::Vi => "Không hợp lệ (0–1.000.000)",
                            Language::En => "Invalid (0–1,000,000)",
                        }))
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("ws-delay-label")
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .tooltip(move |window, cx| {
                                Tooltip::new(tr(lang, TextKey::TipDelay)).build(window, cx)
                            })
                            .child(tr(lang, TextKey::LblDelay)),
                    )
                    .child(
                        div().w(rems(3.75)).child(
                            Input::new(&self.delay_input)
                                .with_size(Size::Small)
                                .disabled(busy),
                        ),
                    ),
            )
    }
}

impl Render for BatchWorkspaceView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.lang;
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let has_file = b.input_path().is_some();
        let is_live = !b.dry_run();

        let prod_banner_text = match mode {
            BatchMode::Create => tr(lang, TextKey::BannerProductionCreate),
            BatchMode::Update => tr(lang, TextKey::BannerProductionUpdate),
            BatchMode::Delete => tr(lang, TextKey::BannerProductionDelete),
        };
        let (popover_bg, prod_bg, prod_fg, prod_border) = {
            let theme = cx.theme();
            let (pb, pf, pbd) = production_banner_colors(theme);
            (theme.popover, pb, pf, pbd)
        };

        let in_mode_tab = matches!(self.active_tab, WorkspaceTab::Mode(_));
        let unified_banner = in_mode_tab.then(|| self.render_banners(cx)).flatten();

        let root = v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(popover_bg)
            .child(self.render_band1_header(cx))
            .child(self.render_band2_mode_and_stepper(cx));

        match self.active_tab {
            WorkspaceTab::Config => root.child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.config_panel.clone()),
            ),
            WorkspaceTab::Guide => {
                let module = self.batch.read(cx).active_module();
                let sections = hssk_inline_guide_sections(module.as_ref(), lang);
                root.child(
                    div()
                        .id("ws-inline-guide-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(div().px_6().py_5().child(render_guide_sections(
                            &sections,
                            tr(lang, TextKey::GuideEmptyTool),
                            cx,
                        ))),
                )
            }
            WorkspaceTab::Mode(_) if !has_file => root
                .when_some(unified_banner, |this, el| this.child(el))
                .child(self.render_hero_empty_state(cx)),
            WorkspaceTab::Mode(_) => root
                .child(self.render_band3_workbook_strip(cx))
                .child(self.render_band4_execution_bar(cx))
                .when(self.advanced_open, |this| {
                    this.child(self.render_advanced_drawer(cx))
                })
                .when(is_live, |this| {
                    this.child(
                        h_flex()
                            .h(rems(1.875))
                            .flex_shrink_0()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .px_4()
                            .border_b_1()
                            .border_color(prod_border)
                            .bg(prod_bg)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(prod_fg)
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .with_size(Size::XSmall)
                                    .text_color(prod_fg),
                            )
                            .child(div().truncate().child(prod_banner_text)),
                    )
                })
                .when_some(unified_banner, |this, el| this.child(el))
                .child(self.results_panel.clone()),
        }
    }
}
