use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use gpui_kit::SharedString;
use gpui_kit::component::table::ColumnSort;
use nexa_platform::events::{Language, Msg, RowStatus};
use nexa_tool_hssk::RowOutcome;
use serde_json::Value;

use crate::i18n::{TextKey, render_all, render_validation_row, tr, translate_status};
use crate::shared::theme::{SemanticTone, status_tone};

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

/// Events emitted by [`super::ResultsPanel`] for parent workspace orchestration.
#[derive(Debug, Clone)]
pub enum ResultsPanelEvent {
    LoadFailedRowsRequested(PathBuf),
}

/// Active main tab inside [`super::ResultsPanel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResultsTab {
    #[default]
    Table,
    Logs,
}

/// Pure, unit-testable layout & selection chrome state for [`super::ResultsPanel`].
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

/// Pure, unit-testable state model backing the virtualized [`super::ResultsPanel`] table.
#[derive(Debug, Clone)]
pub struct ResultTableModel {
    all_rows: Vec<ResultRow>,
    pending_rows: Vec<ResultRow>,
    visible_indices: Vec<usize>,
    pub(super) for_validation: bool,
    lang: Language,
    pub(super) filter_text: String,
    pub(super) status_filter: StatusFilterKey,
    pub(super) problems_only: bool,
    pub(super) sort_logical_col: usize,
    pub(super) sort_order: ColumnSort,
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
