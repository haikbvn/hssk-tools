//! Pluggable batch report sinks (`results.csv`, `results.xlsx`, `failed_rows.xlsx`,
//! `events.jsonl`, and `run_meta.json`).

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use rust_xlsxwriter::{
    Color, Format, FormatAlign, FormatBorder, Formula, Workbook, Worksheet, XlsxError,
};
use serde::Serialize;
use serde_json::Value;

use nexa_platform::errors::NexaError;
use nexa_platform::events::{MessageCode, RowStatus, render_status_en};
use nexa_tabular::excel::export_writer::escape_csv_formula;
use nexa_tabular::excel::failed_rows::{
    FailedRowEntry, FailedRowsOptions, write_failed_rows_in_dir_with_options,
};
use nexa_tabular::excel::reader::RawRow;
use nexa_tabular::excel::style::{
    BORDER_HAIRLINE, COLOR_OK, COLOR_WARN, FILL_ERR_SOFT, FILL_OK_SOFT, FILL_SKIP_SOFT,
    FILL_WARN_SOFT, FILL_WHITE, FMT_INT, FMT_TEXT, FONT_NAME, GUIDE_TBL_HDR_BG, HERO_BG, TAB_DATA,
    TAB_GUIDE, TEXT_DARK, TEXT_HINT, TEXT_PRIMARY, TEXT_REQ_CRIMSON, configure_data_sheet_page,
    configure_summary_sheet_page, data_cell_format, guide_key_format, guide_table_header_format,
    hero_subtitle_format, hero_title_format, internal_sheet_url, link_format,
    section_heading_format, semantic_pill_format, table_header_format,
};
use nexa_tabular::mapping::MappingConfig;

use crate::operation::BatchMode;
use crate::runner::{RowResult, RunSummary, is_failed_status, status_token};

const COLUMNS: [&str; 8] = [
    "row",
    "identifier",
    "status",
    "patientId",
    "recordId",
    "message",
    "warnings",
    "timestamp",
];

/// Create and return a collision-safe `base/run-YYYYMMDD-HHMMSS[-dryrun]` directory.
pub fn new_run_dir(base: &Path, dry_run: bool) -> Result<PathBuf, NexaError> {
    fs::create_dir_all(base)?;
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let suffix = if dry_run { "-dryrun" } else { "" };
    let stem = format!("run-{stamp}{suffix}");
    let mut attempt = 1usize;
    loop {
        let name = if attempt == 1 {
            stem.clone()
        } else {
            format!("{stem}-{attempt}")
        };
        let candidate = base.join(&name);
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                attempt += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

/// Extract a run identifier from `run_dir`'s directory name, falling back to `"run"`.
pub fn run_id_from_dir(run_dir: &Path) -> String {
    run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("run")
        .to_string()
}

/// Shared immutable context passed to every [`ReportSink`].
#[derive(Debug)]
pub struct ReportContext<'a> {
    pub tool_id: &'a str,
    pub workflow_id: &'a str,
    pub mode: BatchMode,
    pub dry_run: bool,
    pub run_id: &'a str,
    pub run_dir: &'a Path,
    pub started_at: &'a str,
    pub duration_ms: u64,
    pub summary: &'a RunSummary,
    pub results: &'a [RowResult],
    pub raw_rows: &'a [RawRow],
    pub mapping: &'a MappingConfig,
}

/// Output sink writing one report artifact for a completed or aborted batch.
pub trait ReportSink: Send + Sync {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), NexaError>;
}

/// Return the standard ordered set of report sinks for batch runs.
pub fn default_report_sinks() -> Vec<Box<dyn ReportSink>> {
    vec![
        Box::new(CsvReportSink),
        Box::new(XlsxReportSink),
        Box::new(FailedRowsSink),
        Box::new(EventLogSink),
        Box::new(RunMetaSink),
    ]
}

/// Ensure `ctx.run_dir` exists and fan out to every sink in `sinks`, collecting all errors
/// instead of short-circuiting on the first failure.
pub fn write_all_reports_best_effort(
    ctx: &ReportContext<'_>,
    sinks: &[Box<dyn ReportSink>],
) -> Vec<NexaError> {
    if let Err(err) = fs::create_dir_all(ctx.run_dir) {
        return vec![err.into()];
    }
    let mut errors = Vec::new();
    for sink in sinks {
        if let Err(err) = sink.write(ctx) {
            errors.push(err);
        }
    }
    errors
}

/// Ensure `ctx.run_dir` exists and fan out to every sink in `sinks`, running every sink and
/// returning the first error encountered (if any).
pub fn write_all_reports(
    ctx: &ReportContext<'_>,
    sinks: &[Box<dyn ReportSink>],
) -> Result<(), NexaError> {
    let mut errs = write_all_reports_best_effort(ctx, sinks);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.remove(0))
    }
}

/// Writes `<run_dir>/results.csv` with UTF-8 BOM and CRLF line endings.
#[derive(Debug, Default, Clone, Copy)]
pub struct CsvReportSink;

impl ReportSink for CsvReportSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), NexaError> {
        fs::create_dir_all(ctx.run_dir)?;
        let mut file = BufWriter::new(File::create(ctx.run_dir.join("results.csv"))?);
        file.write_all(b"\xEF\xBB\xBF")?;

        let mut wtr = csv::WriterBuilder::new()
            .terminator(csv::Terminator::CRLF)
            .from_writer(file);
        wtr.write_record(COLUMNS).map_err(csv_to_io)?;

        for o in ctx.results {
            let row_str = o.row_index.to_string();
            let ident = escape_csv_formula(o.identifier.as_deref().unwrap_or(""));
            let status = status_token(o.status);
            let pid = scalar_string(o.patient_id.as_ref());
            let pid_escaped = escape_csv_formula(&pid);
            let rid = scalar_string(o.record_id.as_ref());
            let rid_escaped = escape_csv_formula(&rid);
            let msg = o.message();
            let msg_escaped = escape_csv_formula(&msg);
            let warns = o.warning_texts().join("; ");
            let warns_escaped = escape_csv_formula(&warns);
            let ts_escaped = escape_csv_formula(o.timestamp.as_str());
            wtr.write_record([
                row_str.as_str(),
                ident.as_ref(),
                status,
                pid_escaped.as_ref(),
                rid_escaped.as_ref(),
                msg_escaped.as_ref(),
                warns_escaped.as_ref(),
                ts_escaped.as_ref(),
            ])
            .map_err(csv_to_io)?;
        }

        wtr.flush()?;
        Ok(())
    }
}

/// Writes `<run_dir>/results.xlsx` (`"Results"` + `"Tổng quan"` worksheets).
#[derive(Debug, Default, Clone, Copy)]
pub struct XlsxReportSink;

fn status_pill_format(status: RowStatus) -> Format {
    match status {
        RowStatus::Created | RowStatus::Updated | RowStatus::Deleted | RowStatus::DryRunOk => {
            semantic_pill_format(FILL_OK_SOFT, COLOR_OK, true, FormatAlign::Center)
        }
        RowStatus::PendingVerify => {
            semantic_pill_format(FILL_WARN_SOFT, COLOR_WARN, true, FormatAlign::Center)
        }
        RowStatus::SkippedAlready => {
            semantic_pill_format(FILL_SKIP_SOFT, TEXT_HINT, true, FormatAlign::Center)
        }
        RowStatus::Invalid
        | RowStatus::NoPatient
        | RowStatus::MultiMatch
        | RowStatus::Failed
        | RowStatus::AuthExpired
        | RowStatus::RateLimited => {
            semantic_pill_format(FILL_ERR_SOFT, TEXT_REQ_CRIMSON, true, FormatAlign::Center)
        }
    }
}

fn status_label_vi(status: RowStatus) -> &'static str {
    match status {
        RowStatus::Created => "Tạo mới thành công",
        RowStatus::Updated => "Cập nhật thành công",
        RowStatus::Deleted => "Xoá hồ sơ thành công",
        RowStatus::DryRunOk => "Kiểm tra thử (Dry-run)",
        RowStatus::SkippedAlready => "Bỏ qua (đã xử lý trước)",
        RowStatus::PendingVerify => "Chờ xác minh (Pending)",
        RowStatus::Invalid => "Dữ liệu không hợp lệ",
        RowStatus::NoPatient => "Không tìm thấy bệnh nhân",
        RowStatus::MultiMatch => "Trùng nhiều bệnh nhân",
        RowStatus::Failed => "Lỗi xử lý API",
        RowStatus::AuthExpired => "Hết phiên đăng nhập",
        RowStatus::RateLimited => "Vượt giới hạn tốc độ",
    }
}

fn wrapped_row_height(a: &str, b: &str, chars_per_line: usize) -> f64 {
    let lines_for = |s: &str| -> usize {
        s.split('\n')
            .map(|line| line.chars().count().div_ceil(chars_per_line.max(1)).max(1))
            .sum::<usize>()
            .max(1)
    };
    let max_lines = lines_for(a).max(lines_for(b));
    if max_lines <= 1 {
        21.0
    } else {
        ((max_lines as f64) * 14.5 + 6.5).clamp(21.0, 120.0)
    }
}

fn summary_value_format(align: FormatAlign, num_fmt: Option<&str>, bold: bool) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(TEXT_DARK))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);
    if align == FormatAlign::Left {
        fmt = fmt.set_indent(1);
    }
    if bold {
        fmt = fmt.set_bold();
    }
    if let Some(nf) = num_fmt {
        fmt = fmt.set_num_format(nf);
    }
    fmt
}

fn build_results_summary_sheet(
    wb: &mut Workbook,
    ctx: &ReportContext<'_>,
) -> Result<(), XlsxError> {
    let ws = wb.add_worksheet();
    ws.set_name("Tổng quan")?;
    configure_summary_sheet_page(ws, TAB_GUIDE);

    for (col, width) in [3.0_f64, 28.0, 24.0, 16.0, 18.0].into_iter().enumerate() {
        ws.set_column_width(col as u16, width)?;
    }

    let mode_vi = match ctx.mode {
        BatchMode::Create => "Tạo mới",
        BatchMode::Update => "Cập nhật",
        BatchMode::Delete => "Xoá hồ sơ",
    };
    let exec_vi = if ctx.dry_run {
        "Chạy thử (Dry-run)"
    } else {
        "Gửi dữ liệu thật (Live)"
    };
    let duration_s = (ctx.duration_ms as f64) / 1000.0;
    let tool_label = if ctx.workflow_id.is_empty() {
        ctx.tool_id.to_string()
    } else {
        format!("{}:{}", ctx.tool_id, ctx.workflow_id)
    };

    ws.set_row_height(1, 28.0)?;
    ws.set_row_height(2, 22.0)?;
    ws.merge_range(
        1,
        1,
        1,
        4,
        "BÁO CÁO KẾT QUẢ CHẠY HÀNG LOẠT",
        &hero_title_format(HERO_BG),
    )?;
    ws.merge_range(
        2,
        1,
        2,
        4,
        &format!("Tool: {tool_label}  ·  {mode_vi} — {exec_vi}  ·  Thời lượng: {duration_s:.1}s"),
        &hero_subtitle_format(),
    )?;

    let total_rows = ctx.results.len();
    let mut status_counts: HashMap<RowStatus, usize> = HashMap::new();
    for r in ctx.results {
        *status_counts.entry(r.status).or_insert(0) += 1;
    }
    let count_of = |s: RowStatus| -> usize { status_counts.get(&s).copied().unwrap_or(0) };

    let ok_count = [
        RowStatus::Created,
        RowStatus::Updated,
        RowStatus::Deleted,
        RowStatus::DryRunOk,
    ]
    .into_iter()
    .map(count_of)
    .sum::<usize>();
    let failed_count = [
        RowStatus::Failed,
        RowStatus::NoPatient,
        RowStatus::MultiMatch,
        RowStatus::Invalid,
        RowStatus::PendingVerify,
        RowStatus::AuthExpired,
        RowStatus::RateLimited,
    ]
    .into_iter()
    .map(count_of)
    .sum::<usize>();
    let skipped_count = count_of(RowStatus::SkippedAlready);

    let last_excel_row = if total_rows == 0 { 2 } else { total_rows + 1 };

    let fmt_sec = section_heading_format();
    let fmt_key = guide_key_format();
    let fmt_val_left = summary_value_format(FormatAlign::Left, None, false);
    let fmt_kpi_num = summary_value_format(FormatAlign::Left, Some("#,##0"), true);
    let fmt_link = link_format(FormatAlign::Left, true);

    // Section 1: KPI summary
    let mut row: u32 = 4;
    ws.set_row_height(row, 24.0)?;
    ws.merge_range(row, 1, row, 4, "1. Tổng quan đợt chạy", &fmt_sec)?;
    row += 1;

    let write_kv_text =
        |ws: &mut Worksheet, r: u32, key: &str, val: &str| -> Result<(), XlsxError> {
            ws.set_row_height(r, 22.0)?;
            ws.write_string_with_format(r, 1, key, &fmt_key)?;
            ws.merge_range(r, 2, r, 4, val, &fmt_val_left)?;
            Ok(())
        };

    write_kv_text(ws, row, "Mã đợt chạy (Run ID)", ctx.run_id)?;
    row += 1;
    write_kv_text(ws, row, "Thời điểm bắt đầu", ctx.started_at)?;
    row += 1;
    write_kv_text(
        ws,
        row,
        "Chế độ thực thi",
        &format!("{mode_vi} · {exec_vi}"),
    )?;
    row += 1;

    let total_formula = format!("=COUNTA(Results!A2:A{last_excel_row})");
    ws.set_row_height(row, 22.0)?;
    ws.write_string_with_format(row, 1, "Tổng số dòng xử lý", &fmt_key)?;
    ws.merge_range(row, 2, row, 4, "", &fmt_kpi_num)?;
    ws.write_formula_with_format(
        row,
        2,
        Formula::new(&total_formula).set_result(total_rows.to_string()),
        &fmt_kpi_num,
    )?;
    row += 1;

    let ok_formula = format!(
        "=COUNTIF(Results!C2:C{last_excel_row},\"CREATED\")+COUNTIF(Results!C2:C{last_excel_row},\"UPDATED\")+COUNTIF(Results!C2:C{last_excel_row},\"DELETED\")+COUNTIF(Results!C2:C{last_excel_row},\"DRY_RUN_OK\")"
    );
    ws.set_row_height(row, 22.0)?;
    ws.write_string_with_format(row, 1, "Thành công", &fmt_key)?;
    ws.merge_range(row, 2, row, 4, "", &fmt_kpi_num)?;
    ws.write_formula_with_format(
        row,
        2,
        Formula::new(&ok_formula).set_result(ok_count.to_string()),
        &fmt_kpi_num,
    )?;
    row += 1;

    let fail_formula = format!(
        "=COUNTIF(Results!C2:C{last_excel_row},\"FAILED\")+COUNTIF(Results!C2:C{last_excel_row},\"NO_PATIENT\")+COUNTIF(Results!C2:C{last_excel_row},\"MULTI_MATCH\")+COUNTIF(Results!C2:C{last_excel_row},\"INVALID\")+COUNTIF(Results!C2:C{last_excel_row},\"PENDING_VERIFY\")+COUNTIF(Results!C2:C{last_excel_row},\"AUTH_EXPIRED\")+COUNTIF(Results!C2:C{last_excel_row},\"RATE_LIMITED\")"
    );
    ws.set_row_height(row, 22.0)?;
    ws.write_string_with_format(row, 1, "Thất bại / Cần kiểm tra", &fmt_key)?;
    ws.merge_range(row, 2, row, 4, "", &fmt_kpi_num)?;
    ws.write_formula_with_format(
        row,
        2,
        Formula::new(&fail_formula).set_result(failed_count.to_string()),
        &fmt_kpi_num,
    )?;
    row += 1;

    let skip_formula = format!("=COUNTIF(Results!C2:C{last_excel_row},\"SKIPPED_ALREADY\")");
    ws.set_row_height(row, 22.0)?;
    ws.write_string_with_format(row, 1, "Bỏ qua (trùng lặp)", &fmt_key)?;
    ws.merge_range(row, 2, row, 4, "", &fmt_kpi_num)?;
    ws.write_formula_with_format(
        row,
        2,
        Formula::new(&skip_formula).set_result(skipped_count.to_string()),
        &fmt_kpi_num,
    )?;
    row += 1;

    ws.set_row_height(row, 22.0)?;
    ws.write_string_with_format(row, 1, "Bảng dữ liệu chi tiết", &fmt_key)?;
    ws.merge_range(row, 2, row, 4, "", &fmt_link)?;
    ws.write_url_with_format(
        row,
        2,
        internal_sheet_url("Results", "A1", "Mở bảng Results →", "Đi tới sheet Results"),
        &fmt_link,
    )?;
    row += 2;

    // Section 2: Status breakdown table
    ws.set_row_height(row, 24.0)?;
    ws.merge_range(row, 1, row, 4, "2. Chi tiết theo trạng thái", &fmt_sec)?;
    row += 1;

    let fmt_hdr_left = guide_table_header_format(FormatAlign::Left);
    let fmt_hdr_center = guide_table_header_format(FormatAlign::Center);
    ws.set_row_height(row, 24.0)?;
    ws.write_string_with_format(row, 1, "Trạng thái", &fmt_hdr_left)?;
    ws.write_string_with_format(row, 2, "Mã trạng thái", &fmt_hdr_center)?;
    ws.write_string_with_format(row, 3, "Số dòng", &fmt_hdr_center)?;
    ws.write_string_with_format(row, 4, "Tỷ lệ", &fmt_hdr_center)?;
    row += 1;

    let canonical_statuses = [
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
    let active_statuses: Vec<RowStatus> = if total_rows == 0 {
        vec![
            RowStatus::Created,
            RowStatus::SkippedAlready,
            RowStatus::Invalid,
            RowStatus::Failed,
        ]
    } else {
        canonical_statuses
            .into_iter()
            .filter(|s| count_of(*s) > 0)
            .collect()
    };

    let fmt_count = summary_value_format(FormatAlign::Center, Some("#,##0"), false);
    let fmt_pct = summary_value_format(FormatAlign::Center, Some("0.0%"), false);
    let fmt_label = summary_value_format(FormatAlign::Left, None, false);
    let fmt_total_lbl = summary_value_format(FormatAlign::Left, None, true);
    let fmt_total_num = summary_value_format(FormatAlign::Center, Some("#,##0"), true);
    let fmt_total_pct = summary_value_format(FormatAlign::Center, Some("0.0%"), true);

    for status in active_statuses {
        let token = status_token(status);
        let count = count_of(status);
        let ratio = if total_rows == 0 {
            0.0
        } else {
            (count as f64) / (total_rows as f64)
        };
        let excel_r = row + 1;
        let cnt_formula = format!("=COUNTIF(Results!C2:C{last_excel_row},\"{token}\")");
        let pct_formula = format!(
            "=IF(COUNTA(Results!A2:A{last_excel_row})=0,0,D{excel_r}/COUNTA(Results!A2:A{last_excel_row}))"
        );

        ws.set_row_height(row, 22.0)?;
        ws.write_string_with_format(row, 1, status_label_vi(status), &fmt_label)?;
        ws.write_string_with_format(row, 2, token, &status_pill_format(status))?;
        ws.write_formula_with_format(
            row,
            3,
            Formula::new(&cnt_formula).set_result(count.to_string()),
            &fmt_count,
        )?;
        ws.write_formula_with_format(
            row,
            4,
            Formula::new(&pct_formula).set_result(format!("{ratio:.6}")),
            &fmt_pct,
        )?;
        row += 1;
    }

    let excel_total_r = row + 1;
    ws.set_row_height(row, 24.0)?;
    ws.write_string_with_format(row, 1, "Tổng cộng", &fmt_total_lbl)?;
    ws.write_string_with_format(row, 2, "", &fmt_total_lbl)?;
    ws.write_formula_with_format(
        row,
        3,
        Formula::new(&total_formula).set_result(total_rows.to_string()),
        &fmt_total_num,
    )?;
    ws.write_formula_with_format(
        row,
        4,
        Formula::new(format!("=IF(D{excel_total_r}=0,0,1)")).set_result(if total_rows == 0 {
            "0"
        } else {
            "1"
        }),
        &fmt_total_pct,
    )?;

    Ok(())
}

impl ReportSink for XlsxReportSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), NexaError> {
        fs::create_dir_all(ctx.run_dir)?;
        let mut wb = Workbook::new();
        let default_fmt = Format::new().set_font_name(FONT_NAME).set_font_size(10.0);
        wb.set_default_format(&default_fmt, 20, 64)
            .map_err(xlsx_err)?;
        let ws = wb.add_worksheet();
        ws.set_name("Results").map_err(xlsx_err)?;
        configure_data_sheet_page(ws, TAB_DATA, 0, 0).map_err(xlsx_err)?;

        let fmt_hdr = table_header_format(GUIDE_TBL_HDR_BG, TEXT_PRIMARY, HERO_BG);
        ws.set_row_height(0, 28.0).map_err(xlsx_err)?;

        let mut col_widths: Vec<usize> = COLUMNS.iter().map(|c| c.chars().count() + 4).collect();
        for (c_idx, col) in COLUMNS.iter().enumerate() {
            ws.write_string_with_format(0, c_idx as u16, *col, &fmt_hdr)
                .map_err(xlsx_err)?;
        }

        let fmt_row_num = data_cell_format(Some(FMT_INT), FormatAlign::Center, false, false, false);
        let fmt_ident = data_cell_format(Some(FMT_TEXT), FormatAlign::Left, false, false, false);
        let fmt_id_num = data_cell_format(Some(FMT_INT), FormatAlign::Center, false, false, false);
        let fmt_id_text =
            data_cell_format(Some(FMT_TEXT), FormatAlign::Center, false, false, false);
        let fmt_msg = data_cell_format(Some(FMT_TEXT), FormatAlign::Left, true, false, false);
        let fmt_ts = data_cell_format(Some(FMT_TEXT), FormatAlign::Center, false, false, false);

        for (idx, o) in ctx.results.iter().enumerate() {
            let r = (idx + 1) as u32;
            let ident = o.identifier.as_deref().unwrap_or("");
            let status_str = status_token(o.status);
            let msg = o.message();
            let warns = o.warning_texts().join("; ");

            ws.set_row_height(r, wrapped_row_height(&msg, &warns, 48))
                .map_err(xlsx_err)?;

            ws.write_number_with_format(r, 0, o.row_index as f64, &fmt_row_num)
                .map_err(xlsx_err)?;
            col_widths[0] = col_widths[0].max(o.row_index.to_string().len() + 2);

            ws.write_string_with_format(r, 1, ident, &fmt_ident)
                .map_err(xlsx_err)?;
            col_widths[1] = col_widths[1].max(ident.chars().count() + 2);

            ws.write_string_with_format(r, 2, status_str, &status_pill_format(o.status))
                .map_err(xlsx_err)?;
            col_widths[2] = col_widths[2].max(status_str.len() + 4);

            let pid_len =
                write_xlsx_id_cell(ws, r, 3, o.patient_id.as_ref(), &fmt_id_num, &fmt_id_text)
                    .map_err(xlsx_err)?;
            col_widths[3] = col_widths[3].max(pid_len + 2);

            let rid_len =
                write_xlsx_id_cell(ws, r, 4, o.record_id.as_ref(), &fmt_id_num, &fmt_id_text)
                    .map_err(xlsx_err)?;
            col_widths[4] = col_widths[4].max(rid_len + 2);

            ws.write_string_with_format(r, 5, &msg, &fmt_msg)
                .map_err(xlsx_err)?;
            col_widths[5] = col_widths[5].max(msg.chars().count() + 2);

            ws.write_string_with_format(r, 6, &warns, &fmt_msg)
                .map_err(xlsx_err)?;
            col_widths[6] = col_widths[6].max(warns.chars().count() + 2);

            ws.write_string_with_format(r, 7, o.timestamp.as_str(), &fmt_ts)
                .map_err(xlsx_err)?;
            col_widths[7] = col_widths[7].max(o.timestamp.chars().count() + 2);
        }

        let bounds: [(usize, usize); 8] = [
            (8, 12),
            (16, 28),
            (16, 22),
            (14, 22),
            (14, 22),
            (28, 55),
            (20, 45),
            (20, 24),
        ];
        for (c_idx, (w, (min_w, max_w))) in col_widths.iter().zip(bounds.iter()).enumerate() {
            ws.set_column_width(c_idx as u16, (*w).clamp(*min_w, *max_w) as f64)
                .map_err(xlsx_err)?;
        }

        ws.set_freeze_panes(1, 1).map_err(xlsx_err)?;
        ws.autofilter(0, 0, 0, (COLUMNS.len() - 1) as u16)
            .map_err(xlsx_err)?;

        build_results_summary_sheet(&mut wb, ctx).map_err(xlsx_err)?;

        wb.save(ctx.run_dir.join("results.xlsx"))
            .map_err(xlsx_err)?;
        Ok(())
    }
}

/// Writes `<run_dir>/failed_rows.xlsx` ONLY when `summary.failed_count() > 0`.
///
/// Uses `nexa_tabular::excel::failed_rows` to preserve original Excel columns, raw cell
/// values, and a trailing `"Lỗi / Ghi chú"` diagnostic column.
#[derive(Debug, Default, Clone, Copy)]
pub struct FailedRowsSink;

impl ReportSink for FailedRowsSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), NexaError> {
        if ctx.summary.failed_count() == 0 {
            return Ok(());
        }

        let by_row_idx: HashMap<usize, &RawRow> =
            ctx.raw_rows.iter().map(|r| (r.row_index, r)).collect();

        let mut entries: Vec<FailedRowEntry<'_>> = Vec::new();
        for res in ctx.results {
            if !is_failed_status(res.status) {
                continue;
            }
            let Some(&raw_row) = by_row_idx.get(&res.row_index) else {
                continue;
            };
            let base_msg = res.message();
            let status_label = render_status_en(res.status);
            let mut diagnostic = if base_msg.is_empty() {
                status_label.to_string()
            } else {
                format!("[{status_label}] {base_msg}")
            };
            let warns = res.warning_texts().join("; ");
            if !warns.is_empty() {
                diagnostic.push_str(" | ");
                diagnostic.push_str(&warns);
            }
            entries.push(FailedRowEntry {
                raw_row,
                diagnostic,
            });
        }

        write_failed_rows_in_dir_with_options(
            ctx.run_dir,
            &entries,
            FailedRowsOptions {
                data_sheet_name: ctx.mapping.sheet.as_deref(),
                header_row: ctx.mapping.header_row,
                brand_label: (!ctx.tool_id.trim().is_empty()).then_some(ctx.tool_id),
            },
        )?;
        Ok(())
    }
}

#[derive(Serialize)]
struct EventCodeEntry<'a> {
    code: MessageCode,
    params: &'a BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EventJsonlLine<'a> {
    row: usize,
    identifier: &'a str,
    status: &'static str,
    patient_id: Value,
    record_id: Value,
    message: String,
    warnings: String,
    timestamp: &'a str,
    codes: Vec<EventCodeEntry<'a>>,
}

/// Writes `<run_dir>/events.jsonl` (one compact JSON object per processed row).
#[derive(Debug, Default, Clone, Copy)]
pub struct EventLogSink;

impl ReportSink for EventLogSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), NexaError> {
        fs::create_dir_all(ctx.run_dir)?;
        let mut file = BufWriter::new(File::create(ctx.run_dir.join("events.jsonl"))?);
        for o in ctx.results {
            let codes = o
                .msgs
                .iter()
                .map(|m| EventCodeEntry {
                    code: m.code,
                    params: &m.params,
                    detail: m.detail.as_deref(),
                })
                .collect();
            let rec = EventJsonlLine {
                row: o.row_index,
                identifier: o.identifier.as_deref().unwrap_or(""),
                status: status_token(o.status),
                patient_id: json_or_empty(o.patient_id.as_ref()),
                record_id: json_or_empty(o.record_id.as_ref()),
                message: o.message(),
                warnings: o.warning_texts().join("; "),
                timestamp: o.timestamp.as_str(),
                codes,
            };
            serde_json::to_writer(&mut file, &rec)?;
            file.write_all(b"\n")?;
        }
        file.flush()?;
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunMetaPayload<'a> {
    run_id: &'a str,
    tool_id: &'a str,
    workflow_id: &'a str,
    kind: &'a str,
    dry_run: bool,
    started_at: &'a str,
    duration_ms: u64,
    total_rows: usize,
    ok_count: usize,
    failed_count: usize,
    skipped_count: usize,
    aborted: bool,
    abort_reason: &'a str,
    identifier_column: &'a str,
    counts: BTreeMap<String, usize>,
}

/// Writes `<run_dir>/run_meta.json` summarizing batch metadata and status counts.
#[derive(Debug, Default, Clone, Copy)]
pub struct RunMetaSink;

impl ReportSink for RunMetaSink {
    fn write(&self, ctx: &ReportContext<'_>) -> Result<(), NexaError> {
        fs::create_dir_all(ctx.run_dir)?;
        let counts: BTreeMap<String, usize> = ctx
            .summary
            .counts
            .iter()
            .map(|(status, count)| (status_token(*status).to_string(), *count))
            .collect();

        let payload = RunMetaPayload {
            run_id: ctx.run_id,
            tool_id: ctx.tool_id,
            workflow_id: ctx.workflow_id,
            kind: ctx.mode.as_kind_str(),
            dry_run: ctx.dry_run,
            started_at: ctx.started_at,
            duration_ms: ctx.duration_ms,
            total_rows: ctx.summary.total,
            ok_count: ctx.summary.ok_count(),
            failed_count: ctx.summary.failed_count(),
            skipped_count: ctx.summary.skipped_count(),
            aborted: ctx.summary.aborted,
            abort_reason: &ctx.summary.abort_reason,
            identifier_column: &ctx.mapping.identifier.column,
            counts,
        };

        let text = serde_json::to_string_pretty(&payload)?;
        fs::write(ctx.run_dir.join("run_meta.json"), text.as_bytes())?;
        Ok(())
    }
}

fn scalar_string(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(other) => other.to_string(),
    }
}

fn json_or_empty(val: Option<&Value>) -> Value {
    match val {
        None | Some(Value::Null) => Value::String(String::new()),
        Some(v) => v.clone(),
    }
}

fn write_xlsx_id_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    val: Option<&Value>,
    fmt_num: &Format,
    fmt_text: &Format,
) -> Result<usize, XlsxError> {
    match val {
        None | Some(Value::Null) => {
            ws.write_blank(row, col, fmt_text)?;
            Ok(0)
        }
        Some(Value::Number(n)) => {
            if let Some(f) = n.as_f64() {
                ws.write_number_with_format(row, col, f, fmt_num)?;
            } else {
                ws.write_string_with_format(row, col, n.to_string(), fmt_text)?;
            }
            Ok(n.to_string().len())
        }
        Some(Value::String(s)) => {
            ws.write_string_with_format(row, col, s, fmt_text)?;
            Ok(s.chars().count())
        }
        Some(Value::Bool(b)) => {
            ws.write_boolean_with_format(row, col, *b, fmt_text)?;
            Ok(5)
        }
        Some(other) => {
            let s = other.to_string();
            ws.write_string_with_format(row, col, &s, fmt_text)?;
            Ok(s.chars().count())
        }
    }
}

fn csv_to_io(err: csv::Error) -> NexaError {
    NexaError::Io(io::Error::other(err.to_string()))
}

fn xlsx_err(err: rust_xlsxwriter::XlsxError) -> NexaError {
    NexaError::Excel(format!("Failed to write results.xlsx: {err}"))
}

// Re-export RowStatus for convenience in downstream report callers if needed.
#[allow(dead_code)]
fn _status_check(_s: RowStatus) {}
