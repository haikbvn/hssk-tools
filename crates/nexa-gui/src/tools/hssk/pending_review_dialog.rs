use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, UniformListScrollHandle, WeakEntity,
    Window, div, rems, uniform_list,
};
use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;
use nexa_platform::storage::PendingLedgerEntry;
use nexa_tool_hssk::{PendingCheckAbort, PendingResolution, PendingReviewItem, PortalCheckStatus};
use tokio_util::sync::CancellationToken;

use crate::i18n::{TextKey, tr};
use crate::shared::async_bridge::spawn_tokio_once;
use crate::shared::components::StatusBadge;
use crate::shared::theme::{SemanticTone, dialog_width, tone_color};
use crate::shell::root::AppServices;
use crate::tools::hssk::confirm_production::{ConfirmAction, ConfirmProductionPolicy};
use crate::tools::hssk::controllers::{BatchJobController, HsskSessionController};

type Resolution = (PendingLedgerEntry, PendingResolution);
type SignInAction = Rc<dyn Fn(&mut App)>;

fn portal_resolution(item: &PendingReviewItem) -> Option<PendingResolution> {
    match &item.portal_status {
        PortalCheckStatus::FoundUnique {
            patient_id,
            record_id,
            ..
        } => Some(PendingResolution::MarkDone {
            entity_id: Some(patient_id.clone()),
            record_id: record_id.clone(),
        }),
        PortalCheckStatus::NotFoundOnDate { .. } => Some(PendingResolution::AllowRetry),
        _ => None,
    }
}

fn has_portal_resolution(item: &PendingReviewItem) -> bool {
    matches!(
        item.portal_status,
        PortalCheckStatus::FoundUnique { .. } | PortalCheckStatus::NotFoundOnDate { .. }
    )
}

fn parse_optional_record_id(raw: &str) -> Result<Option<String>, ()> {
    let trimmed = raw.trim();
    if trimmed.chars().any(char::is_control) {
        return Err(());
    }
    Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

enum ReviewTask {
    Idle,
    Loading,
    Checking(CancellationToken),
    Applying,
}

enum PendingConfirmation {
    Done {
        item: PendingReviewItem,
        entity_id: Option<String>,
        record_id: Entity<InputState>,
    },
    Retry(PendingReviewItem),
    Bulk(Vec<Resolution>),
}

impl PendingConfirmation {
    fn title(&self) -> TextKey {
        match self {
            Self::Done { .. } => TextKey::PendingConfirmDoneTitle,
            Self::Retry(_) => TextKey::PendingConfirmClearTitle,
            Self::Bulk(_) => TextKey::PendingConfirmBulkTitle,
        }
    }

    fn action_label(&self) -> TextKey {
        match self {
            Self::Done { .. } => TextKey::PendingBtnMarkDone,
            Self::Retry(_) => TextKey::PendingBtnAllowRetry,
            Self::Bulk(_) => TextKey::PendingApplyConfirm,
        }
    }
}

struct PendingVerifyReviewView {
    lang: Language,
    services: AppServices,
    module_id: String,
    delay: f64,
    batch: WeakEntity<BatchJobController>,
    session: Entity<HsskSessionController>,
    on_sign_in: SignInAction,
    items: Vec<PendingReviewItem>,
    task: ReviewTask,
    list_unavailable: bool,
    notice: Option<(SemanticTone, String)>,
    confirm: Option<PendingConfirmation>,
    policy: ConfirmProductionPolicy,
    close_focus: FocusHandle,
    cancel_focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    scroll: UniformListScrollHandle,
}

impl Drop for PendingVerifyReviewView {
    fn drop(&mut self) {
        self.stop_check();
    }
}

pub(super) fn open_pending_review_dialog(
    services: AppServices,
    batch: Entity<BatchJobController>,
    session: Entity<HsskSessionController>,
    on_sign_in: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let lang = services.current_lang();
    let module_id = batch.read(cx).module_id().to_owned();
    let delay = batch.read(cx).delay_secs();
    let view = cx.new(|cx| PendingVerifyReviewView {
        lang,
        services,
        module_id,
        delay,
        batch: batch.downgrade(),
        session,
        on_sign_in: Rc::new(on_sign_in),
        items: Vec::new(),
        task: ReviewTask::Idle,
        list_unavailable: false,
        notice: None,
        confirm: None,
        policy: ConfirmProductionPolicy::default(),
        close_focus: cx.focus_handle().tab_stop(true),
        cancel_focus: cx.focus_handle().tab_stop(true),
        previous_focus: None,
        scroll: UniformListScrollHandle::new(),
    });
    view.update(cx, PendingVerifyReviewView::load);
    let initial_focus = Rc::new(Cell::new(true));

    window.open_dialog(cx, move |dialog, window, cx| {
        let state = view.read(cx);
        let busy = state.busy();
        let confirming = state.confirm.is_some();
        let title = state
            .confirm
            .as_ref()
            .map_or(TextKey::PendingReviewTitle, PendingConfirmation::title);
        if initial_focus.replace(false) {
            let close_focus = state.close_focus.clone();
            close_focus.focus(window, cx);
        }
        let enter = view.clone();
        let cancel = view.clone();
        dialog
            .title(tr(lang, title))
            .width(dialog_width(if confirming { 520.0 } else { 760.0 }, window))
            .centered()
            .keyboard(!busy)
            .overlay_closable(!busy && !confirming)
            .close_button(!busy && !confirming)
            .on_ok(move |_, window, cx| {
                enter.update(cx, |view, cx| {
                    if view.confirm.is_some()
                        && view.policy.on_stray_enter() == ConfirmAction::Cancel
                    {
                        view.cancel_confirmation(window, cx);
                    }
                });
                false
            })
            .on_cancel(move |_, window, cx| {
                cancel.update(cx, |view, cx| {
                    if view.busy() {
                        return false;
                    }
                    if view.confirm.is_some() && view.policy.on_escape() == ConfirmAction::Cancel {
                        view.cancel_confirmation(window, cx);
                        return false;
                    }
                    true
                })
            })
            .child(view.clone())
    });
}

impl PendingVerifyReviewView {
    fn busy(&self) -> bool {
        !matches!(self.task, ReviewTask::Idle)
    }

    fn signed_in(&self, cx: &App) -> bool {
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        self.session
            .read(cx)
            .token()
            .is_some_and(|token| token.is_valid(skew))
    }

    fn notify_count(&self, cx: &mut Context<Self>) {
        let _ = self
            .batch
            .update(cx, |controller, cx| controller.refresh_pending_count(cx));
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.task = ReviewTask::Loading;
        self.notice = None;
        let module_id = self.module_id.clone();
        let service = self
            .services
            .runtime
            .hssk()
            .pending_review_service()
            .clone();
        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move { service.list_pending(&module_id) },
            |view, result, cx| {
                view.task = ReviewTask::Idle;
                view.set_list(result);
                view.notify_count(cx);
                cx.notify();
            },
        );
        cx.notify();
    }

    fn set_list(&mut self, result: Result<Vec<PendingReviewItem>, NexaError>) {
        self.list_unavailable = result.is_err();
        match result {
            Ok(items) => self.items = items,
            Err(_) => {
                self.items.clear();
                self.set_notice(SemanticTone::Danger, TextKey::PendingLoadError);
            }
        }
    }

    fn set_notice(&mut self, tone: SemanticTone, key: TextKey) {
        self.notice = Some((tone, tr(self.lang, key).to_owned()));
    }

    fn check_portal(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.confirm.is_some() || !self.signed_in(cx) || self.items.is_empty() {
            return;
        }
        let cancel = CancellationToken::new();
        self.task = ReviewTask::Checking(cancel.clone());
        self.notice = None;
        let module_id = self.module_id.clone();
        let service = self
            .services
            .runtime
            .hssk()
            .pending_review_service()
            .clone();
        let delay = self.delay;
        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move {
                service
                    .verify_pending_online(&module_id, Some(delay), cancel)
                    .await
            },
            |view, result, cx| {
                view.task = ReviewTask::Idle;
                match result {
                    Ok(report) => {
                        view.items = report.items;
                        if let Some(abort) = report.aborted_reason {
                            let key = match abort {
                                PendingCheckAbort::Cancelled => TextKey::PendingPortalStopped,
                                PendingCheckAbort::AuthExpired => TextKey::PendingPortalAuthExpired,
                                PendingCheckAbort::RateLimited => TextKey::PendingPortalRateLimited,
                            };
                            view.set_notice(SemanticTone::Warning, key);
                        }
                    }
                    Err(error) => {
                        for item in &mut view.items {
                            item.portal_status = PortalCheckStatus::Unchecked;
                        }
                        let key = match error {
                            NexaError::AuthExpired(_) => TextKey::PendingPortalAuthExpired,
                            NexaError::AlreadyRunning => TextKey::PendingLockBusy,
                            _ => TextKey::PendingPortalError,
                        };
                        view.set_notice(SemanticTone::Warning, key);
                    }
                }
                view.notify_count(cx);
                cx.notify();
            },
        );
        cx.notify();
    }

    fn stop_check(&self) {
        if let ReviewTask::Checking(cancel) = &self.task {
            cancel.cancel();
        }
    }

    fn confirm_one(
        &mut self,
        key: &str,
        mark_done: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let Some(item) = self
            .items
            .iter()
            .find(|item| item.entry.dedup_key == key)
            .cloned()
        else {
            return;
        };
        let confirmation = if mark_done {
            let (entity_id, found_id) = match portal_resolution(&item) {
                Some(PendingResolution::MarkDone {
                    entity_id,
                    record_id,
                }) => (entity_id, record_id),
                _ => (None, None),
            };
            let record_id = cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                if let Some(id) = found_id {
                    input.set_value(id, window, cx);
                }
                input
            });
            PendingConfirmation::Done {
                item,
                entity_id,
                record_id,
            }
        } else {
            PendingConfirmation::Retry(item)
        };
        self.open_confirmation(confirmation, window, cx);
    }

    fn confirm_bulk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let entries: Vec<_> = self
            .items
            .iter()
            .filter_map(|item| {
                portal_resolution(item).map(|resolution| (item.entry.clone(), resolution))
            })
            .collect();
        if !entries.is_empty() {
            self.open_confirmation(PendingConfirmation::Bulk(entries), window, cx);
        }
    }

    fn open_confirmation(
        &mut self,
        confirmation: PendingConfirmation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.previous_focus = window.focused(cx);
        self.confirm = Some(confirmation);
        if self.policy.initial_focus == ConfirmAction::Cancel {
            self.cancel_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn cancel_confirmation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = None;
        self.previous_focus
            .take()
            .as_ref()
            .unwrap_or(&self.close_focus)
            .focus(window, cx);
        cx.notify();
    }

    fn apply_confirmation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        let entries = match confirm {
            PendingConfirmation::Done {
                item,
                entity_id,
                record_id,
            } => {
                let value = record_id.read(cx).value();
                let Ok(record_id) = parse_optional_record_id(&value) else {
                    self.previous_focus
                        .take()
                        .as_ref()
                        .unwrap_or(&self.close_focus)
                        .focus(window, cx);
                    self.set_notice(SemanticTone::Danger, TextKey::PendingInvalidRecordId);
                    cx.notify();
                    return;
                };
                vec![(
                    item.entry,
                    PendingResolution::MarkDone {
                        entity_id,
                        record_id,
                    },
                )]
            }
            PendingConfirmation::Retry(item) => vec![(item.entry, PendingResolution::AllowRetry)],
            PendingConfirmation::Bulk(entries) => entries,
        };
        self.task = ReviewTask::Applying;
        self.previous_focus = None;
        self.close_focus.focus(window, cx);
        self.notice = None;
        let module_id = self.module_id.clone();
        let hssk = self.services.runtime.hssk().clone();
        spawn_tokio_once(
            self.services.tokio_rt.clone(),
            cx,
            async move {
                let report = hssk
                    .batch_service()
                    .apply_pending_resolutions(&module_id, &entries);
                let remaining = hssk.pending_review_service().list_pending(&module_id);
                (report, remaining)
            },
            |view, (report, remaining), cx| {
                view.task = ReviewTask::Idle;
                match report {
                    Ok(report) => {
                        let mut message = tr(view.lang, TextKey::PendingApplyReport)
                            .replace("{applied}", &report.applied.to_string())
                            .replace("{stale}", &report.stale.to_string());
                        let tone = if report.failure.is_some() {
                            message.push(' ');
                            message.push_str(tr(view.lang, TextKey::PendingApplyFailed));
                            SemanticTone::Danger
                        } else if report.stale > 0 {
                            SemanticTone::Warning
                        } else {
                            SemanticTone::Success
                        };
                        view.notice = Some((tone, message));
                    }
                    Err(NexaError::AlreadyRunning) => {
                        view.set_notice(SemanticTone::Warning, TextKey::PendingLockBusy)
                    }
                    Err(_) => view.set_notice(SemanticTone::Danger, TextKey::PendingApplyFailed),
                }
                view.set_list(remaining);
                view.notify_count(cx);
                cx.notify();
            },
        );
        cx.notify();
    }

    fn render_row(
        &self,
        item: &PendingReviewItem,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let lang = self.lang;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let mono = cx.theme().mono_font_family.clone();
        let busy = self.busy();
        let key = item.entry.dedup_key.clone();
        let retry_key = key.clone();
        let timestamp = jiff::Timestamp::from_millisecond((item.entry.updated_at * 1_000.0) as i64)
            .ok()
            .map_or_else(
                || "—".to_owned(),
                |ts| {
                    ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                        .strftime("%d/%m/%Y %H:%M")
                        .to_string()
                },
            );
        let metadata = [
            Some(timestamp.as_str()),
            item.entry.last_error_code.as_deref(),
            item.entry.last_run_id.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let (status, tone) = match &item.portal_status {
            PortalCheckStatus::Unchecked => (TextKey::PendingStatusUnchecked, SemanticTone::Muted),
            PortalCheckStatus::FoundUnique { .. } => {
                (TextKey::PendingStatusFound, SemanticTone::Success)
            }
            PortalCheckStatus::NotFoundOnDate {
                patient_id: None, ..
            } => (TextKey::PendingStatusPatientNotFound, SemanticTone::Warning),
            PortalCheckStatus::NotFoundOnDate { .. } => {
                (TextKey::PendingStatusNotFound, SemanticTone::Warning)
            }
            PortalCheckStatus::AmbiguousOrIncomplete { .. } => {
                (TextKey::PendingStatusAmbiguous, SemanticTone::Warning)
            }
            PortalCheckStatus::Error { .. } => (TextKey::PendingStatusError, SemanticTone::Danger),
        };
        let record = match &item.portal_status {
            PortalCheckStatus::FoundUnique {
                record_id: Some(id),
                ..
            } => Some(format!("{} {id}", tr(lang, TextKey::ColRecordId))),
            _ => None,
        };
        h_flex()
            .id(key.clone())
            .w_full()
            .h(rems(4.75))
            .px_3()
            .gap_3()
            .border_b_1()
            .border_color(border)
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_family(mono)
                            .truncate()
                            .child(review_target(item)),
                    )
                    .child(div().text_xs().text_color(muted).truncate().child(metadata))
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .child(StatusBadge::new(tr(lang, status), tone))
                            .when_some(record, |row, record| {
                                row.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(record),
                                )
                            }),
                    ),
            )
            .child(
                v_flex()
                    .items_end()
                    .flex_shrink_0()
                    .gap_1()
                    .child(
                        Button::new("pending-row-done")
                            .small()
                            .ghost()
                            .disabled(busy)
                            .label(format!("{}…", tr(lang, TextKey::PendingBtnMarkDone)))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.confirm_one(&key, true, window, cx)
                            })),
                    )
                    .child(
                        Button::new("pending-row-retry")
                            .small()
                            .ghost()
                            .disabled(busy)
                            .label(format!("{}…", tr(lang, TextKey::PendingBtnAllowRetry)))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.confirm_one(&retry_key, false, window, cx)
                            })),
                    ),
            )
    }

    fn render_confirmation(
        &self,
        confirm: &PendingConfirmation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lang = self.lang;
        let muted = cx.theme().muted_foreground;
        let detail = match confirm {
            PendingConfirmation::Done { item, .. } => format!(
                "{}\n{}",
                review_target(item),
                tr(lang, TextKey::PendingConfirmDoneBody)
            ),
            PendingConfirmation::Retry(item) => format!(
                "{}\n{}\n{}",
                review_target(item),
                tr(lang, TextKey::PendingConfirmClearBody),
                tr(lang, TextKey::PendingReviewRetryCaution)
            ),
            PendingConfirmation::Bulk(entries) => {
                let done = entries
                    .iter()
                    .filter(|(_, action)| matches!(action, PendingResolution::MarkDone { .. }))
                    .count();
                let retry = entries.len() - done;
                let summary = tr(lang, TextKey::PendingConfirmBulkBody)
                    .replace("{done}", &done.to_string())
                    .replace("{retry}", &retry.to_string());
                format!(
                    "{summary}\n{}",
                    tr(lang, TextKey::PendingReviewRetryCaution)
                )
            }
        };
        v_flex()
            .gap_4()
            .child(div().text_sm().whitespace_normal().child(detail))
            .when_some(
                match confirm {
                    PendingConfirmation::Done { record_id, .. } => Some(record_id),
                    _ => None,
                },
                |body, record_id| {
                    body.child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .child(tr(lang, TextKey::PendingRecordIdLabel)),
                            )
                            .child(Input::new(record_id))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(tr(lang, TextKey::PendingRecordIdOptionalNote)),
                            ),
                    )
                },
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("pending-confirm-cancel")
                            .secondary()
                            .track_focus(&self.cancel_focus)
                            .label(tr(lang, TextKey::BtnCancel))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.cancel_confirmation(window, cx)
                            })),
                    )
                    .child(
                        Button::new("pending-confirm-apply")
                            .when(matches!(confirm, PendingConfirmation::Done { .. }), |btn| {
                                btn.primary()
                            })
                            .when(
                                !matches!(confirm, PendingConfirmation::Done { .. }),
                                |btn| btn.danger(),
                            )
                            .label(tr(lang, confirm.action_label()))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.apply_confirmation(window, cx)
                            })),
                    ),
            )
            .into_any_element()
    }
}

fn review_target(item: &PendingReviewItem) -> String {
    let identifier = if item.identifier.is_empty() {
        &item.entry.dedup_key
    } else {
        &item.identifier
    };
    let date = if item.exam_date_raw.trim().is_empty() {
        "—"
    } else {
        &item.exam_date_raw
    };
    format!("{identifier} · {date}").replace(char::is_control, "�")
}

impl Render for PendingVerifyReviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(confirm) = &self.confirm {
            return self.render_confirmation(confirm, cx);
        }
        let lang = self.lang;
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let busy = self.busy();
        let checking = matches!(self.task, ReviewTask::Checking(_));
        let signed_in = self.signed_in(cx);
        let len = self.items.len();
        let eligible = self
            .items
            .iter()
            .filter(|item| has_portal_resolution(item))
            .count();
        let summary = tr(lang, TextKey::PendingReviewSummary)
            .replace("{count}", &len.to_string())
            .replace("{module}", &self.module_id);
        let current_progress = match self.task {
            ReviewTask::Idle => None,
            ReviewTask::Loading => Some(TextKey::PendingLoading),
            ReviewTask::Checking(_) => Some(TextKey::PendingPortalChecking),
            ReviewTask::Applying => Some(TextKey::PendingApplyBusy),
        };
        let entity = cx.entity();
        let list = uniform_list("pending-review-list", len, move |range, _, cx| {
            entity.update(cx, |view, cx| {
                range
                    .filter_map(|index| view.items.get(index).map(|item| view.render_row(item, cx)))
                    .collect()
            })
        })
        .track_scroll(&self.scroll)
        .w_full()
        .h(rems(20.0))
        .max_h(window.viewport_size().height * 0.43);
        let notice = self
            .notice
            .as_ref()
            .map(|(tone, text)| (tone_color(cx.theme(), *tone), text.clone()));

        v_flex()
            .gap_3()
            .child(div().text_sm().child(summary))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(tr(lang, TextKey::PendingReviewAdvisory)),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .when(checking, |row| {
                        row.child(
                            Button::new("pending-stop-check")
                                .small()
                                .outline()
                                .label(tr(lang, TextKey::BtnStop))
                                .on_click(cx.listener(|view, _, _, _| view.stop_check())),
                        )
                    })
                    .when(!checking, |row| {
                        row.child(
                            Button::new("pending-check")
                                .small()
                                .outline()
                                .label(tr(lang, TextKey::BtnCheckPortalReadOnly))
                                .disabled(busy || !signed_in || len == 0)
                                .on_click(cx.listener(|view, _, _, cx| view.check_portal(cx))),
                        )
                    })
                    .when(!signed_in, |row| {
                        row.child(
                            Button::new("pending-sign-in")
                                .small()
                                .ghost()
                                .label(tr(lang, TextKey::BtnSignInNow))
                                .disabled(busy)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    let sign_in = view.on_sign_in.clone();
                                    window.close_dialog(cx);
                                    sign_in(cx);
                                })),
                        )
                    })
                    .when(eligible > 0, |row| {
                        row.child(
                            Button::new("pending-bulk")
                                .small()
                                .outline()
                                .label(
                                    tr(lang, TextKey::BtnApplyConfirmed)
                                        .replace("{count}", &eligible.to_string()),
                                )
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|view, _, window, cx| {
                                        view.confirm_bulk(window, cx)
                                    }),
                                ),
                        )
                    }),
            )
            .when_some(current_progress, |body, key| {
                body.child(div().text_xs().text_color(muted).child(tr(lang, key)))
            })
            .when(!signed_in && !busy, |body| {
                body.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(tr(lang, TextKey::PendingPortalOffline)),
                )
            })
            .when_some(notice, |body, (color, text)| {
                body.child(div().text_sm().text_color(color).child(text))
            })
            .when(len > 0, |body| {
                body.child(
                    div()
                        .id("pending-review-scroll")
                        .border_t_1()
                        .border_color(border)
                        .child(list)
                        .vertical_scrollbar(&self.scroll),
                )
            })
            .when(len == 0 && !busy && !self.list_unavailable, |body| {
                body.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .py_4()
                        .child(tr(lang, TextKey::PendingEmpty)),
                )
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .when(self.list_unavailable, |row| {
                        row.child(
                            Button::new("pending-reload")
                                .secondary()
                                .label(tr(lang, TextKey::PendingReloadList))
                                .disabled(busy)
                                .on_click(cx.listener(|view, _, _, cx| view.load(cx))),
                        )
                    })
                    .child(
                        Button::new("pending-close")
                            .secondary()
                            .track_focus(&self.close_focus)
                            .label(tr(lang, TextKey::BtnClose))
                            .disabled(busy)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn review_item(status: PortalCheckStatus) -> PendingReviewItem {
        let mut item = PendingReviewItem::from(PendingLedgerEntry {
            namespace: "hssk:health-checkup".into(),
            dedup_key: "test|".into(),
            entity_id: None,
            record_id: None,
            updated_at: 1.0,
            last_run_id: None,
            last_error_code: None,
        });
        item.portal_status = status;
        item
    }

    #[test]
    fn bulk_confirmation_maps_only_definitive_portal_verdicts() {
        let found = review_item(PortalCheckStatus::FoundUnique {
            patient_id: "test-patient".into(),
            record_id: Some("test-record".into()),
            exam_date_ymd: "2026-12-07".into(),
        });
        assert!(has_portal_resolution(&found));
        assert!(matches!(
            portal_resolution(&found),
            Some(PendingResolution::MarkDone { entity_id: Some(entity), record_id: Some(record) })
                if entity == "test-patient" && record == "test-record"
        ));
        let absent = review_item(PortalCheckStatus::NotFoundOnDate {
            patient_id: Some("test-patient".into()),
            exam_date_ymd: None,
            total_records_checked: 0,
        });
        assert!(has_portal_resolution(&absent));
        assert!(matches!(
            portal_resolution(&absent),
            Some(PendingResolution::AllowRetry)
        ));
        for status in [
            PortalCheckStatus::Unchecked,
            PortalCheckStatus::AmbiguousOrIncomplete { reason: "test" },
            PortalCheckStatus::Error { message: "test" },
        ] {
            let item = review_item(status);
            assert!(!has_portal_resolution(&item));
            assert!(portal_resolution(&item).is_none());
        }
    }

    #[test]
    fn confirmation_policy_defaults_to_cancel() {
        let policy = ConfirmProductionPolicy::default();
        assert_eq!(policy.initial_focus, ConfirmAction::Cancel);
        assert_eq!(policy.on_stray_enter(), ConfirmAction::Cancel);
        assert_eq!(policy.on_escape(), ConfirmAction::Cancel);
    }

    #[test]
    fn parse_optional_record_id_trims_and_rejects_control_characters() {
        assert_eq!(parse_optional_record_id(""), Ok(None));
        assert_eq!(parse_optional_record_id("   "), Ok(None));
        assert_eq!(
            parse_optional_record_id("  REC-123  "),
            Ok(Some("REC-123".to_owned()))
        );
        assert!(parse_optional_record_id("REC\n123").is_err());
        assert!(parse_optional_record_id("REC\x1b123").is_err());
        assert!(parse_optional_record_id("\x07").is_err());
    }
}
