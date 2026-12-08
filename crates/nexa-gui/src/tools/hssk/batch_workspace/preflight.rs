use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Context, Window};
use nexa_platform::events::{Language, RowStatus};
use nexa_tool_hssk::{
    BatchMode, ExecutionMode, ProfileData, RunOutcome, ValidationReport, has_resolved_facility_id,
};
use zeroize::Zeroizing;

use super::{
    BatchWorkspaceEvent, BatchWorkspaceView, FacilityBannerActionKind, StartBlockReason,
    WorkspaceTab, format_validation_status,
};
use crate::i18n::{TextKey, format_mapping_error, tr};
use crate::shared::async_bridge::spawn_tokio_once_in;
use crate::shared::components::ErrorBannerKind;
use crate::shared::theme::SemanticTone;
use crate::tools::hssk::confirm_production::{LiveConfirmContext, open_confirm_production_dialog};
use crate::tools::hssk::controllers::batch_job::effective_row_count;
use crate::tools::hssk::pending_review_dialog::open_pending_review_dialog;
use crate::tools::hssk::results_panel::{CounterBadge, ValidationProblem};

pub fn facility_banner_actions(dry_run: bool) -> [FacilityBannerActionKind; 2] {
    if dry_run {
        [
            FacilityBannerActionKind::RetryProfile,
            FacilityBannerActionKind::OpenConfig,
        ]
    } else {
        [
            FacilityBannerActionKind::RetryProfile,
            FacilityBannerActionKind::SignIn,
        ]
    }
}

pub fn has_account_facility_id(profile: Option<&ProfileData>) -> bool {
    profile
        .and_then(|p| p.healthfacilities_id.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty())
}

pub fn has_facility_id_for_run(
    dry_run: bool,
    profile: Option<&ProfileData>,
    mapping_default_facility: Option<&str>,
) -> bool {
    if dry_run {
        has_resolved_facility_id(profile, mapping_default_facility)
    } else {
        has_account_facility_id(profile)
    }
}

pub fn evaluate_start_readiness(
    busy: bool,
    has_valid_token: bool,
    has_file: bool,
    mode: BatchMode,
    has_facility_id: bool,
    limit_valid: bool,
) -> StartBlockReason {
    if busy {
        return StartBlockReason::Busy;
    }
    if !has_valid_token && !has_file {
        return StartBlockReason::NeedBoth;
    }
    if !has_valid_token {
        return StartBlockReason::NeedLogin;
    }
    if !has_file {
        return StartBlockReason::NeedFile;
    }
    if mode == BatchMode::Create && !has_facility_id {
        return StartBlockReason::NeedFacility;
    }
    if !limit_valid {
        return StartBlockReason::InvalidLimit;
    }
    StartBlockReason::Ready
}

/// Parse the Advanced Options row-limit field.
///
/// Empty input means `0` (all rows). Otherwise only ASCII digits parsing to `<= 1_000_000`
/// are accepted; malformed text or overflow returns `Err(())` so it never degrades to `0`.
pub(crate) fn parse_limit_input(raw: &str) -> Result<u32, ()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    if !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    let val = trimmed.parse::<u32>().map_err(|_| ())?;
    if val <= 1_000_000 { Ok(val) } else { Err(()) }
}

impl BatchWorkspaceView {
    pub(super) fn run_autofill(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.batch.read(cx).is_validating() || !self.has_file(cx) {
            return;
        }
        self.notice = None;
        self.autofill_summary = None;
        self.batch.update(cx, |b, cx| b.run_autofill(None, cx));
    }

    pub(super) fn run_autofill_online(&mut self, cx: &mut Context<Self>) {
        if self.is_busy(cx) || self.batch.read(cx).is_validating() || !self.has_file(cx) {
            return;
        }
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        let (token, profile) = {
            let sess = self.session.read(cx);
            let Some(token_data) = sess.token().filter(|t| t.is_valid(skew)) else {
                return;
            };
            (
                Zeroizing::new(token_data.token.clone()),
                sess.profile().cloned(),
            )
        };
        let delay = self.parsed_delay(cx);
        self.notice = None;
        self.batch.update(cx, |b, cx| {
            b.set_delay_secs(delay, cx);
            b.run_autofill_online(token, profile, None, cx);
        });
    }

    pub(super) fn handle_validation_finished(
        &mut self,
        report: &ValidationReport,
        preserve_view_state: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang;
        let mut problems = Vec::new();
        for w in &report.header_warnings {
            problems.push(ValidationProblem {
                row_index: 1,
                identifier: String::new(),
                errors: vec![],
                warnings: vec![w.clone()],
            });
        }
        for row in &report.rows {
            if !row.ok() || !row.warnings.is_empty() {
                problems.push(ValidationProblem {
                    row_index: row.row_index,
                    identifier: row.identifier().unwrap_or_default(),
                    errors: row.errors.clone(),
                    warnings: row.warnings.clone(),
                });
            }
        }
        let is_clean = report.invalid_rows == 0
            && report.warning_count == 0
            && report.header_warnings.is_empty();
        let timestamp = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
        let status_text = format_validation_status(lang, report.total_rows, is_clean, &timestamp);
        let counters = vec![
            CounterBadge {
                label_key: TextKey::CounterValid,
                count: report.valid_rows,
                tone: SemanticTone::Success,
            },
            CounterBadge {
                label_key: TextKey::CounterWarns,
                count: report.warning_count,
                tone: SemanticTone::Warning,
            },
            CounterBadge {
                label_key: TextKey::CounterInvalid,
                count: report.invalid_rows,
                tone: SemanticTone::Danger,
            },
        ];
        self.results_panel.update(cx, |p, cx| {
            p.replace_validation_results(
                problems,
                report.total_rows,
                is_clean,
                status_text,
                counters,
                preserve_view_state,
                window,
                cx,
            );
        });
        cx.notify();
    }

    pub fn request_start_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_start_run_with_pending_count(None, window, cx);
    }

    fn request_start_run_with_pending_count(
        &mut self,
        pending_count: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.active_tab, WorkspaceTab::Mode(_))
            || self.retry_count_loading
            || window.has_active_dialog(cx)
        {
            return;
        }
        let readiness = self.actual_start_readiness(cx);
        if readiness == StartBlockReason::InvalidLimit {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartInvalidLimit),
                cx,
            );
            return;
        }
        if readiness != StartBlockReason::Ready {
            return;
        }
        let Ok(limit) = self.parsed_limit(cx) else {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartInvalidLimit),
                cx,
            );
            return;
        };
        self.notice = None;
        let b = self.batch.read(cx);
        let dry_run = b.dry_run();
        let mode = b.batch_mode();
        let last_validation = b.last_validation();
        let validation_ran = last_validation.is_some();
        let invalid_rows = last_validation.map_or(0, |v| v.invalid_rows);
        let limit = limit as usize;
        let file_name = b
            .input_path()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_string)
            .unwrap_or_default();
        let total_rows = last_validation
            .map(|v| v.total_rows)
            .or_else(|| b.last_outcome().map(|o| o.summary.total));
        let rows_to_process = total_rows.map(|total| effective_row_count(total, limit));
        let dry_run_passed = b.last_dry_run_passed();
        let retry_pending = mode == BatchMode::Create && b.retry_pending();
        if !dry_run && retry_pending && pending_count.is_none() {
            let module_id = b.module_id().to_owned();
            let input = b.input_path().cloned();
            let service = self.services.runtime.hssk().batch_service().clone();
            let count_module = module_id.clone();
            self.retry_count_loading = true;
            spawn_tokio_once_in(
                self.services.tokio_rt.clone(),
                window,
                cx,
                async move { service.pending_ledger_count(&count_module) },
                move |view, result, window, cx| {
                    view.retry_count_loading = false;
                    let batch = view.batch.read(cx);
                    let still_current = batch.module_id() == module_id
                        && batch.input_path() == input.as_ref()
                        && batch.batch_mode() == BatchMode::Create
                        && !batch.dry_run()
                        && batch.retry_pending();
                    if still_current {
                        match result {
                            Ok(count) => {
                                view.request_start_run_with_pending_count(Some(count), window, cx)
                            }
                            Err(_) => view.set_notice(
                                ErrorBannerKind::Error,
                                tr(view.lang, TextKey::PendingLoadError),
                                cx,
                            ),
                        }
                    }
                    cx.notify();
                },
            );
            cx.notify();
            return;
        }
        let facility_label = self
            .session
            .read(cx)
            .profile()
            .map(|p| p.identity_label())
            .or_else(|| {
                self.mapping_default_facility
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|id| format!("CSYT {id}"))
            });

        if !dry_run {
            let ctx = LiveConfirmContext {
                file_name,
                rows_to_process,
                total_rows,
                facility_label,
                validated: validation_ran,
                invalid_rows,
                dry_run_passed,
                retry_pending,
                pending_count: pending_count.unwrap_or_default(),
            };
            let ws = cx.entity().downgrade();
            open_confirm_production_dialog(
                self.lang,
                mode,
                ctx,
                move |exec_mode, _window, cx| {
                    let _ = ws.update(cx, |view, cx| {
                        view.launch_batch_run(exec_mode, cx);
                    });
                },
                window,
                cx,
            );
        } else {
            self.launch_batch_run(ExecutionMode::DryRun, cx);
        }
    }

    pub(super) fn review_pending(&self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.batch.read(cx);
        if batch.batch_mode() != BatchMode::Create || batch.is_busy() {
            return;
        }
        let workspace = cx.entity().downgrade();
        open_pending_review_dialog(
            self.services.clone(),
            self.batch.clone(),
            self.session.clone(),
            move |cx| {
                let _ = workspace.update(cx, |_, cx| cx.emit(BatchWorkspaceEvent::RequestSignIn));
            },
            window,
            cx,
        );
    }

    fn launch_batch_run(&mut self, execution_mode: ExecutionMode, cx: &mut Context<Self>) {
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        let sess = self.session.read(cx);
        let Some(token_data) = sess.token().filter(|t| t.is_valid(skew)) else {
            return;
        };
        let token_str = Some(Zeroizing::new(token_data.token.clone()));
        let token_exp = token_data.exp;
        let profile = sess.profile().cloned();

        let (module, mode) = {
            let b = self.batch.read(cx);
            (b.active_module(), b.batch_mode())
        };
        if mode == BatchMode::Create
            && !execution_mode.is_dry_run()
            && !has_account_facility_id(profile.as_ref())
        {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartNeedAccountFacility),
                cx,
            );
            return;
        }
        if matches!(mode, BatchMode::Update | BatchMode::Delete) {
            match self
                .services
                .runtime
                .hssk()
                .mapping_service()
                .load_for_mode(module.as_ref(), mode, None)
            {
                Ok(mapping)
                    if !mapping
                        .columns
                        .values()
                        .any(|spec| spec.target == "medicalRecordId" && spec.required) =>
                {
                    let key = if mode == BatchMode::Update {
                        TextKey::MsgUpdateNeedsRecordId
                    } else {
                        TextKey::MsgDeleteNeedsRecordId
                    };
                    self.set_notice(ErrorBannerKind::Error, tr(self.lang, key), cx);
                    return;
                }
                Ok(_) => {}
                Err(err) => {
                    self.set_notice(
                        ErrorBannerKind::Error,
                        format!(
                            "{}: {}",
                            tr(self.lang, TextKey::DlgMappingError),
                            format_mapping_error(self.lang, &err)
                        ),
                        cx,
                    );
                    return;
                }
            }
        }

        let Ok(limit) = self.parsed_limit(cx) else {
            self.set_notice(
                ErrorBannerKind::Error,
                tr(self.lang, TextKey::TipStartInvalidLimit),
                cx,
            );
            return;
        };
        let delay = self.parsed_delay(cx);
        let limit = limit as usize;
        self.batch.update(cx, |b, cx| {
            b.set_delay_secs(delay, cx);
            b.set_limit(limit, cx);
        });
        self.persist_run_controls(cx);

        self.results_panel.update(cx, |p, cx| p.reset(false, cx));
        self.batch.update(cx, |b, cx| {
            b.start_batch(execution_mode, token_str, token_exp, profile, cx);
        });
    }

    pub(super) fn handle_run_finished(&mut self, outcome: &RunOutcome, cx: &mut Context<Self>) {
        let lang = self.lang;
        let summary = &outcome.summary;
        let processed = outcome.results.len();
        let skipped = summary.count(RowStatus::SkippedAlready);
        let failed_count = summary.failed_count();
        let mut lines = Vec::new();
        let status_line: String;

        if summary.aborted {
            if summary.count(RowStatus::AuthExpired) > 0 {
                lines.push(tr(lang, TextKey::MsgTokenExpiredAbort).to_string());
                status_line = tr(lang, TextKey::LblAbortedToken).to_string();
            } else if summary.count(RowStatus::RateLimited) > 0 {
                lines.push(tr(lang, TextKey::MsgRateLimitedAbort).to_string());
                status_line = tr(lang, TextKey::LblAbortedServer).to_string();
            } else {
                lines.push(tr(lang, TextKey::MsgRunCancelled).to_string());
                status_line = tr(lang, TextKey::LblCancelled).to_string();
            }
            lines.push(match lang {
                Language::Vi => format!(
                    "Đã xử lý {processed}/{} hàng trước khi dừng.",
                    summary.total
                ),
                Language::En => format!(
                    "Processed {processed} of {} rows before stopping.",
                    summary.total
                ),
            });
        } else {
            lines.push(match lang {
                Language::Vi => format!("Hoàn thành — đã xử lý {processed} hàng."),
                Language::En => format!("Done — {processed} rows processed."),
            });
            status_line = match lang {
                Language::Vi => format!("Hoàn thành ({processed} hàng)."),
                Language::En => format!("Finished ({processed} rows)."),
            };
        }

        if skipped > 0 {
            lines.push(match lang {
                Language::Vi => format!(
                    "{skipped} hàng đã gửi trước đó đã được bỏ qua — có thể chạy lại an toàn."
                ),
                Language::En => {
                    format!("{skipped} already-sent row(s) were skipped — safe to re-run.")
                }
            });
        }
        lines.push(match lang {
            Language::Vi => format!("Báo cáo: {}", outcome.run_dir.display()),
            Language::En => format!("Report: {}", outcome.run_dir.display()),
        });

        let summary_log = format!("\n{}", lines.join("\n"));
        let run_dir = outcome.run_dir.clone();
        let has_results = outcome.has_results_xlsx;
        let has_failed = outcome.has_failed_rows_xlsx;

        self.results_panel.update(cx, |p, cx| {
            p.flush_now(cx);
            p.record_run_outcome(run_dir, has_results, has_failed, failed_count, cx);
            p.set_status(status_line, cx);
            p.append_log(&summary_log, cx);
            if summary.aborted {
                p.mark_log_warning(cx);
            }
        });
        cx.notify();
    }

    pub(super) fn parsed_delay(&self, cx: &App) -> f64 {
        self.delay_input
            .read(cx)
            .value()
            .trim()
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.2, 10.0))
            .unwrap_or(1.0)
    }

    pub(super) fn parsed_limit(&self, cx: &App) -> Result<u32, ()> {
        parse_limit_input(&self.limit_input.read(cx).value())
    }

    pub(super) fn has_valid_token(&self, cx: &App) -> bool {
        let skew = self.services.runtime.hssk().config().token_exp_skew;
        self.session
            .read(cx)
            .token()
            .is_some_and(|t| t.is_valid(skew))
    }

    pub(super) fn has_facility_id_for_run(&self, dry_run: bool, cx: &App) -> bool {
        has_facility_id_for_run(
            dry_run,
            self.session.read(cx).profile(),
            self.mapping_default_facility.as_deref(),
        )
    }

    fn start_readiness_with_busy(&self, busy: bool, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        evaluate_start_readiness(
            busy,
            self.has_valid_token(cx),
            b.input_path().is_some(),
            b.batch_mode(),
            self.has_facility_id_for_run(b.dry_run(), cx),
            self.parsed_limit(cx).is_ok(),
        )
    }

    fn actual_start_readiness(&self, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        self.start_readiness_with_busy(b.is_busy() || b.is_validating(), cx)
    }

    pub(super) fn visual_start_readiness(&self, cx: &App) -> StartBlockReason {
        let b = self.batch.read(cx);
        self.start_readiness_with_busy(b.is_busy() || b.is_validation_indicator_visible(), cx)
    }

    pub(super) fn start_tooltip_for(
        lang: Language,
        reason: StartBlockReason,
        dry_run: bool,
    ) -> &'static str {
        match reason {
            StartBlockReason::Ready => tr(lang, TextKey::TipStartReady),
            StartBlockReason::Busy => tr(lang, TextKey::TipStartBusy),
            StartBlockReason::NeedBoth => tr(lang, TextKey::TipStartNeedBoth),
            StartBlockReason::NeedLogin => tr(lang, TextKey::TipStartNeedLogin),
            StartBlockReason::NeedFile => tr(lang, TextKey::TipStartNeedFile),
            StartBlockReason::NeedFacility => {
                if dry_run {
                    tr(lang, TextKey::TipStartNeedFacility)
                } else {
                    tr(lang, TextKey::TipStartNeedAccountFacility)
                }
            }
            StartBlockReason::InvalidLimit => tr(lang, TextKey::TipStartInvalidLimit),
        }
    }
}
