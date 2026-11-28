use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{
    ResizablePanelEvent, ResizableState, resizable_panel, v_resizable,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};
use hssk_app::{FAILED_ROWS_FILENAME, RowOutcome};
use hssk_platform::events::{Language, Msg, RowStatus};
use serde_json::Value;

use crate::app::theme::{SemanticTone, pill_bg, status_tone, tone_color};
use crate::i18n::{
    TextKey, format_progress_status, render_all, render_validation_row, tr, translate_status,
};

pub const FLUSH_INTERVAL_MS: u64 = 120;
pub const FILTER_DEBOUNCE_MS: u64 = 200;
pub const LOG_MAX_LINES: usize = 5000;

/// All 12 pipeline [`RowStatus`] variants in display order for the status filter menu.
pub const ALL_ROW_STATUSES: &[RowStatus] = &[
    RowStatus::Created,
    RowStatus::Updated,
    RowStatus::Deleted,
    RowStatus::DryRunOk,
    RowStatus::SkippedAlready,
    RowStatus::PendingVerify,
    RowStatus::Invalid,
    RowStatus::NoPatient,
    RowStatus::MultiMatch,
    RowStatus::Failed,
    RowStatus::AuthExpired,
    RowStatus::RateLimited,
];

/// Validation finding for a single Excel row (offline pass).
#[derive(Debug, Clone)]
pub struct ValidationProblem {
    pub row_index: usize,
    pub identifier: String,
    pub errors: Vec<Msg>,
    pub warnings: Vec<Msg>,
}

impl ValidationProblem {
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
}

/// Filter selector key for the results status dropdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusFilterKey {
    #[default]
    All,
    Run(RowStatus),
    ValInvalid,
    ValWarning,
}

#[derive(Debug, Clone)]
pub enum RowPayload {
    Run {
        status: RowStatus,
        msgs: Vec<Msg>,
    },
    Validation {
        errors: Vec<Msg>,
        warnings: Vec<Msg>,
    },
}

/// Canonical row record stored in [`ResultTableModel`].
#[derive(Debug, Clone)]
pub struct ResultRow {
    pub row_index: usize,
    pub identifier: String,
    pub patient_id: String,
    pub record_id: String,
    pub payload: RowPayload,
    pub tone: SemanticTone,
    pub is_problem: bool,
    pub status_key: StatusFilterKey,
}

impl ResultRow {
    pub fn from_outcome(outcome: &RowOutcome) -> Self {
        Self {
            row_index: outcome.row_index,
            identifier: outcome.identifier.clone().unwrap_or_default(),
            patient_id: scalar_value_string(outcome.patient_id.as_ref()),
            record_id: scalar_value_string(outcome.record_id.as_ref()),
            payload: RowPayload::Run {
                status: outcome.status,
                msgs: outcome.msgs.clone(),
            },
            tone: status_tone(outcome.status),
            is_problem: is_problem_status(outcome.status),
            status_key: StatusFilterKey::Run(outcome.status),
        }
    }

    pub fn from_validation(problem: &ValidationProblem) -> Self {
        let has_err = problem.has_errors();
        Self {
            row_index: problem.row_index,
            identifier: problem.identifier.clone(),
            patient_id: String::new(),
            record_id: String::new(),
            payload: RowPayload::Validation {
                errors: problem.errors.clone(),
                warnings: problem.warnings.clone(),
            },
            tone: if has_err {
                SemanticTone::Danger
            } else {
                SemanticTone::Warning
            },
            is_problem: true,
            status_key: if has_err {
                StatusFilterKey::ValInvalid
            } else {
                StatusFilterKey::ValWarning
            },
        }
    }

    pub fn status_label(&self, lang: Language) -> &'static str {
        match &self.payload {
            RowPayload::Run { status, .. } => translate_status(*status, lang),
            RowPayload::Validation { errors, .. } => {
                if !errors.is_empty() {
                    tr(lang, TextKey::ValStatusInvalid)
                } else {
                    tr(lang, TextKey::ValStatusWarning)
                }
            }
        }
    }

    pub fn message_text(&self, lang: Language) -> String {
        match &self.payload {
            RowPayload::Run { msgs, .. } => render_all(msgs, lang),
            RowPayload::Validation { errors, warnings } => {
                render_validation_row(errors, warnings, lang)
            }
        }
    }

    pub fn logical_cell(&self, logical_col: usize, lang: Language) -> String {
        match logical_col {
            0 => self.row_index.to_string(),
            1 => self.identifier.clone(),
            2 => self.status_label(lang).to_string(),
            3 => self.patient_id.clone(),
            4 => self.record_id.clone(),
            5 => self.message_text(lang),
            _ => String::new(),
        }
    }
}

pub fn is_problem_status(status: RowStatus) -> bool {
    matches!(
        status,
        RowStatus::Invalid
            | RowStatus::NoPatient
            | RowStatus::MultiMatch
            | RowStatus::Failed
            | RowStatus::AuthExpired
            | RowStatus::RateLimited
            | RowStatus::PendingVerify
    )
}

fn scalar_value_string(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

/// Bounded ring buffer for engine log lines (capped at [`LOG_MAX_LINES`]).
#[derive(Debug, Clone)]
pub struct LogBuffer {
    lines: VecDeque<String>,
    cap: usize,
}

impl Default for LogBuffer {
    fn default() -> Self {
        Self::with_cap(LOG_MAX_LINES)
    }
}

impl LogBuffer {
    pub fn with_cap(cap: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            cap: cap.max(1),
        }
    }

    pub fn push(&mut self, text: &str) {
        for part in text.split('\n') {
            if self.lines.len() >= self.cap {
                self.lines.pop_front();
            }
            self.lines.push_back(part.to_string());
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn joined(&self) -> String {
        let mut out = String::new();
        for (idx, line) in self.lines.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            out.push_str(line);
        }
        out
    }
}

/// Pure, unit-testable state model backing the virtualized [`ResultsPanel`] table.
#[derive(Debug, Clone)]
pub struct ResultTableModel {
    all_rows: Vec<ResultRow>,
    pending_rows: Vec<ResultRow>,
    visible_indices: Vec<usize>,
    for_validation: bool,
    lang: Language,
    filter_text: String,
    status_filter: StatusFilterKey,
    problems_only: bool,
    sort_logical_col: usize,
    sort_order: ColumnSort,
}

impl ResultTableModel {
    pub fn new(lang: Language) -> Self {
        Self {
            all_rows: Vec::new(),
            pending_rows: Vec::new(),
            visible_indices: Vec::new(),
            for_validation: false,
            lang,
            filter_text: String::new(),
            status_filter: StatusFilterKey::All,
            problems_only: false,
            sort_logical_col: 0,
            sort_order: ColumnSort::Ascending,
        }
    }

    pub fn reset(&mut self, for_validation: bool) {
        self.all_rows.clear();
        self.pending_rows.clear();
        self.visible_indices.clear();
        self.for_validation = for_validation;
        self.status_filter = StatusFilterKey::All;
        self.sort_logical_col = 0;
        self.sort_order = ColumnSort::Ascending;
    }

    pub fn set_language(&mut self, lang: Language) {
        if self.lang != lang {
            self.lang = lang;
            self.rebuild_visible();
        }
    }

    pub fn lang(&self) -> Language {
        self.lang
    }

    pub fn for_validation(&self) -> bool {
        self.for_validation
    }

    pub fn status_filter(&self) -> StatusFilterKey {
        self.status_filter
    }

    pub fn problems_only(&self) -> bool {
        self.problems_only
    }

    pub fn is_default_sort(&self) -> bool {
        self.sort_logical_col == 0
            && matches!(self.sort_order, ColumnSort::Ascending | ColumnSort::Default)
    }

    pub fn total_rows(&self) -> usize {
        self.all_rows.len()
    }

    pub fn pending_count(&self) -> usize {
        self.pending_rows.len()
    }

    pub fn visible_count(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn enqueue(&mut self, row: ResultRow) {
        self.pending_rows.push(row);
    }

    /// Flush all buffered rows into the table and update the filtered/sorted view.
    pub fn flush_pending(&mut self) -> usize {
        if self.pending_rows.is_empty() {
            return 0;
        }
        let added = self.pending_rows.len();
        let first_idx = self.all_rows.len();
        self.all_rows.append(&mut self.pending_rows);

        if self.is_default_sort() {
            for idx in first_idx..self.all_rows.len() {
                if self.row_matches(&self.all_rows[idx]) {
                    self.visible_indices.push(idx);
                }
            }
        } else {
            self.rebuild_visible();
        }
        added
    }

    pub fn set_filter_text(&mut self, text: impl Into<String>) {
        self.filter_text = text.into();
        self.rebuild_visible();
    }

    pub fn set_status_filter(&mut self, filter: StatusFilterKey) {
        self.status_filter = filter;
        self.rebuild_visible();
    }

    pub fn set_problems_only(&mut self, problems_only: bool) {
        self.problems_only = problems_only;
        self.rebuild_visible();
    }

    pub fn set_sort(&mut self, visible_col_ix: usize, order: ColumnSort) {
        let cols = self.visible_column_ids();
        let logical = cols.get(visible_col_ix).copied().unwrap_or(0);
        if order == ColumnSort::Default {
            self.sort_logical_col = 0;
            self.sort_order = ColumnSort::Ascending;
        } else {
            self.sort_logical_col = logical;
            self.sort_order = order;
        }
        self.sort_visible();
    }

    /// Logical column indices currently visible (`PatientId` & `RecordId` hidden during validation).
    pub fn visible_column_ids(&self) -> &'static [usize] {
        if self.for_validation {
            &[0, 1, 2, 5]
        } else {
            &[0, 1, 2, 3, 4, 5]
        }
    }

    pub fn column_header(&self, logical_col: usize) -> &'static str {
        let key = match logical_col {
            0 => TextKey::ColRow,
            1 => TextKey::ColIdentifier,
            2 => TextKey::ColStatus,
            3 => TextKey::ColPatientId,
            4 => TextKey::ColRecordId,
            _ => TextKey::ColMessage,
        };
        tr(self.lang, key)
    }

    pub fn visible_row(&self, visible_row_ix: usize) -> Option<&ResultRow> {
        let &raw_ix = self.visible_indices.get(visible_row_ix)?;
        self.all_rows.get(raw_ix)
    }

    pub fn cell_text_visible(&self, visible_row_ix: usize, visible_col_ix: usize) -> String {
        let Some(row) = self.visible_row(visible_row_ix) else {
            return String::new();
        };
        let Some(&logical_col) = self.visible_column_ids().get(visible_col_ix) else {
            return String::new();
        };
        row.logical_cell(logical_col, self.lang)
    }

    pub fn row_tsv(&self, visible_row_ix: usize) -> String {
        let Some(row) = self.visible_row(visible_row_ix) else {
            return String::new();
        };
        self.visible_column_ids()
            .iter()
            .map(|&logical| row.logical_cell(logical, self.lang))
            .collect::<Vec<_>>()
            .join("\t")
    }

    pub fn all_visible_tsv(&self) -> String {
        let cols = self.visible_column_ids();
        let mut lines = Vec::with_capacity(self.visible_indices.len() + 1);
        lines.push(
            cols.iter()
                .map(|&logical| self.column_header(logical))
                .collect::<Vec<_>>()
                .join("\t"),
        );
        for v_ix in 0..self.visible_indices.len() {
            lines.push(self.row_tsv(v_ix));
        }
        lines.join("\n")
    }

    /// Export currently visible rows to a UTF-8 BOM CSV file (Excel-safe for Vietnamese).
    pub fn write_visible_csv(&self, path: &Path) -> anyhow::Result<()> {
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(b"\xEF\xBB\xBF")?;

        let cols = self.visible_column_ids();
        let headers: Vec<String> = cols
            .iter()
            .map(|&c| self.column_header(c).to_string())
            .collect();
        write_csv_line(&mut file, &headers)?;

        for &raw_ix in &self.visible_indices {
            if let Some(row) = self.all_rows.get(raw_ix) {
                let record: Vec<String> = cols
                    .iter()
                    .map(|&logical| row.logical_cell(logical, self.lang))
                    .collect();
                write_csv_line(&mut file, &record)?;
            }
        }
        file.flush()?;
        Ok(())
    }

    fn row_matches(&self, row: &ResultRow) -> bool {
        if self.problems_only && !row.is_problem {
            return false;
        }
        if self.status_filter != StatusFilterKey::All && row.status_key != self.status_filter {
            return false;
        }
        let needle = self.filter_text.trim().to_lowercase();
        if needle.is_empty() {
            return true;
        }
        for &logical in self.visible_column_ids() {
            if row
                .logical_cell(logical, self.lang)
                .to_lowercase()
                .contains(&needle)
            {
                return true;
            }
        }
        false
    }

    fn rebuild_visible(&mut self) {
        self.visible_indices = (0..self.all_rows.len())
            .filter(|&i| self.row_matches(&self.all_rows[i]))
            .collect();
        self.sort_visible();
    }

    fn sort_visible(&mut self) {
        let logical_col = self.sort_logical_col;
        let desc = self.sort_order == ColumnSort::Descending;
        let lang = self.lang;
        let rows = &self.all_rows;

        self.visible_indices.sort_by(|&a, &b| {
            let ra = &rows[a];
            let rb = &rows[b];
            let ord = if logical_col == 0 {
                ra.row_index.cmp(&rb.row_index)
            } else {
                let ca = ra.logical_cell(logical_col, lang).to_lowercase();
                let cb = rb.logical_cell(logical_col, lang).to_lowercase();
                ca.cmp(&cb).then_with(|| ra.row_index.cmp(&rb.row_index))
            };
            if desc { ord.reverse() } else { ord }
        });
    }
}

fn write_csv_line(w: &mut impl Write, fields: &[String]) -> std::io::Result<()> {
    for (idx, field) in fields.iter().enumerate() {
        if idx > 0 {
            w.write_all(b",")?;
        }
        if field.contains([',', '"', '\n', '\r']) {
            w.write_all(b"\"")?;
            for ch in field.chars() {
                if ch == '"' {
                    w.write_all(b"\"\"")?;
                } else {
                    write!(w, "{ch}")?;
                }
            }
            w.write_all(b"\"")?;
        } else {
            w.write_all(field.as_bytes())?;
        }
    }
    w.write_all(b"\r\n")
}

/// Counter pill item displayed beside the progress status line.
#[derive(Debug, Clone)]
pub struct CounterBadge {
    pub label_key: TextKey,
    pub count: usize,
    pub tone: SemanticTone,
}

/// Delegate bridging [`ResultTableModel`] into `gpui-kit`'s virtualized [`DataTable`].
pub struct ResultsTableDelegate {
    pub model: ResultTableModel,
    last_clicked_col: usize,
}

impl ResultsTableDelegate {
    pub fn new(lang: Language) -> Self {
        Self {
            model: ResultTableModel::new(lang),
            last_clicked_col: 0,
        }
    }

    fn column_width(logical_col: usize) -> f32 {
        match logical_col {
            0 => 68.0,
            1 => 145.0,
            2 => 165.0,
            3 => 105.0,
            4 => 110.0,
            _ => 420.0,
        }
    }
}

impl TableDelegate for ResultsTableDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.model.visible_column_ids().len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.model.visible_count()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        let logical = self
            .model
            .visible_column_ids()
            .get(col_ix)
            .copied()
            .unwrap_or(5);
        let key = match logical {
            0 => "row",
            1 => "identifier",
            2 => "status",
            3 => "patient_id",
            4 => "record_id",
            _ => "message",
        };
        let sort = if self.model.sort_logical_col == logical {
            self.model.sort_order
        } else {
            ColumnSort::Default
        };
        let mut col = Column::new(key, self.model.column_header(logical))
            .width(px(Self::column_width(logical)))
            .min_width(px(56.0))
            .movable(false)
            .sort(sort);
        if logical == 0 {
            col = col.text_right();
        }
        col
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) {
        self.model.set_sort(col_ix, sort);
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.model.lang();
        let logical = self
            .model
            .visible_column_ids()
            .get(col_ix)
            .copied()
            .unwrap_or(5);
        let Some(row) = self.model.visible_row(row_ix) else {
            return div().into_any_element();
        };

        if logical == 2 {
            let fg = tone_color(theme, row.tone);
            let bg = pill_bg(theme, row.tone);
            let label = row.status_label(lang);
            return h_flex()
                .id(("cell", row_ix * 16 + col_ix))
                .size_full()
                .items_center()
                .on_mouse_down(
                    gpui_kit::MouseButton::Right,
                    cx.listener(move |table, _, _, _| {
                        table.delegate_mut().last_clicked_col = col_ix;
                    }),
                )
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |table, _, _, _| {
                        table.delegate_mut().last_clicked_col = col_ix;
                    }),
                )
                .child(
                    div()
                        .px(px(9.0))
                        .py(px(2.0))
                        .rounded(px(999.0))
                        .bg(bg)
                        .border_1()
                        .border_color(fg.alpha(0.32))
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .truncate()
                        .child(label),
                )
                .into_any_element();
        }

        let text = row.logical_cell(logical, lang);
        div()
            .id(("cell", row_ix * 16 + col_ix))
            .size_full()
            .flex()
            .items_center()
            .when(logical == 0, |this| this.justify_end())
            .text_xs()
            .text_color(if logical == 0 {
                theme.muted_foreground
            } else {
                theme.foreground
            })
            .truncate()
            .on_mouse_down(
                gpui_kit::MouseButton::Right,
                cx.listener(move |table, _, _, _| {
                    table.delegate_mut().last_clicked_col = col_ix;
                }),
            )
            .on_mouse_down(
                gpui_kit::MouseButton::Left,
                cx.listener(move |table, _, _, _| {
                    table.delegate_mut().last_clicked_col = col_ix;
                }),
            )
            .child(text)
            .into_any_element()
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _cx: &App) -> String {
        self.model.cell_text_visible(row_ix, col_ix)
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let lang = self.model.lang();
        let col_ix = self.last_clicked_col;
        let cell_val = self.model.cell_text_visible(row_ix, col_ix);
        let row_val = self.model.row_tsv(row_ix);
        let all_val = self.model.all_visible_tsv();
        let _ = cx;

        menu.item(
            PopupMenuItem::new(tr(lang, TextKey::CtxCopyCell))
                .icon(Icon::new(IconName::Copy))
                .disabled(cell_val.is_empty())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(cell_val.clone()));
                }),
        )
        .item(
            PopupMenuItem::new(tr(lang, TextKey::CtxCopyRow))
                .icon(Icon::new(IconName::Copy))
                .disabled(row_val.is_empty())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(row_val.clone()));
                }),
        )
        .separator()
        .item(
            PopupMenuItem::new(tr(lang, TextKey::CtxCopyAll))
                .icon(Icon::new(IconName::Copy))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(all_val.clone()));
                }),
        )
    }

    fn render_empty(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let msg = tr(self.model.lang(), TextKey::EmptyResults);
        h_flex()
            .size_full()
            .items_center()
            .justify_center()
            .px(px(16.0))
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(msg)
    }
}

/// Complete Results Panel with progress bar, summary counters, debounced filter bar,
/// resizable log/table split pane, `120ms` batch row inserts, copy/context menu, and CSV export.
pub struct ResultsPanel {
    lang: Language,
    table_state: Entity<TableState<ResultsTableDelegate>>,
    filter_input: Entity<InputState>,
    resizable_state: Entity<ResizableState>,
    splitter_ratio: f32,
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
    last_run_dir: Option<PathBuf>,
    last_results_file: Option<PathBuf>,
    last_failed_rows_file: Option<PathBuf>,
    last_failed_count: usize,
    _subs: Vec<Subscription>,
}

impl ResultsPanel {
    pub fn new(
        lang: Language,
        initial_splitter_ratio: f32,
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

        let sub_filter = cx.subscribe_in(
            &filter_input,
            window,
            |this, entity, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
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

        Self {
            lang,
            table_state,
            filter_input,
            resizable_state,
            splitter_ratio: initial_splitter_ratio.clamp(0.15, 0.75),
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
            last_run_dir: None,
            last_results_file: None,
            last_failed_rows_file: None,
            last_failed_count: 0,
            _subs: vec![sub_filter, sub_resize],
        }
    }

    pub fn splitter_ratio(&self) -> f32 {
        self.splitter_ratio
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
        cx.notify();
    }

    pub fn reset(&mut self, for_validation: bool, cx: &mut Context<Self>) {
        self.flush_epoch = self.flush_epoch.wrapping_add(1);
        self.flush_scheduled = false;
        self.counts.clear();
        self.counter_badges.clear();
        self.counter_dirty = false;
        self.progress_started = false;
        self.progress_done = 0;
        self.progress_total = 0;
        self.status_text.clear();
        self.logs.clear();
        self.last_run_dir = None;
        self.last_results_file = None;
        self.last_failed_rows_file = None;
        self.last_failed_count = 0;
        self.run_start = Instant::now();

        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().model.reset(for_validation);
            table.refresh(cx);
            cx.notify();
        });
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

    pub fn set_counters(&mut self, badges: Vec<CounterBadge>, cx: &mut Context<Self>) {
        self.counter_badges = badges;
        cx.notify();
    }

    pub fn append_log(&mut self, message: &str, cx: &mut Context<Self>) {
        self.logs.push(message);
        cx.notify();
    }

    pub fn add_rows(&mut self, outcomes: Vec<RowOutcome>, cx: &mut Context<Self>) {
        if outcomes.is_empty() {
            return;
        }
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

    pub fn add_validation_row(&mut self, problem: ValidationProblem, cx: &mut Context<Self>) {
        let row = ResultRow::from_validation(&problem);
        self.table_state.update(cx, |table, _| {
            table.delegate_mut().model.enqueue(row);
        });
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
            table
                .selected_row()
                .map(|row_ix| table.delegate().model.row_tsv(row_ix))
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
        cx.notify();
    }

    fn set_problems_only(&mut self, only: bool, cx: &mut Context<Self>) {
        self.table_state.update(cx, |table, cx| {
            table.delegate_mut().model.set_problems_only(only);
            cx.notify();
        });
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

    fn export_csv(&mut self, cx: &mut Context<Self>) {
        self.flush_now(cx);
        let lang = self.lang;
        let model_snapshot = self.table_state.read(cx).delegate().model.clone();
        let title = match lang {
            Language::Vi => "Xuất kết quả ra CSV",
            Language::En => "Export results to CSV",
        };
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
            let _ = this.update(cx, |panel, cx| match res {
                Ok(saved) => {
                    let msg = match panel.lang {
                        Language::Vi => format!("Đã xuất CSV: {}", saved.display()),
                        Language::En => format!("Exported CSV: {}", saved.display()),
                    };
                    panel.append_log(&msg, cx);
                }
                Err(err) => {
                    let msg = match panel.lang {
                        Language::Vi => format!("Lỗi xuất CSV: {err}"),
                        Language::En => format!("CSV export failed: {err}"),
                    };
                    panel.append_log(&msg, cx);
                }
            });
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

impl Render for ResultsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let lang = self.lang;
        let for_validation = self.table_state.read(cx).delegate().model.for_validation();
        let active_filter = self.table_state.read(cx).delegate().model.status_filter();
        let problems_only = self.table_state.read(cx).delegate().model.problems_only();
        let has_rows = self.table_state.read(cx).delegate().model.total_rows() > 0
            || self.table_state.read(cx).delegate().model.pending_count() > 0;
        let active_filter_label = self.active_status_filter_label(cx);
        let pct = if self.progress_started && self.progress_total > 0 {
            ((self.progress_done as f32 / self.progress_total as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let panel_entity = cx.entity().downgrade();

        // Progress + Counters row
        let progress_row = h_flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div().flex_1().child(
                    Progress::new("results-progress")
                        .with_size(Size::Medium)
                        .value(pct)
                        .color(theme.primary),
                ),
            )
            .when(self.progress_started, |this| {
                this.child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(format!("{}%", pct.round() as u32)),
                )
            })
            .when(!self.status_text.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(self.status_text.clone()),
                )
            })
            .children(self.counter_badges.iter().filter(|b| b.count > 0).map(|b| {
                let color = tone_color(theme, b.tone);
                div()
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(999.0))
                    .bg(pill_bg(theme, b.tone))
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(format!("{} {}", b.count, tr(lang, b.label_key)))
            }));

        // Filter bar
        let status_dropdown = Button::new("results-status-filter")
            .secondary()
            .compact()
            .dropdown_caret(true)
            .tooltip(tr(lang, TextKey::TipStatusFilter))
            .label(active_filter_label)
            .dropdown_menu(move |mut menu, _window, _cx| {
                let weak_all = panel_entity.clone();
                menu = menu.item(
                    PopupMenuItem::new(tr(lang, TextKey::FilterAllStatuses))
                        .checked(active_filter == StatusFilterKey::All)
                        .on_click(move |_, _, cx| {
                            let _ = weak_all.update(cx, |p, cx| {
                                p.set_status_filter(StatusFilterKey::All, cx);
                            });
                        }),
                );
                menu = menu.separator();
                if for_validation {
                    for (key, text_key) in [
                        (StatusFilterKey::ValInvalid, TextKey::ValStatusInvalid),
                        (StatusFilterKey::ValWarning, TextKey::ValStatusWarning),
                    ] {
                        let weak = panel_entity.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tr(lang, text_key))
                                .checked(active_filter == key)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |p, cx| {
                                        p.set_status_filter(key, cx);
                                    });
                                }),
                        );
                    }
                } else {
                    for &st in ALL_ROW_STATUSES {
                        let key = StatusFilterKey::Run(st);
                        let weak = panel_entity.clone();
                        menu = menu.item(
                            PopupMenuItem::new(translate_status(st, lang))
                                .checked(active_filter == key)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |p, cx| {
                                        p.set_status_filter(key, cx);
                                    });
                                }),
                        );
                    }
                }
                menu
            });

        let filter_row = h_flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .child(Input::new(&self.filter_input).with_size(Size::Small)),
            )
            .child(status_dropdown)
            .child(
                Checkbox::new("results-problems-only")
                    .label(tr(lang, TextKey::ChkProblemsOnly))
                    .checked(problems_only)
                    .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                        this.set_problems_only(*checked, cx);
                    })),
            )
            .child(
                Button::new("results-clear-log")
                    .ghost()
                    .compact()
                    .icon(IconName::Trash)
                    .label(tr(lang, TextKey::BtnClearLog))
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.logs.clear();
                        cx.notify();
                    })),
            );

        // Top log pane
        let mono_font = theme.mono_font_family.clone();
        let log_content = if self.logs.is_empty() {
            div()
                .font_family(mono_font)
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(tr(lang, TextKey::LogPlaceholder))
                .into_any_element()
        } else {
            div()
                .font_family(mono_font)
                .text_xs()
                .line_height(px(17.0))
                .text_color(theme.foreground)
                .child(self.logs.joined())
                .into_any_element()
        };

        let log_pane = div()
            .id("results-log-scroll")
            .size_full()
            .p(px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_y_scrollbar()
            .child(log_content);

        // Bottom virtualized DataTable
        let table_pane = div().size_full().child(
            DataTable::new(&self.table_state)
                .stripe(true)
                .bordered(true)
                .with_size(Size::Small),
        );

        let initial_log_height = px((self.splitter_ratio * 340.0).clamp(72.0, 220.0));
        let split_area = div().flex_1().min_h(px(220.0)).child(
            v_resizable("results-log-table-split")
                .with_state(&self.resizable_state)
                .child(
                    resizable_panel()
                        .size(initial_log_height)
                        .size_range(px(64.0)..px(320.0))
                        .child(log_pane),
                )
                .child(
                    resizable_panel()
                        .size_range(px(140.0)..px(1200.0))
                        .child(table_pane),
                ),
        );

        // Bottom export & open buttons
        let open_results_path = self.last_results_file.clone();
        let open_failed_path = self
            .last_failed_rows_file
            .clone()
            .filter(|_| self.last_failed_count > 0);
        let open_report_path = self.last_run_dir.clone();
        let bottom_bar = h_flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                Button::new("results-export-csv")
                    .secondary()
                    .compact()
                    .icon(IconName::Download)
                    .label(tr(lang, TextKey::BtnExportCsv))
                    .disabled(!has_rows)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        this.export_csv(cx);
                    })),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .when_some(open_failed_path, |this, failed_path| {
                        this.child(
                            Button::new("results-open-failed-rows")
                                .secondary()
                                .compact()
                                .icon(IconName::TriangleAlert)
                                .label(tr(lang, TextKey::BtnOpenFailedRows))
                                .tooltip(tr(lang, TextKey::TipOpenFailedRows))
                                .on_click(move |_, _, _| {
                                    let _ = open::that(&failed_path);
                                }),
                        )
                    })
                    .child(
                        Button::new("results-open-xlsx")
                            .secondary()
                            .compact()
                            .icon(IconName::FileSpreadsheet)
                            .label(tr(lang, TextKey::BtnOpenResults))
                            .disabled(open_results_path.is_none())
                            .on_click(move |_, _, _| {
                                if let Some(ref p) = open_results_path {
                                    let _ = open::that(p);
                                }
                            }),
                    )
                    .child(
                        Button::new("results-open-dir")
                            .secondary()
                            .compact()
                            .icon(IconName::FolderOpen)
                            .label(tr(lang, TextKey::BtnOpenReport))
                            .disabled(open_report_path.is_none())
                            .on_click(move |_, _, _| {
                                if let Some(ref p) = open_report_path {
                                    let _ = open::that(p);
                                }
                            }),
                    ),
            );

        v_flex()
            .flex_1()
            .min_h(px(280.0))
            .p(px(14.0))
            .gap(px(10.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(progress_row)
            .child(filter_row)
            .child(split_area)
            .child(bottom_bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hssk_platform::events::MessageCode;
    use serde_json::json;
    use tempfile::tempdir;

    fn make_outcome(row: usize, id: &str, status: RowStatus, detail: &str) -> RowOutcome {
        let mut o = RowOutcome::new(row, Some(id.to_string()), status);
        o.patient_id = Some(json!(1000 + row));
        o.record_id = Some(json!(2000 + row));
        o.msgs = vec![Msg::new(MessageCode::Passthrough).with_detail(detail)];
        o
    }

    #[test]
    fn batch_flush_buffers_until_flushed_and_sorts_rows_numerically() {
        let mut model = ResultTableModel::new(Language::Vi);
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            10,
            "ID-10",
            RowStatus::Created,
            "ok 10",
        )));
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            2,
            "ID-2",
            RowStatus::PendingVerify,
            "pending 2",
        )));
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            100,
            "ID-100",
            RowStatus::Failed,
            "err 100",
        )));

        // Buffered before flush
        assert_eq!(model.pending_count(), 3);
        assert_eq!(model.total_rows(), 0);
        assert_eq!(model.visible_count(), 0);

        let flushed = model.flush_pending();
        assert_eq!(flushed, 3);
        assert_eq!(model.pending_count(), 0);
        assert_eq!(model.visible_count(), 3);

        // Numeric ascending sort on column 0: 2, 10, 100 (not lexicographic "10", "100", "2")
        model.set_sort(0, ColumnSort::Ascending);
        let asc: Vec<usize> = (0..3)
            .map(|i| model.visible_row(i).unwrap().row_index)
            .collect();
        assert_eq!(asc, vec![2, 10, 100]);

        // Numeric descending sort on column 0: 100, 10, 2
        model.set_sort(0, ColumnSort::Descending);
        let desc: Vec<usize> = (0..3)
            .map(|i| model.visible_row(i).unwrap().row_index)
            .collect();
        assert_eq!(desc, vec![100, 10, 2]);
    }

    #[test]
    fn filters_problems_only_status_dropdown_and_text_search() {
        let mut model = ResultTableModel::new(Language::En);
        for outcome in [
            make_outcome(1, "027001", RowStatus::Created, "all good"),
            make_outcome(2, "027002", RowStatus::SkippedAlready, "already done"),
            make_outcome(3, "027003", RowStatus::PendingVerify, "interrupted send"),
            make_outcome(4, "027004", RowStatus::NoPatient, "missing patient"),
            make_outcome(5, "027005", RowStatus::Failed, "server rejected"),
        ] {
            model.enqueue(ResultRow::from_outcome(&outcome));
        }
        model.flush_pending();
        assert_eq!(model.visible_count(), 5);

        // Problems only excludes Created & SkippedAlready, includes PendingVerify / NoPatient / Failed
        model.set_problems_only(true);
        let prob_rows: Vec<usize> = (0..model.visible_count())
            .map(|i| model.visible_row(i).unwrap().row_index)
            .collect();
        assert_eq!(prob_rows, vec![3, 4, 5]);

        // Status filter narrows to PendingVerify only
        model.set_status_filter(StatusFilterKey::Run(RowStatus::PendingVerify));
        assert_eq!(model.visible_count(), 1);
        assert_eq!(model.visible_row(0).unwrap().row_index, 3);
        assert_eq!(model.visible_row(0).unwrap().tone, SemanticTone::Warning);

        // Reset status filter + text search matches case-insensitively
        model.set_status_filter(StatusFilterKey::All);
        model.set_filter_text("REJECTED");
        assert_eq!(model.visible_count(), 1);
        assert_eq!(model.visible_row(0).unwrap().row_index, 5);
    }

    #[test]
    fn validation_mode_hides_patient_and_record_columns_and_exports_utf8_bom_csv() {
        let mut model = ResultTableModel::new(Language::Vi);
        model.reset(true);
        assert_eq!(model.visible_column_ids(), &[0, 1, 2, 5]);

        model.enqueue(ResultRow::from_validation(&ValidationProblem {
            row_index: 4,
            identifier: "027148003240".to_string(),
            errors: vec![Msg::new(MessageCode::CoerceMissingRequired).with("col", "'Ngày khám'")],
            warnings: vec![],
        }));
        model.enqueue(ResultRow::from_validation(&ValidationProblem {
            row_index: 5,
            identifier: "027148003241".to_string(),
            errors: vec![],
            warnings: vec![
                Msg::new(MessageCode::CoerceRange)
                    .with("target", "pulse")
                    .with("value", 250)
                    .with("lo", 30)
                    .with("hi", 220),
            ],
        }));
        model.flush_pending();
        assert_eq!(model.visible_count(), 2);

        // Filter to warnings only
        model.set_status_filter(StatusFilterKey::ValWarning);
        assert_eq!(model.visible_count(), 1);
        assert_eq!(model.visible_row(0).unwrap().row_index, 5);

        // Export CSV with UTF-8 BOM and 4 validation columns
        let dir = tempdir().unwrap();
        let csv_path = dir.path().join("val.csv");
        model.write_visible_csv(&csv_path).unwrap();
        let bytes = std::fs::read(&csv_path).unwrap();
        assert!(
            bytes.starts_with(b"\xEF\xBB\xBF"),
            "CSV must start with UTF-8 BOM"
        );
        let text = std::str::from_utf8(&bytes[3..]).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "Hàng,Mã định danh,Trạng thái,Ghi chú");
        assert!(lines[1].contains("027148003241"));
        assert!(lines[1].contains("Cảnh báo"));
    }

    #[test]
    fn log_buffer_enforces_5000_line_cap() {
        let mut buf = LogBuffer::default();
        for i in 0..5050 {
            buf.push(&format!("line-{i}"));
        }
        assert_eq!(buf.len(), LOG_MAX_LINES);
        let text = buf.joined();
        assert!(!text.contains("line-0\n"));
        assert!(text.contains("line-50\n"));
        assert!(text.ends_with("line-5049"));
    }
}
