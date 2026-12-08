mod detail_drawer;
mod model;
mod render;
mod table_delegate;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use model::{
    ALL_ROW_STATUSES, FILTER_DEBOUNCE_MS, FLUSH_INTERVAL_MS, LOG_MAX_LINES, LogBuffer, ResultRow,
    ResultTableModel, ResultsChromeState, ResultsPanelEvent, ResultsTab, RowDetail, RowPayload,
    StatusFilterKey, ValidationProblem, is_problem_status, status_guidance_hint,
};
#[allow(unused_imports)]
pub use table_delegate::{CounterBadge, ResultsTableDelegate};

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{ResizablePanelEvent, ResizableState};
use gpui_kit::component::table::{TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, Pixels, Subscription,
    Window,
};
use nexa_platform::events::{Language, RowStatus};
use nexa_tool_hssk::{FAILED_ROWS_FILENAME, RowOutcome};

use crate::i18n::{TextKey, format_progress_status, tr, translate_status};
use crate::shared::theme::SemanticTone;

/// Edge-to-edge Linear-style Results Panel with `Bảng kết quả` / `Nhật ký` pill tabs,
/// optional log/table split view, resizable & dismissible Right Row Detail Inspector,
/// debounced filtering, `120ms` batch row inserts, and compact `34px` progress/artifact footer.
pub struct ResultsPanel {
    lang: Language,
    table_state: Entity<TableState<ResultsTableDelegate>>,
    filter_input: Entity<InputState>,
    resizable_state: Entity<ResizableState>,
    inspector_resizable: Entity<ResizableState>,
    splitter_ratio: f32,
    last_font_size: Pixels,
    chrome: ResultsChromeState,
    syncing_table_selection: bool,
    logs: LogBuffer,
    counts: HashMap<RowStatus, usize>,
    counter_badges: Vec<CounterBadge>,
    counter_dirty: bool,
    progress_started: bool,
    progress_done: usize,
    progress_total: usize,
    status_text: String,
    run_start: Instant,
    flush_scheduled: bool,
    flush_epoch: u64,
    filter_epoch: u64,
    pending_clear_filter_input: bool,
    last_run_dir: Option<PathBuf>,
    last_results_file: Option<PathBuf>,
    last_failed_rows_file: Option<PathBuf>,
    last_failed_count: usize,
    validation_clean_total: Option<usize>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ResultsPanelEvent> for ResultsPanel {}

impl ResultsPanel {
    pub fn new(
        lang: Language,
        initial_splitter_ratio: f32,
        initial_split_view: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let table_state = cx.new(|cx| {
            TableState::new(ResultsTableDelegate::new(lang), window, cx)
                .sortable(true)
                .col_movable(false)
                .col_resizable(true)
                .row_selectable(true)
                .col_selectable(false)
        });

        let filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr(lang, TextKey::PhFilter))
                .clean_on_escape()
        });

        let resizable_state = cx.new(|_| ResizableState::default());
        let inspector_resizable = cx.new(|_| ResizableState::default());

        let sub_filter = cx.subscribe_in(
            &filter_input,
            window,
            |this, entity, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.pending_clear_filter_input = false;
                    let query = entity.read(cx).value().to_string();
                    this.schedule_filter_debounce(query, cx);
                }
            },
        );

        let sub_resize = cx.subscribe(
            &resizable_state,
            |this, state, _ev: &ResizablePanelEvent, cx| {
                let st = state.read(cx);
                let total = f32::from(st.container_size());
                if total > 1.0
                    && let Some(&top) = st.sizes().first()
                {
                    let ratio = (f32::from(top) / total).clamp(0.15, 0.75);
                    this.splitter_ratio = ratio;
                }
            },
        );

        let last_font_size = cx.theme().font_size;
        let obs_theme = cx.observe_global::<gpui_kit::component::Theme>(|this, cx| {
            let fs = cx.theme().font_size;
            if fs != this.last_font_size {
                this.last_font_size = fs;
                this.table_state.update(cx, |table, cx| table.refresh(cx));
                cx.notify();
            }
        });

        let obs_table = cx.observe(&table_state, |this, _, cx| {
            this.sync_selection(cx);
        });

        let sub_table = cx.subscribe(&table_state, |this, table, ev: &TableEvent, cx| {
            if this.syncing_table_selection {
                return;
            }
            match ev {
                TableEvent::SelectRow(row_ix) => {
                    if let Some(row_id) = table
                        .read(cx)
                        .delegate()
                        .model
                        .row_index_at_visible(*row_ix)
                    {
                        this.chrome.on_select_row(row_id);
                        cx.notify();
                    }
                }
                TableEvent::DoubleClickedRow(row_ix) => {
                    if let Some(row_id) = table
                        .read(cx)
                        .delegate()
                        .model
                        .row_index_at_visible(*row_ix)
                    {
                        this.chrome.on_double_click_row(row_id);
                        cx.notify();
                    }
                }
                TableEvent::ClearSelection => {
                    this.chrome.on_clear_selection();
                    cx.notify();
                }
                _ => {}
            }
        });

        Self {
            lang,
            table_state,
            filter_input,
            resizable_state,
            inspector_resizable,
            splitter_ratio: initial_splitter_ratio.clamp(0.15, 0.75),
            last_font_size,
            chrome: ResultsChromeState::new(initial_split_view),
            syncing_table_selection: false,
            logs: LogBuffer::default(),
            counts: HashMap::new(),
            counter_badges: Vec::new(),
            counter_dirty: false,
            progress_started: false,
            progress_done: 0,
            progress_total: 0,
            status_text: String::new(),
            run_start: Instant::now(),
            flush_scheduled: false,
            flush_epoch: 0,
            filter_epoch: 0,
            pending_clear_filter_input: false,
            last_run_dir: None,
            last_results_file: None,
            last_failed_rows_file: None,
            last_failed_count: 0,
            validation_clean_total: None,
            _subs: vec![sub_filter, sub_resize, obs_theme, obs_table, sub_table],
        }
    }

    pub fn splitter_ratio(&self) -> f32 {
        self.splitter_ratio
    }

    pub fn is_split_view(&self) -> bool {
        self.chrome.split_view
    }

    pub fn set_language(&mut self, lang: Language, window: &mut Window, cx: &mut Context<Self>) {
        self.lang = lang;
        self.filter_input.update(cx, |input, cx| {
            input.set_placeholder(tr(lang, TextKey::PhFilter), window, cx);
        });
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().model.set_language(lang);
            table.refresh(cx);
            cx.notify();
        });
        self.sync_selection(cx);
        cx.notify();
    }

    pub fn reset(&mut self, for_validation: bool, cx: &mut Context<Self>) {
        self.flush_epoch = self.flush_epoch.wrapping_add(1);
        self.flush_scheduled = false;
        self.filter_epoch = self.filter_epoch.wrapping_add(1);
        self.pending_clear_filter_input = true;
        self.counts.clear();
        self.counter_badges.clear();
        self.counter_dirty = false;
        self.progress_started = false;
        self.progress_done = 0;
        self.progress_total = 0;
        self.status_text.clear();
        self.logs.clear();
        self.chrome.on_reset();
        self.last_run_dir = None;
        self.last_results_file = None;
        self.last_failed_rows_file = None;
        self.last_failed_count = 0;
        self.validation_clean_total = None;
        self.run_start = Instant::now();

        self.syncing_table_selection = true;
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().model.reset(for_validation);
            table.clear_selection(cx);
            table.refresh(cx);
            cx.notify();
        });
        self.syncing_table_selection = false;
        cx.notify();
    }

    pub fn set_progress(&mut self, done: usize, total: usize, cx: &mut Context<Self>) {
        self.progress_started = true;
        self.progress_done = done;
        self.progress_total = total;
        let elapsed = self.run_start.elapsed().as_secs_f64();
        self.status_text = format_progress_status(self.lang, done, total, elapsed);
        cx.notify();
    }

    pub fn set_status(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.status_text = text.into();
        cx.notify();
    }

    pub fn append_log(&mut self, message: &str, cx: &mut Context<Self>) {
        self.logs.push(message);
        cx.notify();
    }

    pub fn mark_log_warning(&mut self, cx: &mut Context<Self>) {
        self.chrome.on_log_warning();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn replace_validation_results(
        &mut self,
        problems: Vec<ValidationProblem>,
        total_rows: usize,
        is_clean: bool,
        status_text: String,
        counters: Vec<CounterBadge>,
        preserve_view_state: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_epoch = self.flush_epoch.wrapping_add(1);
        self.flush_scheduled = false;
        self.counts.clear();
        self.counter_dirty = false;
        self.last_run_dir = None;
        self.last_results_file = None;
        self.last_failed_rows_file = None;
        self.last_failed_count = 0;

        self.progress_started = true;
        self.progress_done = total_rows;
        self.progress_total = total_rows;
        self.status_text = status_text;
        self.counter_badges = counters;
        self.validation_clean_total = is_clean.then_some(total_rows);
        self.pending_clear_filter_input = false;

        let keep = preserve_view_state
            && self.table_state.read(cx).delegate().model.for_validation()
            && !is_clean;
        if !keep {
            self.logs.clear();
            self.chrome.on_reset();
            if !self.filter_input.read(cx).value().is_empty() {
                self.filter_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.filter_epoch = self.filter_epoch.wrapping_add(1);
            }
        }

        let rows: Vec<ResultRow> = problems.iter().map(ResultRow::from_validation).collect();
        self.syncing_table_selection = true;
        self.table_state.update(cx, |table, cx| {
            let columns_changed = table
                .delegate_mut()
                .model
                .replace_validation_rows(rows, keep);
            if !keep {
                table.clear_selection(cx);
            }
            if columns_changed || !keep {
                table.refresh(cx);
            }
            cx.notify();
        });
        self.syncing_table_selection = false;
        self.sync_selection(cx);
        cx.notify();
    }

    pub fn set_validation_failed(
        &mut self,
        status_text: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset(true, cx);
        self.table_state
            .update(cx, |t, _| t.delegate_mut().model.set_filter_text(""));
        if !self.filter_input.read(cx).value().is_empty() {
            self.filter_input
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.filter_epoch = self.filter_epoch.wrapping_add(1);
        }
        self.pending_clear_filter_input = false;
        self.status_text = status_text.into();
        cx.notify();
    }

    pub fn add_rows(&mut self, outcomes: Vec<RowOutcome>, cx: &mut Context<Self>) {
        if outcomes.is_empty() {
            return;
        }
        self.validation_clean_total = None;
        self.table_state.update(cx, |table, _| {
            let model = &mut table.delegate_mut().model;
            for outcome in outcomes {
                *self.counts.entry(outcome.status).or_insert(0) += 1;
                model.enqueue(ResultRow::from_outcome(&outcome));
            }
        });
        self.counter_dirty = true;
        self.schedule_flush(cx);
    }

    pub fn record_run_outcome(
        &mut self,
        run_dir: PathBuf,
        has_results_xlsx: bool,
        has_failed_rows_xlsx: bool,
        failed_count: usize,
        cx: &mut Context<Self>,
    ) {
        let results_xlsx = run_dir.join("results.xlsx");
        self.last_results_file =
            (has_results_xlsx || results_xlsx.is_file()).then_some(results_xlsx);
        let failed_xlsx = run_dir.join(FAILED_ROWS_FILENAME);
        self.last_failed_rows_file = (failed_count > 0
            && (has_failed_rows_xlsx || failed_xlsx.is_file()))
        .then_some(failed_xlsx);
        self.last_failed_count = failed_count;
        self.last_run_dir = Some(run_dir);
        cx.notify();
    }

    fn sync_selection(&mut self, cx: &mut Context<Self>) {
        let (target_visible, current_table_sel) = {
            let table = self.table_state.read(cx);
            (
                self.chrome.reconcile_selection(&table.delegate().model),
                table.selected_row(),
            )
        };
        if target_visible != current_table_sel {
            self.syncing_table_selection = true;
            self.table_state.update(cx, |table, cx| {
                if let Some(v_ix) = target_visible {
                    table.set_selected_row(v_ix, cx);
                } else {
                    table.clear_selection(cx);
                }
            });
            self.syncing_table_selection = false;
            cx.notify();
        }
    }

    /// Flush buffered rows immediately (called on finish, abort, export, or copy-all).
    pub fn flush_now(&mut self, cx: &mut Context<Self>) {
        self.flush_epoch = self.flush_epoch.wrapping_add(1);
        self.flush_scheduled = false;
        let (flushed, default_sort, visible_count) = self.table_state.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            let added = delegate.model.flush_pending();
            let default_sort = delegate.model.is_default_sort();
            let visible = delegate.model.visible_count();
            if added > 0 {
                cx.notify();
            }
            (added, default_sort, visible)
        });
        self.sync_selection(cx);
        if flushed > 0 && default_sort && visible_count > 0 {
            self.table_state.update(cx, |table, cx| {
                table.scroll_to_row(visible_count.saturating_sub(1), cx);
            });
        }
        if self.counter_dirty {
            self.counter_dirty = false;
            self.refresh_run_counters();
        }
        if flushed > 0 {
            cx.notify();
        }
    }

    pub fn copy_selected_row(&mut self, cx: &mut Context<Self>) {
        self.flush_now(cx);
        let text = {
            let table = self.table_state.read(cx);
            let model = &table.delegate().model;
            self.chrome
                .selected_row_id
                .and_then(|id| model.visible_index_for_row(id))
                .or_else(|| table.selected_row())
                .map(|row_ix| model.row_tsv(row_ix))
                .filter(|s| !s.is_empty())
        };
        if let Some(tsv) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(tsv));
        }
    }

    fn schedule_flush(&mut self, cx: &mut Context<Self>) {
        if self.flush_scheduled {
            return;
        }
        self.flush_scheduled = true;
        let epoch = self.flush_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(FLUSH_INTERVAL_MS))
                .await;
            let _ = this.update(cx, |panel, cx| {
                if panel.flush_epoch == epoch {
                    panel.flush_now(cx);
                }
            });
        })
        .detach();
    }

    fn schedule_filter_debounce(&mut self, query: String, cx: &mut Context<Self>) {
        if self.table_state.read(cx).delegate().model.filter_text() == query {
            self.filter_epoch = self.filter_epoch.wrapping_add(1);
            return;
        }
        self.filter_epoch = self.filter_epoch.wrapping_add(1);
        let epoch = self.filter_epoch;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(FILTER_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |panel, cx| {
                if panel.filter_epoch == epoch {
                    panel.table_state.update(cx, |table, cx| {
                        table.delegate_mut().model.set_filter_text(query);
                        cx.notify();
                    });
                    panel.sync_selection(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_status_filter(&mut self, key: StatusFilterKey, cx: &mut Context<Self>) {
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().model.set_status_filter(key);
            cx.notify();
        });
        self.sync_selection(cx);
        cx.notify();
    }

    fn set_problems_only(&mut self, only: bool, cx: &mut Context<Self>) {
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().model.set_problems_only(only);
            cx.notify();
        });
        self.sync_selection(cx);
        cx.notify();
    }

    fn refresh_run_counters(&mut self) {
        let count = |s: RowStatus| self.counts.get(&s).copied().unwrap_or(0);
        let ok = count(RowStatus::Created)
            + count(RowStatus::Updated)
            + count(RowStatus::Deleted)
            + count(RowStatus::DryRunOk);
        let skipped = count(RowStatus::SkippedAlready);
        let failed = count(RowStatus::Failed)
            + count(RowStatus::NoPatient)
            + count(RowStatus::MultiMatch)
            + count(RowStatus::Invalid)
            + count(RowStatus::PendingVerify);
        let aborted = count(RowStatus::AuthExpired) + count(RowStatus::RateLimited);

        self.counter_badges = vec![
            CounterBadge {
                label_key: TextKey::CounterOk,
                count: ok,
                tone: SemanticTone::Success,
            },
            CounterBadge {
                label_key: TextKey::CounterSkipped,
                count: skipped,
                tone: SemanticTone::Muted,
            },
            CounterBadge {
                label_key: TextKey::CounterFailed,
                count: failed,
                tone: SemanticTone::Danger,
            },
            CounterBadge {
                label_key: TextKey::CounterAborted,
                count: aborted,
                tone: SemanticTone::Warning,
            },
        ];
    }

    fn export_csv(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_now(cx);
        let lang = self.lang;
        let model_snapshot = self.table_state.read(cx).delegate().model.clone();
        let title = tr(lang, TextKey::ResultsExportCsvTitle);
        let win_handle = window.window_handle();
        let dialog_fut = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_file_name("results.csv")
            .add_filter("CSV (*.csv)", &["csv"])
            .save_file();

        cx.spawn(async move |this, cx| {
            let Some(handle) = dialog_fut.await else {
                return;
            };
            let mut dest = handle.path().to_path_buf();
            if dest
                .extension()
                .and_then(|e| e.to_str())
                .is_none_or(|e| !e.eq_ignore_ascii_case("csv"))
            {
                dest.set_extension("csv");
            }
            let res = cx
                .background_executor()
                .spawn(async move { model_snapshot.write_visible_csv(&dest).map(|()| dest) })
                .await;
            let notify_msg: Option<(bool, String)> = this
                .update(cx, |panel, cx| match res {
                    Ok(saved) => {
                        let msg = match panel.lang {
                            Language::Vi => format!("Đã xuất CSV: {}", saved.display()),
                            Language::En => format!("Exported CSV: {}", saved.display()),
                        };
                        panel.append_log(&msg, cx);
                        (true, msg)
                    }
                    Err(err) => {
                        let msg = match panel.lang {
                            Language::Vi => format!("Lỗi xuất CSV: {err}"),
                            Language::En => format!("CSV export failed: {err}"),
                        };
                        panel.append_log(&msg, cx);
                        panel.mark_log_warning(cx);
                        (false, msg)
                    }
                })
                .ok();
            if let Some((ok, msg)) = notify_msg {
                let _ = cx.update_window(win_handle, |_, window, cx| {
                    let note = if ok {
                        Notification::success(msg)
                    } else {
                        Notification::error(msg)
                    };
                    window.push_notification(note, cx);
                });
            }
        })
        .detach();
    }

    fn active_status_filter_label(&self, cx: &App) -> &'static str {
        let key = self.table_state.read(cx).delegate().model.status_filter();
        match key {
            StatusFilterKey::All => tr(self.lang, TextKey::FilterAllStatuses),
            StatusFilterKey::ValInvalid => tr(self.lang, TextKey::ValStatusInvalid),
            StatusFilterKey::ValWarning => tr(self.lang, TextKey::ValStatusWarning),
            StatusFilterKey::Run(status) => translate_status(status, self.lang),
        }
    }
}
