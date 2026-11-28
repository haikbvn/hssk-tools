use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Window, div, px,
};
use hssk_app::ModuleRegistry;
use hssk_platform::events::Language;

use crate::app::theme::SemanticTone;
use crate::components::{EmptyState, ErrorBanner, ErrorBannerKind, StatusBadge};
use crate::controllers::{HistoryController, HistoryEvent};
use crate::i18n::{TextKey, tr};

type ChipClickHandler = Box<dyn Fn(&mut HistoryView, &mut Context<HistoryView>) + 'static>;

/// Filterable SQLite Run History browser (*Lịch sử chạy*) backed by [`HistoryController`].
pub struct HistoryView {
    lang: Language,
    registry: ModuleRegistry,
    controller: Entity<HistoryController>,
    open_error: Option<String>,
    _subs: Vec<Subscription>,
}

impl HistoryView {
    pub fn new(
        lang: Language,
        registry: ModuleRegistry,
        controller: Entity<HistoryController>,
        cx: &mut Context<Self>,
    ) -> Self {
        let obs = cx.observe(&controller, |_, _, cx| cx.notify());
        let sub = cx.subscribe(&controller, |this, _, ev: &HistoryEvent, cx| match ev {
            HistoryEvent::Refreshed => {
                this.open_error = None;
                cx.notify();
            }
            HistoryEvent::Failed(msg) => {
                this.open_error = Some(msg.clone());
                cx.notify();
            }
        });

        controller.update(cx, |ctrl, cx| ctrl.refresh(cx));

        Self {
            lang,
            registry,
            controller,
            open_error: None,
            _subs: vec![obs, sub],
        }
    }

    pub fn set_language(&mut self, lang: Language, cx: &mut Context<Self>) {
        if self.lang != lang {
            self.lang = lang;
            cx.notify();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.open_error = None;
        self.controller.update(cx, |ctrl, cx| ctrl.refresh(cx));
    }

    fn module_display(&self, module_id: &str) -> String {
        self.registry
            .get(module_id)
            .map(|m| m.display_name(self.lang).to_string())
            .unwrap_or_else(|| module_id.to_string())
    }

    fn mode_label(&self, kind: &str) -> &'static str {
        match kind.to_ascii_lowercase().as_str() {
            "create" => tr(self.lang, TextKey::HistoryFilterCreate),
            "update" => tr(self.lang, TextKey::HistoryFilterUpdate),
            "delete" => tr(self.lang, TextKey::HistoryFilterDelete),
            _ => tr(self.lang, TextKey::HistoryFilterAll),
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;

        let ctrl = self.controller.read(cx);
        let filter = ctrl.filter().clone();
        let entries = ctrl.entries().to_vec();
        let loading = ctrl.is_loading();
        let banner_error = self
            .open_error
            .clone()
            .or_else(|| ctrl.last_error().map(ToOwned::to_owned));

        let modules = self.registry.list();

        let chip = |id: String, label: String, active: bool, on_click: ChipClickHandler| {
            Button::new(gpui_kit::ElementId::Name(id.into()))
                .compact()
                .small()
                .when(active, |b| b.primary())
                .when(!active, |b| b.secondary())
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| on_click(this, cx)))
        };

        let mut filter_row = h_flex().flex_wrap().items_center().gap(px(6.0));

        // Module filter chips
        filter_row = filter_row.child(chip(
            "hist-mod-all".to_string(),
            tr(lang, TextKey::HistoryFilterAll).to_string(),
            filter.module_id.is_none(),
            Box::new(|this, cx| {
                this.controller
                    .update(cx, |c, cx| c.set_module_filter(None, cx));
            }),
        ));
        for m in &modules {
            let mid = m.id().to_string();
            let active = filter.module_id.as_deref() == Some(m.id());
            let label = m.display_name(lang).to_string();
            filter_row = filter_row.child(chip(
                format!("hist-mod-{}", m.id()),
                label,
                active,
                Box::new(move |this, cx| {
                    let target = mid.clone();
                    this.controller
                        .update(cx, |c, cx| c.set_module_filter(Some(target), cx));
                }),
            ));
        }

        filter_row = filter_row.child(div().w(px(1.0)).h(px(18.0)).bg(theme.border));

        // Kind filter chips
        for (id_suffix, kind_opt, key) in [
            ("all", None, TextKey::HistoryFilterAll),
            ("create", Some("create"), TextKey::HistoryFilterCreate),
            ("update", Some("update"), TextKey::HistoryFilterUpdate),
            ("delete", Some("delete"), TextKey::HistoryFilterDelete),
        ] {
            let active = filter.kind.as_deref() == kind_opt;
            let kind_owned = kind_opt.map(ToOwned::to_owned);
            filter_row = filter_row.child(chip(
                format!("hist-kind-{id_suffix}"),
                tr(lang, key).to_string(),
                active,
                Box::new(move |this, cx| {
                    let val = kind_owned.clone();
                    this.controller
                        .update(cx, |c, cx| c.set_kind_filter(val, cx));
                }),
            ));
        }

        filter_row = filter_row.child(div().w(px(1.0)).h(px(18.0)).bg(theme.border));

        // Dry-run / Live filter chips
        for (id_suffix, dry_opt, key) in [
            ("all", None, TextKey::HistoryFilterAll),
            ("dry", Some(true), TextKey::HistoryFilterDryRun),
            ("live", Some(false), TextKey::HistoryFilterLive),
        ] {
            let active = filter.dry_run == dry_opt;
            filter_row = filter_row.child(chip(
                format!("hist-dry-{id_suffix}"),
                tr(lang, key).to_string(),
                active,
                Box::new(move |this, cx| {
                    this.controller
                        .update(cx, |c, cx| c.set_dry_run_filter(dry_opt, cx));
                }),
            ));
        }

        let body = if entries.is_empty() {
            EmptyState::new(IconName::BookOpen, tr(lang, TextKey::HistoryEmptyTitle))
                .description(tr(lang, TextKey::HistoryEmptyDesc))
                .action(
                    Button::new("hist-empty-refresh")
                        .secondary()
                        .compact()
                        .icon(IconName::RefreshCw)
                        .label(tr(lang, TextKey::HistoryRefresh))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.refresh(cx);
                        })),
                )
                .into_any_element()
        } else {
            v_flex()
                .flex_1()
                .min_h_0()
                .rounded(px(10.0))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .overflow_hidden()
                .child(
                    h_flex()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(14.0))
                        .py(px(9.0))
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.muted.alpha(0.45))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(div().w(px(175.0)).child(tr(lang, TextKey::HistoryColTime)))
                        .child(div().w(px(155.0)).child(tr(lang, TextKey::HistoryColModule)))
                        .child(div().w(px(155.0)).child(tr(lang, TextKey::HistoryColMode)))
                        .child(div().w(px(170.0)).child(tr(lang, TextKey::HistoryColCounts)))
                        .child(div().flex_1().child(tr(lang, TextKey::HistoryColActions))),
                )
                .child(
                    div()
                        .id("history-rows-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .child(v_flex().children(entries.into_iter().enumerate().map(
                            |(idx, entry)| {
                                let rec = entry.record;
                                let art = entry.artifacts;
                                let module_label = self.module_display(&rec.module_id);
                                let mode_label = self.mode_label(&rec.kind);
                                let dry_badge = if rec.dry_run {
                                    StatusBadge::new(
                                        tr(lang, TextKey::HistoryFilterDryRun),
                                        SemanticTone::Info,
                                    )
                                    .dot()
                                } else {
                                    StatusBadge::new(
                                        tr(lang, TextKey::HistoryFilterLive),
                                        SemanticTone::Danger,
                                    )
                                    .dot()
                                };
                                let counts_text = format!(
                                    "{} / {} / {}  ({})",
                                    rec.ok_count, rec.failed_count, rec.skipped_count, rec.total_rows
                                );

                                let results_path = art.results_xlsx;
                                let failed_path = art.failed_rows_xlsx;
                                let folder_path = art.run_dir;

                                h_flex()
                                    .id(("hist-row", idx))
                                    .items_center()
                                    .gap(px(12.0))
                                    .px(px(14.0))
                                    .py(px(10.0))
                                    .border_b_1()
                                    .border_color(theme.border.alpha(0.6))
                                    .when(idx % 2 == 1, |this| this.bg(theme.background.alpha(0.45)))
                                    .child(
                                        v_flex()
                                            .w(px(175.0))
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.foreground)
                                                    .truncate()
                                                    .child(rec.started_at),
                                            )
                                            .when(rec.aborted, |this| {
                                                this.child(
                                                    StatusBadge::new(
                                                        tr(lang, TextKey::HistoryBadgeAborted),
                                                        SemanticTone::Warning,
                                                    )
                                                    .icon(IconName::TriangleAlert),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w(px(155.0))
                                            .text_xs()
                                            .text_color(theme.foreground)
                                            .truncate()
                                            .child(module_label),
                                    )
                                    .child(
                                        h_flex()
                                            .w(px(155.0))
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.foreground)
                                                    .child(mode_label),
                                            )
                                            .child(dry_badge),
                                    )
                                    .child(
                                        div()
                                            .w(px(170.0))
                                            .text_xs()
                                            .text_color(if rec.failed_count > 0 {
                                                theme.danger
                                            } else {
                                                theme.foreground
                                            })
                                            .child(counts_text),
                                    )
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(6.0))
                                            .when_some(results_path, |this, path| {
                                                this.child(
                                                    Button::new(("hist-open-res", idx))
                                                        .secondary()
                                                        .compact()
                                                        .small()
                                                        .icon(IconName::FileSpreadsheet)
                                                        .label(tr(lang, TextKey::HistoryOpenResults))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Err(err) =
                                                                    HistoryController::open_artifact(
                                                                        &path,
                                                                    )
                                                                {
                                                                    this.open_error = Some(err);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        )),
                                                )
                                            })
                                            .when_some(failed_path, |this, path| {
                                                this.child(
                                                    Button::new(("hist-open-fail", idx))
                                                        .secondary()
                                                        .compact()
                                                        .small()
                                                        .icon(IconName::TriangleAlert)
                                                        .label(tr(
                                                            lang,
                                                            TextKey::HistoryOpenFailedRows,
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Err(err) =
                                                                    HistoryController::open_artifact(
                                                                        &path,
                                                                    )
                                                                {
                                                                    this.open_error = Some(err);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        )),
                                                )
                                            })
                                            .child(
                                                Button::new(("hist-open-dir", idx))
                                                    .ghost()
                                                    .compact()
                                                    .small()
                                                    .icon(IconName::FolderOpen)
                                                    .label(tr(lang, TextKey::HistoryOpenFolder))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if let Err(err) =
                                                                HistoryController::open_artifact(
                                                                    &folder_path,
                                                                )
                                                            {
                                                                this.open_error = Some(err);
                                                                cx.notify();
                                                            }
                                                        },
                                                    )),
                                            ),
                                    )
                            },
                        ))),
                )
                .into_any_element()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(tr(lang, TextKey::HistoryTitle)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(tr(lang, TextKey::HistorySubtitle)),
                            ),
                    )
                    .child(
                        Button::new("hist-refresh")
                            .secondary()
                            .compact()
                            .loading(loading)
                            .icon(IconName::RefreshCw)
                            .label(tr(lang, TextKey::HistoryRefresh))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                            })),
                    ),
            )
            .child(filter_row)
            .when_some(banner_error, |this, err| {
                this.child(ErrorBanner::new(ErrorBannerKind::Error, err).on_dismiss(
                    "hist-err-dismiss",
                    {
                        let view = cx.entity().downgrade();
                        move |_, cx| {
                            let _ = view.update(cx, |v, cx| {
                                v.open_error = None;
                                cx.notify();
                            });
                        }
                    },
                ))
            })
            .child(body)
    }
}
