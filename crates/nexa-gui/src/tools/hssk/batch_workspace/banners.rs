use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div,
};
use nexa_platform::events::Language;
use nexa_tool_hssk::{AutofillSummary, BatchMode};

use super::{
    BatchWorkspaceEvent, BatchWorkspaceView, FacilityBannerActionKind, WorkspaceTab, elide_middle,
    facility_banner_actions, format_autofill_matched_value,
};
use crate::i18n::{TextKey, tr};
use crate::shared::components::{
    BannerAction, ErrorBanner, ErrorBannerKind, KeyValueGrid, KeyValueItem,
};
use crate::shared::theme::surface_tint;

impl BatchWorkspaceView {
    pub(super) fn render_autofill_strip(
        &self,
        summary: AutofillSummary,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let b = self.batch.read(cx);
        let busy = b.is_busy();
        let show_validating = b.is_validation_indicator_visible();
        let can_lookup_online = summary.unmatched > 0 && self.has_valid_token(cx);
        let heading_key = if summary.matched_online > 0 {
            TextKey::MsgAutofillOnlineSummary
        } else {
            TextKey::MsgAutofillSummary
        };
        let matched_value = format_autofill_matched_value(lang, &summary);
        let open_path = summary.output_path.clone();
        let load_path = summary.output_path.clone();

        v_flex()
            .flex_shrink_0()
            .px_4()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(surface_tint(theme.primary, theme.is_dark()))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.primary)
                            .child(format!(
                                "{}: {}",
                                tr(lang, heading_key),
                                elide_middle(&summary.output_path.display().to_string(), 54)
                            )),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .when(can_lookup_online, |this| {
                                this.child(
                                    Button::new("ws-autofill-online")
                                        .secondary()
                                        .compact()
                                        .xsmall()
                                        .icon(IconName::Globe)
                                        .label(tr(lang, TextKey::BtnAutofillOnline))
                                        .tooltip(tr(lang, TextKey::TipAutofillOnline))
                                        .disabled(busy || show_validating)
                                        .on_click(cx.listener(|this, _, _window, cx| {
                                            this.run_autofill_online(cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("ws-load-autofilled")
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::FileSpreadsheet)
                                    .label(tr(lang, TextKey::BtnLoadAutofilled))
                                    .disabled(busy)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_excel_path(load_path.clone(), cx);
                                    })),
                            )
                            .child(
                                Button::new("ws-open-autofilled")
                                    .secondary()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::ExternalLink)
                                    .label(tr(lang, TextKey::BtnOpenAutofilled))
                                    .disabled(busy)
                                    .on_click(move |_, _, _| {
                                        let _ = open::that_detached(&open_path);
                                    }),
                            )
                            .child(
                                Button::new("ws-dismiss-autofill")
                                    .ghost()
                                    .compact()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .accessibility_label("Dismiss autofill summary")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.autofill_summary = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                KeyValueGrid::new(vec![
                    KeyValueItem::new(tr(lang, TextKey::LblAutofillMatched), matched_value),
                    KeyValueItem::new(
                        tr(lang, TextKey::LblAutofillAlreadyFilled),
                        summary.already_filled.to_string(),
                    ),
                    KeyValueItem::new(
                        tr(lang, TextKey::LblAutofillUnmatched),
                        summary.unmatched.to_string(),
                    )
                    .muted(summary.unmatched == 0),
                ])
                .columns(3),
            )
    }

    pub(super) fn render_banners(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let border_color = theme.border;
        let lang = self.lang;
        let b = self.batch.read(cx);
        let mode = b.batch_mode();
        let dry_run = b.dry_run();
        let has_valid_token = self.has_valid_token(cx);
        let show_facility_prompt = has_valid_token
            && mode == BatchMode::Create
            && !self.has_facility_id_for_run(dry_run, cx);
        let ws = cx.entity().downgrade();
        let pending_count = b.pending_count();
        let can_review = mode == BatchMode::Create && pending_count > 0 && !b.is_busy();
        let with_review_action = |banner: ErrorBanner| {
            if !can_review {
                return banner;
            }
            let view = ws.clone();
            banner.action(BannerAction {
                id: "bw-review-pending".into(),
                label: tr(lang, TextKey::BtnReviewPending).into(),
                icon: None,
                on_click: Rc::new(move |window, cx| {
                    let _ = view.update(cx, |view, cx| view.review_pending(window, cx));
                }),
            })
        };

        let wrap_banner = |banner: ErrorBanner| {
            div()
                .flex_shrink_0()
                .px_4()
                .py_1p5()
                .border_b_1()
                .border_color(border_color)
                .child(banner)
                .into_any_element()
        };
        let pending_banner = || {
            can_review.then(|| {
                wrap_banner(with_review_action(ErrorBanner::new(
                    ErrorBannerKind::Warning,
                    tr(lang, TextKey::PendingReviewBanner)
                        .replace("{count}", &pending_count.to_string()),
                )))
            })
        };

        // 1) Explicit transient notice
        if let Some((kind, text)) = self.notice.clone() {
            let ws_dismiss = ws.clone();
            return Some(wrap_banner(ErrorBanner::new(kind, text).on_dismiss(
                "bw-notice-dismiss",
                move |_, cx| {
                    let _ = ws_dismiss.update(cx, |v, cx| {
                        v.notice = None;
                        cx.notify();
                    });
                },
            )));
        }

        // 2) Offline blocker
        if !has_valid_token {
            let ws_signin = ws.clone();
            return Some(wrap_banner(
                ErrorBanner::new(
                    ErrorBannerKind::Info,
                    tr(lang, TextKey::BannerOfflineBlocker),
                )
                .primary_action(BannerAction {
                    id: gpui_kit::ElementId::Name("bw-offline-signin".into()),
                    label: tr(lang, TextKey::BtnSignInNow).into(),
                    icon: Some(IconName::User),
                    on_click: Rc::new(move |_, cx| {
                        let _ = ws_signin.update(cx, |_, cx| {
                            cx.emit(BatchWorkspaceEvent::RequestSignIn);
                        });
                    }),
                }),
            ));
        }

        // 3) Missing facility blocker (Create mode)
        if show_facility_prompt {
            let facility_banner_text = if dry_run {
                tr(lang, TextKey::InlineFacilityMissing)
            } else {
                tr(lang, TextKey::InlineAccountFacilityMissing)
            };
            let mut banner = ErrorBanner::new(ErrorBannerKind::Warning, facility_banner_text);
            for action_kind in facility_banner_actions(dry_run) {
                let ws_action = ws.clone();
                let action = match action_kind {
                    FacilityBannerActionKind::RetryProfile => BannerAction {
                        id: gpui_kit::ElementId::Name("bw-retry-profile".into()),
                        label: tr(lang, TextKey::RetryProfileCta).into(),
                        icon: Some(IconName::RefreshCw),
                        on_click: Rc::new(move |_, cx| {
                            let _ = ws_action.update(cx, |_, cx| {
                                cx.emit(BatchWorkspaceEvent::RetryProfile);
                            });
                        }),
                    },
                    FacilityBannerActionKind::OpenConfig => BannerAction {
                        id: gpui_kit::ElementId::Name("bw-open-config".into()),
                        label: tr(lang, TextKey::BtnOpenConfig).into(),
                        icon: Some(IconName::SlidersHorizontal),
                        on_click: Rc::new(move |window, cx| {
                            let _ = ws_action.update(cx, |v, cx| {
                                v.active_tab = WorkspaceTab::Config;
                                v.config_panel.update(cx, |c, cx| c.on_opened(window, cx));
                                cx.notify();
                            });
                        }),
                    },
                    FacilityBannerActionKind::SignIn => BannerAction {
                        id: gpui_kit::ElementId::Name("bw-re-signin".into()),
                        label: tr(lang, TextKey::BtnSignInNow).into(),
                        icon: Some(IconName::User),
                        on_click: Rc::new(move |_, cx| {
                            let _ = ws_action.update(cx, |_, cx| {
                                cx.emit(BatchWorkspaceEvent::RequestSignIn);
                            });
                        }),
                    },
                };
                banner = banner.action(action);
            }
            return Some(wrap_banner(banner));
        }

        // 4) Autofill summary strip
        if let Some(summary) = self.autofill_summary.clone() {
            return Some(self.render_autofill_strip(summary, cx).into_any_element());
        }

        if self.workflow_banner_dismissed {
            return pending_banner();
        }

        // 5) Post-run summary banner
        if let Some(outcome) = b.last_outcome() {
            let summary = &outcome.summary;
            let failed_count = summary.failed_count();
            let ok_count = summary.ok_count();
            let skipped_count = summary.skipped_count();
            let ws_dismiss = ws.clone();

            if b.last_dry_run_passed() {
                let msg = match lang {
                    Language::Vi => format!(
                        "Chạy thử đạt ({ok_count} / {} dòng thành công) — sẵn sàng gửi thật.",
                        summary.total
                    ),
                    Language::En => format!(
                        "Dry-run passed ({ok_count} of {} rows succeeded) — ready for live submission.",
                        summary.total
                    ),
                };
                let ws_live = ws.clone();
                return Some(wrap_banner(with_review_action(
                    ErrorBanner::new(ErrorBannerKind::Success, msg)
                        .action(BannerAction {
                            id: gpui_kit::ElementId::Name("bw-switch-to-live".into()),
                            label: tr(lang, TextKey::BtnSwitchToLive).into(),
                            icon: Some(IconName::TriangleAlert),
                            on_click: Rc::new(move |window, cx| {
                                let _ = ws_live.update(cx, |v, cx| {
                                    v.batch.update(cx, |b, cx| b.set_dry_run(false, cx));
                                    v.request_start_run(window, cx);
                                });
                            }),
                        })
                        .on_dismiss("bw-workflow-dismiss", move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        }),
                )));
            }

            if failed_count > 0 {
                let kind = if summary.aborted {
                    ErrorBannerKind::Error
                } else {
                    ErrorBannerKind::Warning
                };
                let msg = match lang {
                    Language::Vi => format!(
                        "Có {failed_count} dòng gặp lỗi ({ok_count} thành công, {skipped_count} bỏ qua). Sửa file dòng lỗi rồi nạp lại để chạy lại."
                    ),
                    Language::En => format!(
                        "{failed_count} row(s) failed ({ok_count} succeeded, {skipped_count} skipped). Edit failed_rows.xlsx and reload it to retry."
                    ),
                };
                return Some(wrap_banner(with_review_action(
                    ErrorBanner::new(kind, msg).on_dismiss("bw-workflow-dismiss", move |_, cx| {
                        let _ = ws_dismiss.update(cx, |v, cx| {
                            v.workflow_banner_dismissed = true;
                            cx.notify();
                        });
                    }),
                )));
            }

            if !outcome.dry_run && !summary.aborted {
                let msg = match lang {
                    Language::Vi => format!(
                        "Đã gửi thật thành công {ok_count} dòng ({skipped_count} dòng đã gửi trước đó được bỏ qua)."
                    ),
                    Language::En => format!(
                        "Live run completed: {ok_count} succeeded ({skipped_count} already-sent skipped)."
                    ),
                };
                return Some(wrap_banner(with_review_action(
                    ErrorBanner::new(ErrorBannerKind::Success, msg).on_dismiss(
                        "bw-workflow-dismiss",
                        move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        },
                    ),
                )));
            }
        }

        // 6) Post-validation banner
        if let Some(val) = b.display_validation() {
            let ws_dismiss = ws.clone();
            if val.invalid_rows > 0 {
                let msg = match lang {
                    Language::Vi => format!(
                        "Kiểm tra phát hiện {} / {} dòng không hợp lệ ({} cảnh báo). Sửa trong file Excel rồi bấm Kiểm tra lại.",
                        val.invalid_rows, val.total_rows, val.warning_count
                    ),
                    Language::En => format!(
                        "Validation found {} of {} invalid row(s) ({} warning(s)). Fix the Excel file and click Re-validate.",
                        val.invalid_rows, val.total_rows, val.warning_count
                    ),
                };
                return Some(wrap_banner(
                    ErrorBanner::new(ErrorBannerKind::Error, msg).on_dismiss(
                        "bw-workflow-dismiss",
                        move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        },
                    ),
                ));
            }

            if val.warning_count > 0 {
                let msg = match lang {
                    Language::Vi => format!(
                        "Dữ liệu hợp lệ nhưng có {} cảnh báo ở {} dòng. Hãy rà soát trong bảng trước khi chạy thử.",
                        val.warning_count, val.rows_with_warnings
                    ),
                    Language::En => format!(
                        "Valid with {} warning(s) across {} row(s). Review them in the table before starting a dry-run.",
                        val.warning_count, val.rows_with_warnings
                    ),
                };
                return Some(wrap_banner(
                    ErrorBanner::new(ErrorBannerKind::Warning, msg).on_dismiss(
                        "bw-workflow-dismiss",
                        move |_, cx| {
                            let _ = ws_dismiss.update(cx, |v, cx| {
                                v.workflow_banner_dismissed = true;
                                cx.notify();
                            });
                        },
                    ),
                ));
            }
        }

        pending_banner()
    }
}
