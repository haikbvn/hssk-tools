use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _, Toggle, ToggleVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{
    ResizablePanelEvent, ResizableState, h_resizable, resizable_panel, v_resizable,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::separator::Separator;
use gpui_kit::component::table::{
    Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState,
};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Styled as _, Subscription, Window, div, px, relative, rems,
};
use nexa_platform::events::{Language, Msg, RowStatus};
use nexa_tool_hssk::{FAILED_ROWS_FILENAME, RowOutcome};
use serde_json::Value;

use crate::i18n::{
    TextKey, format_progress_status, render_all, render_validation_row, tr, translate_status,
};
use crate::shared::components::{
    EmptyState, KeyValueGrid, KeyValueItem, PillTabBar, PillTabItem, StatusBadge,
};
use crate::shared::theme::{SemanticTone, recessed_bg, scaled_px, status_tone, surface_tint};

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

/// Events emitted by [`ResultsPanel`] for parent workspace orchestration.
#[derive(Debug, Clone)]
pub enum ResultsPanelEvent {
    LoadFailedRowsRequested(PathBuf),
}

/// Active main tab inside [`ResultsPanel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultsTab {
    #[default]
    Table,
    Logs,
}

/// Pure, unit-testable layout & selection chrome state for [`ResultsPanel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultsChromeState {
    pub results_tab: ResultsTab,
    pub split_view: bool,
    pub inspector_open: bool,
    pub inspector_user_hidden: bool,
    /// Domain identity (`ResultRow::row_index`) of the selected Excel row.
    pub selected_row_id: Option<usize>,
    pub unread_log_warning: bool,
}

impl ResultsChromeState {
    pub fn new(initial_split_view: bool) -> Self {
        Self {
            results_tab: ResultsTab::Table,
            split_view: initial_split_view,
            inspector_open: true,
            inspector_user_hidden: false,
            selected_row_id: None,
            unread_log_warning: false,
        }
    }

    pub fn select_tab(&mut self, tab: ResultsTab) {
        self.results_tab = tab;
        if tab == ResultsTab::Logs {
            self.unread_log_warning = false;
        }
    }

    #[allow(dead_code)]
    pub fn toggle_split_view(&mut self) {
        self.split_view = !self.split_view;
        if self.split_view {
            self.results_tab = ResultsTab::Table;
            self.unread_log_warning = false;
        }
    }

    /// Whether the row detail inspector is actually displayed right now.
    pub fn is_inspector_visible(&self, has_selected_detail: bool, is_clean_ready: bool) -> bool {
        self.results_tab == ResultsTab::Table
            && !is_clean_ready
            && self.inspector_open
            && has_selected_detail
    }

    /// Whether toggling the row detail inspector can change visible state right now.
    pub fn can_toggle_inspector(&self, visible_row_count: usize, is_clean_ready: bool) -> bool {
        self.results_tab == ResultsTab::Table && !is_clean_ready && visible_row_count > 0
    }

    /// Whether split logs+table view is actively displayed right now.
    pub fn is_split_view_active(&self, is_clean_ready: bool) -> bool {
        self.split_view && !is_clean_ready
    }

    pub fn toggle_inspector(
        &mut self,
        currently_visible: bool,
        first_visible_row_id: Option<usize>,
    ) {
        if currently_visible {
            self.inspector_open = false;
            self.inspector_user_hidden = true;
        } else {
            if self.selected_row_id.is_none() {
                self.selected_row_id = first_visible_row_id;
            }
            if self.selected_row_id.is_some() {
                self.inspector_open = true;
                self.inspector_user_hidden = false;
            }
        }
    }

    pub fn close_inspector(&mut self) {
        self.inspector_open = false;
        self.inspector_user_hidden = true;
    }

    pub fn on_select_row(&mut self, row_id: usize) {
        self.selected_row_id = Some(row_id);
        if !self.inspector_user_hidden {
            self.inspector_open = true;
        }
    }

    pub fn on_double_click_row(&mut self, row_id: usize) {
        self.selected_row_id = Some(row_id);
        self.inspector_open = true;
        self.inspector_user_hidden = false;
    }

    pub fn on_clear_selection(&mut self) {
        self.selected_row_id = None;
    }

    pub fn on_log_warning(&mut self) {
        if self.results_tab == ResultsTab::Table && !self.split_view {
            self.unread_log_warning = true;
        }
    }

    pub fn on_reset(&mut self) {
        self.selected_row_id = None;
        self.unread_log_warning = false;
    }

    /// Resolve the current `selected_row_id` against `model`, clearing it if filtered out.
    pub fn reconcile_selection(&mut self, model: &ResultTableModel) -> Option<usize> {
        let row_id = self.selected_row_id?;
        match model.visible_index_for_row(row_id) {
            Some(v_ix) => Some(v_ix),
            None => {
                self.selected_row_id = None;
                None
            }
        }
    }
}

/// Full row detail snapshot rendered in the right-side Row Detail Inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowDetail {
    pub row_index: usize,
    pub identifier: String,
    pub status_label: String,
    pub status_key: StatusFilterKey,
    pub tone: SemanticTone,
    pub patient_id: String,
    pub record_id: String,
    pub message: String,
    pub row_tsv: String,
}

/// Actionable, plain-language remediation hint for a failed or warning row status.
pub fn status_guidance_hint(key: StatusFilterKey, lang: Language) -> Option<&'static str> {
    match (key, lang) {
        (StatusFilterKey::ValInvalid | StatusFilterKey::Run(RowStatus::Invalid), Language::Vi) => {
            Some(
                "Kiểm tra định dạng ngày/số hoặc các cột bắt buộc bị thiếu trong file Excel, lưu lại rồi bấm Kiểm tra lại.",
            )
        }
        (StatusFilterKey::ValInvalid | StatusFilterKey::Run(RowStatus::Invalid), Language::En) => {
            Some(
                "Check date/number formats or missing required columns in Excel, save the file, and click Re-validate.",
            )
        }
        (StatusFilterKey::ValWarning, Language::Vi) => Some(
            "Giá trị nằm ngoài ngưỡng tham chiếu thông thường; vẫn có thể gửi nếu dữ liệu lâm sàng là chính xác.",
        ),
        (StatusFilterKey::ValWarning, Language::En) => Some(
            "Value is outside the typical reference range; still submittable if the clinical data is accurate.",
        ),
        (StatusFilterKey::Run(RowStatus::NoPatient), Language::Vi) => Some(
            "Không tìm thấy bệnh nhân trên hososuckhoe.com.vn theo mã định danh; hãy kiểm tra lại CCCD/BHYT/mã định danh trong Excel.",
        ),
        (StatusFilterKey::Run(RowStatus::NoPatient), Language::En) => Some(
            "Patient not found on hososuckhoe.com.vn by identifier; verify CCCD/BHYT/identifier in Excel.",
        ),
        (StatusFilterKey::Run(RowStatus::MultiMatch), Language::Vi) => Some(
            "Tìm thấy nhiều bệnh nhân trùng khớp; hãy kiểm tra trên cổng để xác nhận mã định danh duy nhất.",
        ),
        (StatusFilterKey::Run(RowStatus::MultiMatch), Language::En) => {
            Some("Multiple patients matched; check the portal to confirm the unique identifier.")
        }
        (StatusFilterKey::Run(RowStatus::PendingVerify), Language::Vi) => Some(
            "Chưa xác nhận được kết quả gửi. Mở Xem xét dòng chờ để kiểm tra hồ sơ trên cổng trước khi gửi lại.",
        ),
        (StatusFilterKey::Run(RowStatus::PendingVerify), Language::En) => Some(
            "The create result is unconfirmed. Open Review pending to check the portal before retrying.",
        ),
        (StatusFilterKey::Run(RowStatus::AuthExpired), Language::Vi) => Some(
            "Phiên đăng nhập đã hết hạn; hãy đăng nhập lại và chạy lại (các dòng đã gửi trước đó sẽ tự động được bỏ qua).",
        ),
        (StatusFilterKey::Run(RowStatus::AuthExpired), Language::En) => Some(
            "Session expired; sign in again and re-run (already-sent rows are skipped automatically).",
        ),
        (StatusFilterKey::Run(RowStatus::RateLimited), Language::Vi) => Some(
            "Máy chủ đang bận; hãy chờ vài phút hoặc tăng Độ trễ trong Tuỳ chọn nâng cao rồi chạy lại.",
        ),
        (StatusFilterKey::Run(RowStatus::RateLimited), Language::En) => Some(
            "Server is busy; wait a few minutes or increase Delay in Advanced options and re-run.",
        ),
        (StatusFilterKey::Run(RowStatus::Failed), Language::Vi) => Some(
            "Máy chủ từ chối dòng này; hãy đọc chi tiết bên trên, sửa trong failed_rows.xlsx rồi nạp lại để chạy lại.",
        ),
        (StatusFilterKey::Run(RowStatus::Failed), Language::En) => Some(
            "Server rejected this row; read the detail above, edit it in failed_rows.xlsx, and reload to retry.",
        ),
        (
            StatusFilterKey::All
            | StatusFilterKey::Run(
                RowStatus::Created
                | RowStatus::Updated
                | RowStatus::Deleted
                | RowStatus::DryRunOk
                | RowStatus::SkippedAlready,
            ),
            _,
        ) => None,
    }
}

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
    cached_joined: Option<SharedString>,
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
            cached_joined: None,
        }
    }

    pub fn push(&mut self, text: &str) {
        self.cached_joined = None;
        for part in text.split('\n') {
            if self.lines.len() >= self.cap {
                self.lines.pop_front();
            }
            self.lines.push_back(part.to_string());
        }
    }

    pub fn clear(&mut self) {
        self.cached_joined = None;
        self.lines.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.line_count()
    }

    pub fn joined_shared(&mut self) -> SharedString {
        if let Some(ref cached) = self.cached_joined {
            return cached.clone();
        }
        let shared: SharedString = self.joined().into();
        self.cached_joined = Some(shared.clone());
        shared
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
        self.filter_text.clear();
        self.status_filter = StatusFilterKey::All;
        self.problems_only = false;
        self.sort_logical_col = 0;
        self.sort_order = ColumnSort::Ascending;
    }

    pub fn replace_validation_rows(
        &mut self,
        rows: Vec<ResultRow>,
        preserve_view_state: bool,
    ) -> bool {
        let columns_changed = !self.for_validation;
        let keep = preserve_view_state && self.for_validation;
        self.all_rows = rows;
        self.pending_rows.clear();
        self.for_validation = true;
        if keep {
            if !matches!(
                self.status_filter,
                StatusFilterKey::All | StatusFilterKey::ValInvalid | StatusFilterKey::ValWarning
            ) {
                self.status_filter = StatusFilterKey::All;
            }
            if !self.visible_column_ids().contains(&self.sort_logical_col) {
                self.sort_logical_col = 0;
                self.sort_order = ColumnSort::Ascending;
            }
        } else {
            self.filter_text.clear();
            self.status_filter = StatusFilterKey::All;
            self.problems_only = false;
            self.sort_logical_col = 0;
            self.sort_order = ColumnSort::Ascending;
        }
        self.rebuild_visible();
        columns_changed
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

    pub fn filter_text(&self) -> &str {
        &self.filter_text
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
            let needle = self.filter_text.trim().to_lowercase();
            for idx in first_idx..self.all_rows.len() {
                if self.row_matches(&self.all_rows[idx], &needle) {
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

    pub fn visible_index_for_row(&self, row_index: usize) -> Option<usize> {
        self.visible_indices.iter().position(|&raw_ix| {
            self.all_rows
                .get(raw_ix)
                .is_some_and(|row| row.row_index == row_index)
        })
    }

    pub fn row_index_at_visible(&self, visible_row_ix: usize) -> Option<usize> {
        self.visible_row(visible_row_ix).map(|row| row.row_index)
    }

    /// Build a full localized detail snapshot for the currently selected visible row.
    pub fn selected_row_detail(&self, visible_row_ix: Option<usize>) -> Option<RowDetail> {
        let idx = visible_row_ix?;
        let row = self.visible_row(idx)?;
        Some(RowDetail {
            row_index: row.row_index,
            identifier: row.identifier.clone(),
            status_label: row.status_label(self.lang).to_string(),
            status_key: row.status_key,
            tone: row.tone,
            patient_id: row.patient_id.clone(),
            record_id: row.record_id.clone(),
            message: row.message_text(self.lang),
            row_tsv: self.row_tsv(idx),
        })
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

    fn row_matches(&self, row: &ResultRow, needle: &str) -> bool {
        if self.problems_only && !row.is_problem {
            return false;
        }
        if self.status_filter != StatusFilterKey::All && row.status_key != self.status_filter {
            return false;
        }
        if needle.is_empty() {
            return true;
        }
        for &logical in self.visible_column_ids() {
            if row
                .logical_cell(logical, self.lang)
                .to_lowercase()
                .contains(needle)
            {
                return true;
            }
        }
        false
    }

    fn rebuild_visible(&mut self) {
        let needle = self.filter_text.trim().to_lowercase();
        self.visible_indices = (0..self.all_rows.len())
            .filter(|&i| self.row_matches(&self.all_rows[i], &needle))
            .collect();
        self.sort_visible();
    }

    fn sort_visible(&mut self) {
        let logical_col = self.sort_logical_col;
        let desc = self.sort_order == ColumnSort::Descending;
        let lang = self.lang;
        let rows = &self.all_rows;

        if logical_col == 0 {
            self.visible_indices.sort_by(|&a, &b| {
                let ord = rows[a].row_index.cmp(&rows[b].row_index);
                if desc { ord.reverse() } else { ord }
            });
            return;
        }

        let mut keyed: Vec<(usize, String)> = self
            .visible_indices
            .iter()
            .map(|&idx| {
                (
                    idx,
                    rows[idx].logical_cell(logical_col, lang).to_lowercase(),
                )
            })
            .collect();

        keyed.sort_by(|(a_idx, a_key), (b_idx, b_key)| {
            let ord = a_key
                .cmp(b_key)
                .then_with(|| rows[*a_idx].row_index.cmp(&rows[*b_idx].row_index));
            if desc { ord.reverse() } else { ord }
        });

        self.visible_indices.clear();
        self.visible_indices
            .extend(keyed.into_iter().map(|(idx, _)| idx));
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

/// Counter pill item displayed inline in the results sub-bar.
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

    fn column_width(logical_col: usize, cx: &App) -> f32 {
        let base = match logical_col {
            0 => 62.0,
            1 => 140.0,
            2 => 165.0,
            3 => 100.0,
            4 => 108.0,
            _ => 380.0,
        };
        let scale = f32::from(cx.theme().font_size) / 16.0;
        (base * scale).round()
    }
}

impl TableDelegate for ResultsTableDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        self.model.visible_column_ids().len()
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.model.visible_count()
    }

    fn column(&self, col_ix: usize, cx: &App) -> Column {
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
            .width(px(Self::column_width(logical, cx)))
            .min_width(px(52.0))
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
            let label = row.status_label(lang);
            let tone = row.tone;
            return h_flex()
                .id(("cell", row_ix.saturating_mul(16).saturating_add(logical)))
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
                .child(StatusBadge::new(label, tone).dot())
                .into_any_element();
        }

        let raw_text = row.logical_cell(logical, lang);
        let is_mono = matches!(logical, 0 | 1 | 3 | 4);
        let is_muted = matches!(logical, 0 | 3 | 4);
        let display_text = if matches!(logical, 3 | 4) && raw_text.is_empty() {
            "—".to_string()
        } else {
            raw_text
        };

        div()
            .id(("cell", row_ix.saturating_mul(16).saturating_add(logical)))
            .size_full()
            .flex()
            .items_center()
            .when(logical == 0, |this| this.justify_end())
            .when(is_mono, |this| {
                this.font_family(theme.mono_font_family.clone())
            })
            .text_xs()
            .text_color(if is_muted {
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
            .child(display_text)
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
        let weak_table = cx.entity().downgrade();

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
                    if let Some(table) = weak_table.upgrade() {
                        let all_val = table.read(cx).delegate().model.all_visible_tsv();
                        cx.write_to_clipboard(ClipboardItem::new_string(all_val));
                    }
                }),
        )
    }

    fn render_empty(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let lang = self.model.lang();
        if self.model.total_rows() > 0 {
            EmptyState::new(
                IconName::Search,
                tr(lang, TextKey::ResultsEmptyFilteredTitle),
            )
            .description(tr(lang, TextKey::ResultsEmptyFilteredDesc))
            .into_any_element()
        } else {
            EmptyState::new(IconName::FileSpreadsheet, tr(lang, TextKey::EmptyResults))
                .into_any_element()
        }
    }
}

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

    fn render_log_body(
        &self,
        joined: SharedString,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let mono_font = theme.mono_font_family.clone();

        if joined.is_empty() && self.logs.is_empty() {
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
                .line_height(relative(1.5))
                .text_color(theme.foreground)
                .whitespace_normal()
                .child(joined)
                .into_any_element()
        }
    }

    fn render_full_logs_view(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let logs_empty = self.logs.is_empty();
        let line_count = self.logs.line_count();
        let joined = self.logs.joined_shared();
        let copy_btn = if logs_empty {
            Button::new("results-copy-log")
                .secondary()
                .compact()
                .xsmall()
                .icon(IconName::Copy)
                .label(tr(lang, TextKey::BtnCopyLog))
                .disabled(true)
                .into_any_element()
        } else {
            Clipboard::new("results-copy-log")
                .xsmall()
                .label(tr(lang, TextKey::BtnCopyLog))
                .accessibility_label(tr(lang, TextKey::BtnCopyLog))
                .value(joined.clone())
                .into_any_element()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(theme.popover)
            .child(
                h_flex()
                    .h_8()
                    .flex_shrink_0()
                    .px_4()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .bg(recessed_bg(theme))
                    .child(
                        div()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} ({line_count})",
                                tr(lang, TextKey::TabEngineLogs)
                            )),
                    )
                    .child(
                        h_flex().items_center().gap_1p5().child(copy_btn).child(
                            Button::new("results-clear-log")
                                .ghost()
                                .compact()
                                .xsmall()
                                .icon(IconName::Trash)
                                .label(tr(lang, TextKey::BtnClearLog))
                                .disabled(logs_empty)
                                .on_click(cx.listener(|this, _, _window, cx| {
                                    this.logs.clear();
                                    this.chrome.unread_log_warning = false;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                div()
                    .id("results-log-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(div().p_3p5().child(self.render_log_body(joined, cx))),
            )
    }

    fn render_inspector(
        &self,
        detail: RowDetail,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let lang = self.lang;
        let id_display = if detail.identifier.is_empty() {
            "—".to_string()
        } else {
            detail.identifier.clone()
        };
        let pid_display = if detail.patient_id.is_empty() {
            "—".to_string()
        } else {
            detail.patient_id.clone()
        };
        let rid_display = if detail.record_id.is_empty() {
            "—".to_string()
        } else {
            detail.record_id.clone()
        };
        let msg_display = if detail.message.is_empty() {
            "—".to_string()
        } else {
            detail.message.clone()
        };
        let msg_copy = detail.message.clone();
        let row_copy = detail.row_tsv.clone();

        v_flex()
            .size_full()
            .bg(recessed_bg(theme))
            .child(
                h_flex()
                    .h(rems(2.125))
                    .flex_shrink_0()
                    .px_3()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .truncate()
                            .child(format!(
                                "{} #{}",
                                tr(lang, TextKey::InspectorTitle),
                                detail.row_index
                            )),
                    )
                    .child(
                        Button::new("results-inspector-close")
                            .ghost()
                            .compact()
                            .xsmall()
                            .icon(IconName::X)
                            .accessibility_label("Close row inspector")
                            .on_click(cx.listener(|this, _, _window, cx| {
                                this.chrome.close_inspector();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("results-inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .p_3()
                            .gap_3()
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(StatusBadge::new(detail.status_label, detail.tone).dot())
                                    .child(
                                        div()
                                            .font_family(theme.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(format!(
                                                "{} #{}",
                                                tr(lang, TextKey::ColRow),
                                                detail.row_index
                                            )),
                                    ),
                            )
                            .child(
                                KeyValueGrid::new(vec![
                                    KeyValueItem::new(tr(lang, TextKey::ColIdentifier), id_display)
                                        .muted(detail.identifier.is_empty()),
                                    KeyValueItem::new(tr(lang, TextKey::ColPatientId), pid_display)
                                        .muted(detail.patient_id.is_empty()),
                                    KeyValueItem::new(tr(lang, TextKey::ColRecordId), rid_display)
                                        .muted(detail.record_id.is_empty()),
                                ])
                                .columns(2),
                            )
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.muted_foreground)
                                            .child(tr(lang, TextKey::InspectorDetailHeading)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .p_2p5()
                                            .rounded(theme.radius_tokens().md)
                                            .border_1()
                                            .border_color(theme.border)
                                            .bg(theme.popover)
                                            .text_xs()
                                            .line_height(relative(1.5))
                                            .text_color(if detail.message.is_empty() {
                                                theme.muted_foreground
                                            } else {
                                                theme.foreground
                                            })
                                            .whitespace_normal()
                                            .child(msg_display),
                                    ),
                            )
                            .when_some(
                                status_guidance_hint(detail.status_key, lang),
                                |this, hint| {
                                    this.child(
                                        v_flex()
                                            .gap_1p5()
                                            .child(
                                                h_flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        Icon::new(IconName::Info)
                                                            .with_size(Size::XSmall)
                                                            .text_color(theme.info),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(theme.info)
                                                            .child(tr(
                                                                lang,
                                                                TextKey::InspectorGuidanceHeading,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .p_2p5()
                                                    .rounded(theme.radius_tokens().md)
                                                    .border_1()
                                                    .border_color(theme.info.alpha(0.32))
                                                    .bg(surface_tint(theme.info, theme.is_dark()))
                                                    .text_xs()
                                                    .line_height(relative(1.5))
                                                    .text_color(theme.foreground)
                                                    .whitespace_normal()
                                                    .child(hint),
                                            ),
                                    )
                                },
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(if msg_copy.is_empty() {
                                        Button::new("results-inspector-copy-msg")
                                            .secondary()
                                            .compact()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .label(tr(lang, TextKey::InspectorCopyMessage))
                                            .disabled(true)
                                            .into_any_element()
                                    } else {
                                        Clipboard::new("results-inspector-copy-msg")
                                            .xsmall()
                                            .label(tr(lang, TextKey::InspectorCopyMessage))
                                            .accessibility_label(tr(
                                                lang,
                                                TextKey::InspectorCopyMessage,
                                            ))
                                            .value(msg_copy)
                                            .into_any_element()
                                    })
                                    .child(if row_copy.is_empty() {
                                        Button::new("results-inspector-copy-row")
                                            .secondary()
                                            .compact()
                                            .xsmall()
                                            .icon(IconName::Copy)
                                            .label(tr(lang, TextKey::InspectorCopyRow))
                                            .disabled(true)
                                            .into_any_element()
                                    } else {
                                        Clipboard::new("results-inspector-copy-row")
                                            .xsmall()
                                            .label(tr(lang, TextKey::InspectorCopyRow))
                                            .accessibility_label(tr(
                                                lang,
                                                TextKey::InspectorCopyRow,
                                            ))
                                            .value(row_copy)
                                            .into_any_element()
                                    }),
                            ),
                    ),
            )
    }

    fn render_table_with_inspector(
        &self,
        selected_detail: Option<RowDetail>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let table_view = div().size_full().min_w_0().child(
            DataTable::new(&self.table_state)
                .stripe(true)
                .bordered(false)
                .with_size(Size::Small),
        );

        if self.chrome.inspector_open
            && let Some(detail) = selected_detail
        {
            div()
                .flex_1()
                .min_h_0()
                .size_full()
                .overflow_hidden()
                .child(
                    h_resizable("results-table-inspector-split")
                        .with_state(&self.inspector_resizable)
                        .child(
                            resizable_panel()
                                .size_range(scaled_px(360.0, window)..scaled_px(2400.0, window))
                                .child(table_view),
                        )
                        .child(
                            resizable_panel()
                                .size(scaled_px(310.0, window))
                                .size_range(scaled_px(240.0, window)..scaled_px(560.0, window))
                                .child(self.render_inspector(detail, cx)),
                        ),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .size_full()
                .overflow_hidden()
                .child(table_view)
                .into_any_element()
        }
    }
}

impl Render for ResultsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_clear_filter_input {
            self.pending_clear_filter_input = false;
            if !self.filter_input.read(cx).value().is_empty() {
                self.filter_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.filter_epoch = self.filter_epoch.wrapping_add(1);
            }
        }
        let lang = self.lang;
        let (popover_bg, recessed, border_color, muted_fg, primary_color, mono_font) = {
            let theme = cx.theme();
            (
                theme.popover,
                recessed_bg(theme),
                theme.border,
                theme.muted_foreground,
                theme.primary,
                theme.mono_font_family.clone(),
            )
        };
        let (
            for_validation,
            active_filter,
            problems_only,
            has_rows,
            visible_count,
            selected_detail,
        ) = {
            let table = self.table_state.read(cx);
            let model = &table.delegate().model;
            let selected_ix = self
                .chrome
                .selected_row_id
                .and_then(|id| model.visible_index_for_row(id));
            (
                model.for_validation(),
                model.status_filter(),
                model.problems_only(),
                model.total_rows() > 0 || model.pending_count() > 0,
                model.visible_count(),
                model.selected_row_detail(selected_ix),
            )
        };
        let log_lines = self.logs.line_count();
        let active_filter_label = self.active_status_filter_label(cx);
        let pct = if self.progress_started && self.progress_total > 0 {
            ((self.progress_done as f32 / self.progress_total as f32) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let panel_entity = cx.entity().downgrade();

        let weak_table_tab = panel_entity.clone();
        let weak_logs_tab = panel_entity.clone();
        let tab_bar = PillTabBar::new(vec![
            PillTabItem::new(
                "results-tab-table",
                tr(lang, TextKey::TabResultsTable),
                self.chrome.results_tab == ResultsTab::Table,
                move |_, cx| {
                    let _ = weak_table_tab.update(cx, |p, cx| {
                        p.chrome.select_tab(ResultsTab::Table);
                        cx.notify();
                    });
                },
            )
            .icon(IconName::Table2)
            .count(visible_count),
            PillTabItem::new(
                "results-tab-logs",
                tr(lang, TextKey::TabEngineLogs),
                self.chrome.results_tab == ResultsTab::Logs,
                move |_, cx| {
                    let _ = weak_logs_tab.update(cx, |p, cx| {
                        p.chrome.select_tab(ResultsTab::Logs);
                        cx.notify();
                    });
                },
            )
            .icon(IconName::Terminal)
            .count(log_lines)
            .warning_dot(self.chrome.unread_log_warning),
        ])
        .compact(true);

        let visible_counters: Vec<&CounterBadge> =
            self.counter_badges.iter().filter(|b| b.count > 0).collect();

        let weak_status = panel_entity.clone();
        let status_dropdown = Button::new("results-status-filter")
            .secondary()
            .compact()
            .xsmall()
            .dropdown_caret(true)
            .tooltip(tr(lang, TextKey::TipStatusFilter))
            .label(active_filter_label)
            .dropdown_menu(move |mut menu, _window, _cx| {
                let weak_all = weak_status.clone();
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
                        let weak = weak_status.clone();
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
                        let weak = weak_status.clone();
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

        let clean_ready_total = (self.chrome.results_tab == ResultsTab::Table && !has_rows)
            .then_some(self.validation_clean_total)
            .flatten();
        let is_clean_ready = clean_ready_total.is_some();
        let inspector_visible = self
            .chrome
            .is_inspector_visible(selected_detail.is_some(), is_clean_ready);
        let can_toggle_inspector = self
            .chrome
            .can_toggle_inspector(visible_count, is_clean_ready);
        let split_active = self.chrome.is_split_view_active(is_clean_ready);

        let split_toggle_btn = Toggle::new("results-toggle-split-view")
            .outline()
            .xsmall()
            .checked(split_active)
            .disabled(is_clean_ready)
            .tooltip(tr(lang, TextKey::TooltipSplitView))
            .icon(Icon::new(IconName::PanelBottom).with_size(Size::XSmall))
            .on_click(cx.listener(|this, _checked: &bool, _window, cx| {
                this.chrome.toggle_split_view();
                cx.notify();
            }));

        let inspector_toggle_btn = Toggle::new("results-toggle-inspector")
            .outline()
            .xsmall()
            .checked(inspector_visible)
            .disabled(!can_toggle_inspector)
            .tooltip(tr(lang, TextKey::TooltipToggleInspector))
            .icon(Icon::new(IconName::PanelRight).with_size(Size::XSmall))
            .on_click(cx.listener(move |this, _checked: &bool, _window, cx| {
                let first_row_id = this
                    .table_state
                    .read(cx)
                    .delegate()
                    .model
                    .row_index_at_visible(0);
                this.chrome
                    .toggle_inspector(inspector_visible, first_row_id);
                this.sync_selection(cx);
                cx.notify();
            }));

        let sub_bar = h_flex()
            .h_9()
            .flex_shrink_0()
            .px_4()
            .items_center()
            .justify_between()
            .gap_2()
            .border_b_1()
            .border_color(border_color)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(tab_bar)
                    .when(!visible_counters.is_empty(), |this| {
                        this.child(Separator::vertical().h_4()).child(
                            h_flex().items_center().gap_1().children(
                                visible_counters.into_iter().map(|b| {
                                    StatusBadge::new(
                                        format!("{} {}", b.count, tr(lang, b.label_key)),
                                        b.tone,
                                    )
                                }),
                            ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when(!is_clean_ready, |this| {
                        this.child(
                            div()
                                .w(rems(9.25))
                                .child(Input::new(&self.filter_input).with_size(Size::XSmall)),
                        )
                        .child(status_dropdown)
                        .child(
                            Checkbox::new("results-problems-only")
                                .xsmall()
                                .label(tr(lang, TextKey::ChkProblemsOnly))
                                .checked(problems_only)
                                .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                                    this.set_problems_only(*checked, cx);
                                })),
                        )
                    })
                    .child(split_toggle_btn)
                    .child(inspector_toggle_btn),
            );

        let main_content = match self.chrome.results_tab {
            ResultsTab::Logs => self.render_full_logs_view(cx).into_any_element(),
            ResultsTab::Table if clean_ready_total.is_some() => {
                let total_rows = clean_ready_total.unwrap_or(0);
                let ready_title = match lang {
                    Language::Vi => format!(
                        "{} ({total_rows} dòng)",
                        tr(lang, TextKey::ReadyValidationTitle)
                    ),
                    Language::En => format!(
                        "{} ({total_rows} rows)",
                        tr(lang, TextKey::ReadyValidationTitle)
                    ),
                };
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .child(
                        EmptyState::new(IconName::CircleCheck, ready_title)
                            .description(tr(lang, TextKey::ReadyValidationDesc)),
                    )
                    .into_any_element()
            }
            ResultsTab::Table if self.chrome.split_view => {
                let logs_empty = self.logs.is_empty();
                let joined = self.logs.joined_shared();
                let split_copy_btn = if logs_empty {
                    Button::new("results-split-copy-log")
                        .ghost()
                        .compact()
                        .xsmall()
                        .icon(IconName::Copy)
                        .label(tr(lang, TextKey::BtnCopyLog))
                        .disabled(true)
                        .into_any_element()
                } else {
                    Clipboard::new("results-split-copy-log")
                        .xsmall()
                        .label(tr(lang, TextKey::BtnCopyLog))
                        .accessibility_label(tr(lang, TextKey::BtnCopyLog))
                        .value(joined.clone())
                        .into_any_element()
                };
                let split_log_pane = v_flex()
                    .size_full()
                    .bg(recessed)
                    .child(
                        h_flex()
                            .h(rems(1.625))
                            .flex_shrink_0()
                            .px_3()
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(border_color)
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono_font)
                                    .text_color(muted_fg)
                                    .child(format!(
                                        "{} ({log_lines})",
                                        tr(lang, TextKey::TabEngineLogs)
                                    )),
                            )
                            .child(
                                h_flex().items_center().gap_1().child(split_copy_btn).child(
                                    Button::new("results-split-clear-log")
                                        .ghost()
                                        .compact()
                                        .xsmall()
                                        .icon(IconName::Trash)
                                        .label(tr(lang, TextKey::BtnClearLog))
                                        .disabled(logs_empty)
                                        .on_click(cx.listener(|this, _, _window, cx| {
                                            this.logs.clear();
                                            this.chrome.unread_log_warning = false;
                                            cx.notify();
                                        })),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id("results-split-log-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(div().px_3().py_2().child(self.render_log_body(joined, cx))),
                    );

                let table_area = self.render_table_with_inspector(selected_detail, window, cx);
                let initial_log_height =
                    scaled_px((self.splitter_ratio * 340.0).clamp(72.0, 220.0), window);

                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_resizable("results-log-table-split")
                            .with_state(&self.resizable_state)
                            .child(
                                resizable_panel()
                                    .size(initial_log_height)
                                    .size_range(scaled_px(64.0, window)..scaled_px(320.0, window))
                                    .child(split_log_pane),
                            )
                            .child(
                                resizable_panel()
                                    .size_range(scaled_px(140.0, window)..scaled_px(1200.0, window))
                                    .child(table_area),
                            ),
                    )
                    .into_any_element()
            }
            ResultsTab::Table => self
                .render_table_with_inspector(selected_detail, window, cx)
                .into_any_element(),
        };

        let open_results_path = self.last_results_file.clone();
        let open_failed_path = self
            .last_failed_rows_file
            .clone()
            .filter(|_| self.last_failed_count > 0);
        let open_report_path = self.last_run_dir.clone();
        let failed_count = self.last_failed_count;

        let footer_status = if !self.status_text.is_empty() {
            if self.progress_started && self.progress_total > 0 {
                format!("{}% · {}", pct.round() as u32, self.status_text)
            } else {
                self.status_text.clone()
            }
        } else if self.progress_started {
            format!("{}%", pct.round() as u32)
        } else {
            String::new()
        };

        let inline_failed_path = open_failed_path.clone();
        let inline_results_path = open_results_path;
        let menu_failed_path = open_failed_path;
        let menu_report_path = open_report_path;
        let has_any_menu_action =
            menu_failed_path.is_some() || menu_report_path.is_some() || has_rows;
        let weak_export = panel_entity;

        let footer = h_flex()
            .h(rems(2.125))
            .flex_shrink_0()
            .px_4()
            .items_center()
            .justify_between()
            .gap_2()
            .border_t_1()
            .border_color(border_color)
            .bg(recessed)
            .child(
                h_flex()
                    .items_center()
                    .gap_2p5()
                    .min_w_0()
                    .child(
                        div().w_24().flex_shrink_0().child(
                            Progress::new("results-progress")
                                .with_size(Size::XSmall)
                                .value(pct)
                                .color(primary_color),
                        ),
                    )
                    .when(!footer_status.is_empty(), |this| {
                        this.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(footer_status),
                        )
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when_some(inline_failed_path, |this, load_path| {
                        this.child(
                            Button::new("results-load-failed-rows")
                                .secondary()
                                .compact()
                                .xsmall()
                                .icon(IconName::RotateCcw)
                                .label(tr(lang, TextKey::HistoryLoadFailedRows))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(ResultsPanelEvent::LoadFailedRowsRequested(
                                        load_path.clone(),
                                    ));
                                })),
                        )
                    })
                    .when_some(inline_results_path, |this, results_path| {
                        this.child(
                            Button::new("results-open-xlsx")
                                .secondary()
                                .compact()
                                .xsmall()
                                .icon(IconName::FileSpreadsheet)
                                .label(tr(lang, TextKey::BtnOpenResults))
                                .on_click(move |_, _, _| {
                                    let _ = open::that_detached(&results_path);
                                }),
                        )
                    })
                    .child(
                        Button::new("results-more-actions")
                            .ghost()
                            .compact()
                            .xsmall()
                            .icon(IconName::Ellipsis)
                            .tooltip(tr(lang, TextKey::HistoryMoreActionsTip))
                            .accessibility_label(tr(lang, TextKey::HistoryMoreActionsTip))
                            .disabled(!has_any_menu_action)
                            .dropdown_menu(move |mut menu, _window, _cx| {
                                let has_artifact_item =
                                    menu_failed_path.is_some() || menu_report_path.is_some();
                                if let Some(ref failed_path) = menu_failed_path {
                                    let path = failed_path.clone();
                                    menu =
                                        menu.item(
                                            PopupMenuItem::new(format!(
                                                "{} ({failed_count})",
                                                tr(lang, TextKey::BtnOpenFailedRows)
                                            ))
                                            .icon(Icon::new(IconName::TriangleAlert))
                                            .on_click(move |_, _, _| {
                                                let _ = open::that_detached(&path);
                                            }),
                                        );
                                }
                                if let Some(ref report_dir) = menu_report_path {
                                    let dir = report_dir.clone();
                                    menu = menu.item(
                                        PopupMenuItem::new(tr(lang, TextKey::BtnOpenReport))
                                            .icon(Icon::new(IconName::FolderOpen))
                                            .on_click(move |_, _, _| {
                                                let _ = open::that_detached(&dir);
                                            }),
                                    );
                                }
                                if has_artifact_item {
                                    menu = menu.separator();
                                }
                                let weak = weak_export.clone();
                                menu.item(
                                    PopupMenuItem::new(tr(lang, TextKey::BtnExportCsv))
                                        .icon(Icon::new(IconName::Download))
                                        .disabled(!has_rows)
                                        .on_click(move |_, window, cx| {
                                            let _ = weak.update(cx, |p, cx| {
                                                p.export_csv(window, cx);
                                            });
                                        }),
                                )
                            }),
                    ),
            );

        v_flex()
            .size_full()
            .flex_1()
            .min_h_0()
            .bg(popover_bg)
            .child(sub_bar)
            .child(main_content)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexa_platform::events::MessageCode;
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

        assert_eq!(model.pending_count(), 3);
        assert_eq!(model.total_rows(), 0);
        assert_eq!(model.visible_count(), 0);

        let flushed = model.flush_pending();
        assert_eq!(flushed, 3);
        assert_eq!(model.pending_count(), 0);
        assert_eq!(model.visible_count(), 3);

        model.set_sort(0, ColumnSort::Ascending);
        let asc: Vec<usize> = (0..3)
            .map(|i| model.visible_row(i).unwrap().row_index)
            .collect();
        assert_eq!(asc, vec![2, 10, 100]);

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

        model.set_problems_only(true);
        let prob_rows: Vec<usize> = (0..model.visible_count())
            .map(|i| model.visible_row(i).unwrap().row_index)
            .collect();
        assert_eq!(prob_rows, vec![3, 4, 5]);

        model.set_status_filter(StatusFilterKey::Run(RowStatus::PendingVerify));
        assert_eq!(model.visible_count(), 1);
        assert_eq!(model.visible_row(0).unwrap().row_index, 3);
        assert_eq!(model.visible_row(0).unwrap().tone, SemanticTone::Warning);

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

        model.set_status_filter(StatusFilterKey::ValWarning);
        assert_eq!(model.visible_count(), 1);
        assert_eq!(model.visible_row(0).unwrap().row_index, 5);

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
    fn log_buffer_enforces_5000_line_cap_and_reports_line_count() {
        let mut buf = LogBuffer::default();
        assert_eq!(buf.line_count(), 0);
        buf.push("first\nsecond");
        assert_eq!(buf.line_count(), 2);
        buf.clear();
        assert_eq!(buf.line_count(), 0);

        for i in 0..5050 {
            buf.push(&format!("line-{i}"));
        }
        assert_eq!(buf.len(), LOG_MAX_LINES);
        assert_eq!(buf.line_count(), LOG_MAX_LINES);
        let text = buf.joined();
        assert!(!text.contains("line-0\n"));
        assert!(text.contains("line-50\n"));
        assert!(text.ends_with("line-5049"));
    }

    #[test]
    fn log_buffer_joined_shared_caches_and_invalidates() {
        let mut buf = LogBuffer::default();
        assert_eq!(buf.joined_shared().as_ref(), "");
        buf.push("alpha");
        assert_eq!(buf.joined_shared().as_ref(), "alpha");
        assert_eq!(buf.joined_shared().as_ref(), "alpha");
        buf.push("beta");
        assert_eq!(buf.joined_shared().as_ref(), "alpha\nbeta");
        buf.clear();
        assert_eq!(buf.joined_shared().as_ref(), "");
    }

    #[test]
    fn selected_row_detail_returns_full_fields_and_respects_bounds() {
        let mut model = ResultTableModel::new(Language::Vi);
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            4,
            "027085001927",
            RowStatus::Failed,
            "Chi tiết lỗi dài đầy đủ không bị cắt ngắn",
        )));
        model.flush_pending();

        assert_eq!(model.selected_row_detail(None), None);
        assert_eq!(model.selected_row_detail(Some(9)), None);

        let detail = model.selected_row_detail(Some(0)).expect("row 0 detail");
        assert_eq!(detail.row_index, 4);
        assert_eq!(detail.identifier, "027085001927");
        assert_eq!(detail.status_key, StatusFilterKey::Run(RowStatus::Failed));
        assert_eq!(detail.patient_id, "1004");
        assert_eq!(detail.record_id, "2004");
        assert_eq!(detail.tone, SemanticTone::Danger);
        assert!(detail.message.contains("Chi tiết lỗi dài đầy đủ"));
        assert!(detail.row_tsv.contains("027085001927"));

        let mut val_model = ResultTableModel::new(Language::En);
        val_model.reset(true);
        val_model.enqueue(ResultRow::from_validation(&ValidationProblem {
            row_index: 7,
            identifier: "027085001928".to_string(),
            errors: vec![Msg::new(MessageCode::CoerceMissingRequired).with("col", "DOB")],
            warnings: vec![],
        }));
        val_model.flush_pending();
        let val_detail = val_model.selected_row_detail(Some(0)).expect("val detail");
        assert_eq!(val_detail.status_key, StatusFilterKey::ValInvalid);
    }

    #[test]
    fn status_guidance_hint_covers_problem_statuses_and_omits_successes() {
        for lang in [Language::Vi, Language::En] {
            for key in [
                StatusFilterKey::ValInvalid,
                StatusFilterKey::Run(RowStatus::Invalid),
                StatusFilterKey::ValWarning,
                StatusFilterKey::Run(RowStatus::NoPatient),
                StatusFilterKey::Run(RowStatus::MultiMatch),
                StatusFilterKey::Run(RowStatus::PendingVerify),
                StatusFilterKey::Run(RowStatus::AuthExpired),
                StatusFilterKey::Run(RowStatus::RateLimited),
                StatusFilterKey::Run(RowStatus::Failed),
            ] {
                let hint = status_guidance_hint(key, lang);
                assert!(
                    hint.is_some_and(|s| !s.trim().is_empty()),
                    "expected non-empty hint for {key:?} ({lang:?})"
                );
            }

            for ok_key in [
                StatusFilterKey::All,
                StatusFilterKey::Run(RowStatus::Created),
                StatusFilterKey::Run(RowStatus::Updated),
                StatusFilterKey::Run(RowStatus::Deleted),
                StatusFilterKey::Run(RowStatus::DryRunOk),
                StatusFilterKey::Run(RowStatus::SkippedAlready),
            ] {
                assert_eq!(
                    status_guidance_hint(ok_key, lang),
                    None,
                    "expected no hint for {ok_key:?} ({lang:?})"
                );
            }
        }
    }

    #[test]
    fn results_tab_split_view_and_inspector_chrome_transitions() {
        assert_eq!(ResultsTab::default(), ResultsTab::Table);

        let mut st = ResultsChromeState::new(false);
        assert_eq!(st.results_tab, ResultsTab::Table);
        assert!(!st.split_view);
        assert!(st.inspector_open);
        assert_eq!(st.selected_row_id, None);
        assert!(!st.unread_log_warning);
        assert!(!st.is_inspector_visible(false, false));
        assert!(!st.can_toggle_inspector(0, false));
        assert!(!st.is_split_view_active(false));

        st.on_log_warning();
        assert!(st.unread_log_warning);

        st.select_tab(ResultsTab::Logs);
        assert_eq!(st.results_tab, ResultsTab::Logs);
        assert!(!st.unread_log_warning);
        assert!(!st.can_toggle_inspector(3, false));

        st.toggle_split_view();
        assert!(st.split_view);
        assert_eq!(st.results_tab, ResultsTab::Table);
        assert!(st.is_split_view_active(false));
        assert!(!st.is_split_view_active(true));
        assert!(!st.can_toggle_inspector(3, true));
        st.on_log_warning();
        assert!(!st.unread_log_warning);

        st.on_select_row(12);
        assert_eq!(st.selected_row_id, Some(12));
        assert!(st.inspector_open);
        assert!(st.is_inspector_visible(true, false));
        assert!(!st.is_inspector_visible(true, true));

        st.close_inspector();
        assert!(!st.inspector_open);
        assert!(st.inspector_user_hidden);
        assert!(!st.is_inspector_visible(true, false));

        st.on_select_row(15);
        assert_eq!(st.selected_row_id, Some(15));
        assert!(!st.inspector_open);

        st.on_double_click_row(7);
        assert_eq!(st.selected_row_id, Some(7));
        assert!(st.inspector_open);
        assert!(!st.inspector_user_hidden);
        assert!(st.is_inspector_visible(true, false));

        st.on_clear_selection();
        assert_eq!(st.selected_row_id, None);
        assert!(!st.is_inspector_visible(false, false));
        assert!(st.can_toggle_inspector(3, false));

        // With rows visible and no selection, one click selects row 4 and shows inspector.
        st.toggle_inspector(false, Some(4));
        assert!(st.inspector_open);
        assert!(!st.inspector_user_hidden);
        assert_eq!(st.selected_row_id, Some(4));
        assert!(st.is_inspector_visible(true, false));

        // Clicking again while visible hides the inspector.
        st.toggle_inspector(true, Some(4));
        assert!(!st.inspector_open);
        assert!(st.inspector_user_hidden);
        assert!(!st.is_inspector_visible(true, false));
    }

    #[test]
    fn selection_persists_by_row_index_across_sort_and_filter_and_clears_when_hidden() {
        let mut model = ResultTableModel::new(Language::En);
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            10,
            "BN-10",
            RowStatus::Created,
            "ok 10",
        )));
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            2,
            "BN-2",
            RowStatus::Failed,
            "error 2",
        )));
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            30,
            "BN-30",
            RowStatus::Failed,
            "error 30",
        )));
        model.flush_pending();

        let mut chrome = ResultsChromeState::new(false);
        let row_id = model.row_index_at_visible(1).unwrap();
        assert_eq!(row_id, 2);
        chrome.on_select_row(row_id);

        model.set_sort(0, ColumnSort::Descending);
        assert_eq!(model.visible_index_for_row(2), Some(2));
        assert_eq!(chrome.reconcile_selection(&model), Some(2));
        assert_eq!(chrome.selected_row_id, Some(2));

        model.set_problems_only(true);
        assert_eq!(model.visible_index_for_row(2), Some(1));
        assert_eq!(chrome.reconcile_selection(&model), Some(1));
        assert_eq!(chrome.selected_row_id, Some(2));

        model.set_filter_text("BN-30");
        assert_eq!(model.visible_index_for_row(2), None);
        assert_eq!(chrome.reconcile_selection(&model), None);
        assert_eq!(chrome.selected_row_id, None);
    }

    fn make_validation_problem(
        row: usize,
        id: &str,
        is_error: bool,
        detail: &str,
    ) -> ValidationProblem {
        let msg = Msg::new(MessageCode::Passthrough).with_detail(detail);
        ValidationProblem {
            row_index: row,
            identifier: id.to_string(),
            errors: if is_error { vec![msg.clone()] } else { vec![] },
            warnings: if is_error { vec![] } else { vec![msg] },
        }
    }

    #[test]
    fn replace_validation_rows_preserves_view_state_and_reconciles_selection() {
        let mut model = ResultTableModel::new(Language::En);
        assert!(model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(2, "BN-02", false, "warn 2")),
                ResultRow::from_validation(&make_validation_problem(5, "BN-05", true, "err 5")),
                ResultRow::from_validation(&make_validation_problem(10, "BN-10", false, "warn 10")),
            ],
            false,
        ));
        assert!(model.for_validation());

        model.set_filter_text("BN-");
        model.set_status_filter(StatusFilterKey::ValWarning);
        model.set_problems_only(true);
        model.set_sort(1, ColumnSort::Descending);
        assert_eq!(model.visible_count(), 2);
        assert_eq!(model.row_index_at_visible(0), Some(10));
        assert_eq!(model.row_index_at_visible(1), Some(2));

        let mut chrome = ResultsChromeState::new(false);
        chrome.on_select_row(2);

        let columns_changed = model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(
                    2,
                    "BN-02",
                    false,
                    "warn 2 fixed?",
                )),
                ResultRow::from_validation(&make_validation_problem(10, "BN-10", false, "warn 10")),
                ResultRow::from_validation(&make_validation_problem(20, "BN-20", false, "warn 20")),
                ResultRow::from_validation(&make_validation_problem(
                    25,
                    "OTHER",
                    false,
                    "filtered out",
                )),
                ResultRow::from_validation(&make_validation_problem(30, "BN-30", true, "err 30")),
            ],
            true,
        );
        assert!(!columns_changed);
        assert_eq!(model.filter_text(), "BN-");
        assert_eq!(model.status_filter(), StatusFilterKey::ValWarning);
        assert!(model.problems_only());
        assert_eq!(model.sort_logical_col, 1);
        assert_eq!(model.sort_order, ColumnSort::Descending);
        let visible_rows: Vec<usize> = (0..model.visible_count())
            .filter_map(|ix| model.row_index_at_visible(ix))
            .collect();
        assert_eq!(visible_rows, vec![20, 10, 2]);
        assert_eq!(chrome.reconcile_selection(&model), Some(2));
        assert_eq!(chrome.selected_row_id, Some(2));

        let columns_changed = model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(10, "BN-10", false, "warn 10")),
                ResultRow::from_validation(&make_validation_problem(20, "BN-20", false, "warn 20")),
            ],
            true,
        );
        assert!(!columns_changed);
        assert_eq!(model.filter_text(), "BN-");
        assert_eq!(model.status_filter(), StatusFilterKey::ValWarning);
        assert!(model.problems_only());
        assert_eq!(chrome.reconcile_selection(&model), None);
        assert_eq!(chrome.selected_row_id, None);
    }

    #[test]
    fn replace_validation_rows_clamps_invalid_filter_and_hidden_sort_when_preserving() {
        let mut model = ResultTableModel::new(Language::Vi);
        model.for_validation = true;
        model.filter_text = "BN".to_string();
        model.status_filter = StatusFilterKey::Run(RowStatus::Failed);
        model.problems_only = true;
        model.sort_logical_col = 3;
        model.sort_order = ColumnSort::Descending;

        let columns_changed = model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(8, "BN-08", true, "err 8")),
                ResultRow::from_validation(&make_validation_problem(3, "BN-03", false, "warn 3")),
            ],
            true,
        );
        assert!(!columns_changed);
        assert_eq!(model.filter_text(), "BN");
        assert!(model.problems_only());
        assert_eq!(model.status_filter(), StatusFilterKey::All);
        assert_eq!(model.sort_logical_col, 0);
        assert_eq!(model.sort_order, ColumnSort::Ascending);
        assert_eq!(model.row_index_at_visible(0), Some(3));
        assert_eq!(model.row_index_at_visible(1), Some(8));
    }

    #[test]
    fn replace_validation_rows_resets_view_state_on_false_or_run_to_validation_transition() {
        let mut model = ResultTableModel::new(Language::En);
        assert!(model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(4, "BN-04", true, "err 4")),
                ResultRow::from_validation(&make_validation_problem(2, "BN-02", false, "warn 2")),
            ],
            false,
        ));
        model.set_filter_text("BN-04");
        model.set_status_filter(StatusFilterKey::ValInvalid);
        model.set_problems_only(true);
        model.set_sort(1, ColumnSort::Descending);

        let columns_changed = model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(4, "BN-04", true, "err 4")),
                ResultRow::from_validation(&make_validation_problem(2, "BN-02", false, "warn 2")),
            ],
            false,
        );
        assert!(!columns_changed);
        assert_eq!(model.filter_text(), "");
        assert_eq!(model.status_filter(), StatusFilterKey::All);
        assert!(!model.problems_only());
        assert!(model.is_default_sort());
        assert_eq!(model.row_index_at_visible(0), Some(2));
        assert_eq!(model.row_index_at_visible(1), Some(4));

        model.reset(false);
        assert!(!model.for_validation());
        assert_eq!(model.visible_column_ids(), &[0, 1, 2, 3, 4, 5]);
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            9,
            "BN-09",
            RowStatus::Failed,
            "failed 9",
        )));
        model.flush_pending();
        model.set_filter_text("BN-09");
        model.set_status_filter(StatusFilterKey::Run(RowStatus::Failed));
        model.set_problems_only(true);
        model.set_sort(3, ColumnSort::Descending);

        let columns_changed = model.replace_validation_rows(
            vec![
                ResultRow::from_validation(&make_validation_problem(5, "BN-05", true, "err 5")),
                ResultRow::from_validation(&make_validation_problem(1, "BN-01", false, "warn 1")),
            ],
            true,
        );
        assert!(columns_changed);
        assert!(model.for_validation());
        assert_eq!(model.visible_column_ids(), &[0, 1, 2, 5]);
        assert_eq!(model.filter_text(), "");
        assert_eq!(model.status_filter(), StatusFilterKey::All);
        assert!(!model.problems_only());
        assert!(model.is_default_sort());
        assert_eq!(model.row_index_at_visible(0), Some(1));
        assert_eq!(model.row_index_at_visible(1), Some(5));
    }

    fn reference_visible_row_indices(
        rows: &[ResultRow],
        visible_cols: &[usize],
        lang: Language,
        filter: (&str, StatusFilterKey, bool),
        sort: (usize, ColumnSort),
    ) -> Vec<usize> {
        let (filter_text, status_filter, problems_only) = filter;
        let (sort_logical_col, sort_order) = sort;
        let needle = filter_text.trim().to_lowercase();
        let mut indices: Vec<usize> = (0..rows.len())
            .filter(|&i| {
                let row = &rows[i];
                if problems_only && !row.is_problem {
                    return false;
                }
                if status_filter != StatusFilterKey::All && row.status_key != status_filter {
                    return false;
                }
                if needle.is_empty() {
                    return true;
                }
                visible_cols.iter().any(|&logical| {
                    row.logical_cell(logical, lang)
                        .to_lowercase()
                        .contains(&needle)
                })
            })
            .collect();

        let desc = sort_order == ColumnSort::Descending;
        indices.sort_by(|&a, &b| {
            let ra = &rows[a];
            let rb = &rows[b];
            let ord = if sort_logical_col == 0 {
                ra.row_index.cmp(&rb.row_index)
            } else {
                let ca = ra.logical_cell(sort_logical_col, lang).to_lowercase();
                let cb = rb.logical_cell(sort_logical_col, lang).to_lowercase();
                ca.cmp(&cb).then_with(|| ra.row_index.cmp(&rb.row_index))
            };
            if desc { ord.reverse() } else { ord }
        });

        indices.into_iter().map(|i| rows[i].row_index).collect()
    }

    #[test]
    fn sort_visible_and_rebuild_visible_match_reference_across_vi_and_en() {
        let sample_rows = || -> Vec<ResultRow> {
            let mut o1 = make_outcome(12, "Alpha", RowStatus::Failed, "Lỗi Đỗ Văn A");
            o1.patient_id = Some(json!("PT-200"));
            o1.record_id = Some(json!("REC-10"));

            let mut o2 = make_outcome(3, "alpha", RowStatus::Failed, "lỗi đỗ văn a");
            o2.patient_id = Some(json!("pt-200"));
            o2.record_id = Some(json!("REC-02"));

            let mut o3 = make_outcome(25, "Bình", RowStatus::Created, "Hoàn thành");
            o3.patient_id = Some(json!("PT-050"));
            o3.record_id = Some(json!("REC-02"));

            let mut o4 = make_outcome(7, "bình", RowStatus::PendingVerify, "Chờ xác minh");
            o4.patient_id = Some(json!("PT-300"));
            o4.record_id = None;

            let mut o5 = make_outcome(19, "Đỗ-01", RowStatus::NoPatient, "Missing Patient");
            o5.patient_id = None;
            o5.record_id = None;

            let mut o6 = make_outcome(1, "Zebra", RowStatus::SkippedAlready, "duplicate");
            o6.patient_id = Some(json!("PT-100"));
            o6.record_id = Some(json!("REC-99"));

            [o1, o2, o3, o4, o5, o6]
                .iter()
                .map(ResultRow::from_outcome)
                .collect()
        };

        for lang in [Language::Vi, Language::En] {
            let rows = sample_rows();
            let mut model = ResultTableModel::new(lang);
            for row in rows.clone() {
                model.enqueue(row);
            }
            model.flush_pending();

            // Multi-column sort across every visible column in Ascending, Descending, and Default.
            let col_ids = model.visible_column_ids();
            for (visible_col_ix, &logical_col) in col_ids.iter().enumerate() {
                for order in [
                    ColumnSort::Ascending,
                    ColumnSort::Descending,
                    ColumnSort::Default,
                ] {
                    model.set_sort(visible_col_ix, order);
                    let (expected_logical, expected_order) = if order == ColumnSort::Default {
                        (0, ColumnSort::Ascending)
                    } else {
                        (logical_col, order)
                    };
                    let actual: Vec<usize> = (0..model.visible_count())
                        .filter_map(|i| model.row_index_at_visible(i))
                        .collect();
                    let expected = reference_visible_row_indices(
                        &rows,
                        col_ids,
                        lang,
                        ("", StatusFilterKey::All, false),
                        (expected_logical, expected_order),
                    );
                    assert_eq!(
                        actual, expected,
                        "sort mismatch for lang={lang:?} col={logical_col} order={order:?}"
                    );
                }
            }

            // Explicit tie-breaking checks on identifier column (col 1):
            // "alpha" (row 3) and "Alpha" (row 12) tie on lowercase key;
            // "bình" (row 7) and "Bình" (row 25) tie on lowercase key.
            model.set_sort(1, ColumnSort::Ascending);
            let asc_rows: Vec<usize> = (0..model.visible_count())
                .filter_map(|i| model.row_index_at_visible(i))
                .collect();
            assert_eq!(asc_rows, vec![3, 12, 7, 25, 1, 19]);

            model.set_sort(1, ColumnSort::Descending);
            let desc_rows: Vec<usize> = (0..model.visible_count())
                .filter_map(|i| model.row_index_at_visible(i))
                .collect();
            assert_eq!(desc_rows, vec![19, 1, 25, 7, 12, 3]);

            // Case-insensitive + whitespace-trimmed filtering across both languages,
            // combined with problems_only, status_filter, and non-default sorting.
            let localized_failed = rows[0].status_label(lang).to_uppercase();
            let filter_cases = [
                "",
                "   ",
                "  ALPHA ",
                "  đỗ văn a  ",
                "pt-200",
                localized_failed.as_str(),
            ];
            for problems_only in [false, true] {
                for status_filter in [
                    StatusFilterKey::All,
                    StatusFilterKey::Run(RowStatus::Failed),
                    StatusFilterKey::Run(RowStatus::PendingVerify),
                ] {
                    model.set_problems_only(problems_only);
                    model.set_status_filter(status_filter);
                    for query in filter_cases {
                        model.set_filter_text(query);
                        for order in [ColumnSort::Ascending, ColumnSort::Descending] {
                            model.set_sort(2, order);
                            let actual: Vec<usize> = (0..model.visible_count())
                                .filter_map(|i| model.row_index_at_visible(i))
                                .collect();
                            let expected = reference_visible_row_indices(
                                &rows,
                                col_ids,
                                lang,
                                (query, status_filter, problems_only),
                                (2, order),
                            );
                            assert_eq!(
                                actual, expected,
                                "filter/sort mismatch for lang={lang:?} problems_only={problems_only} status={status_filter:?} query={query:?} order={order:?}"
                            );
                        }
                    }
                }
            }
        }

        // Switching language triggers rebuild_visible + re-sort on localized status labels.
        let mut model = ResultTableModel::new(Language::Vi);
        for row in sample_rows() {
            model.enqueue(row);
        }
        model.flush_pending();
        let en_failed_label = model.visible_row(0).unwrap().status_label(Language::En);
        model.set_filter_text(format!("  {}  ", en_failed_label.to_uppercase()));
        assert_eq!(model.visible_count(), 0);
        model.set_language(Language::En);
        let en_rows: Vec<usize> = (0..model.visible_count())
            .filter_map(|i| model.row_index_at_visible(i))
            .collect();
        assert_eq!(en_rows, vec![3, 12]);

        // Incremental flush_pending on default sort honors active case-insensitive filter_text.
        let mut stream = ResultTableModel::new(Language::Vi);
        stream.set_filter_text("  ĐỖ-01  ");
        for row in sample_rows() {
            stream.enqueue(row);
        }
        assert_eq!(stream.flush_pending(), 6);
        assert_eq!(stream.visible_count(), 1);
        assert_eq!(stream.row_index_at_visible(0), Some(19));
    }

    #[test]
    fn reset_clears_filter_text_and_problems_only_for_subsequent_rows() {
        let mut model = ResultTableModel::new(Language::Vi);
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            1,
            "Alpha",
            RowStatus::Created,
            "OK",
        )));
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            2,
            "Beta",
            RowStatus::Failed,
            "Err",
        )));
        model.flush_pending();
        model.set_filter_text("NONEXISTENT_QUERY");
        model.set_problems_only(true);
        assert_eq!(model.visible_count(), 0);

        model.reset(false);
        assert!(model.filter_text().is_empty());
        assert!(!model.problems_only());

        model.enqueue(ResultRow::from_outcome(&make_outcome(
            1,
            "Alpha",
            RowStatus::Created,
            "OK",
        )));
        model.enqueue(ResultRow::from_outcome(&make_outcome(
            2,
            "Beta",
            RowStatus::Failed,
            "Err",
        )));
        model.flush_pending();
        assert_eq!(model.visible_count(), 2);
    }
}
