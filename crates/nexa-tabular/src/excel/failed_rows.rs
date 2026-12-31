//! Generate `<run_dir>/failed_rows.xlsx` containing only failed input rows with
//! original column headers, preserved raw cell values, a styled `"Lỗi / Ghi chú"`
//! diagnostic column, and a `"Tóm tắt lỗi"` summary sheet with jump links.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rust_xlsxwriter::{
    Color, ExcelDateTime, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError,
};

use nexa_platform::errors::NexaError;

use crate::excel::reader::{CellValue, RawRow, normalize_header_key};
use crate::excel::style::{
    BORDER_HAIRLINE, FILL_ERR_HEADER, FILL_WHITE, FMT_INT, FMT_TEXT, FONT_NAME, GUIDE_TBL_HDR_BG,
    HERO_BG, TAB_ERROR, TAB_GUIDE, TEXT_BODY, TEXT_DARK, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_REQ_CRIMSON, configure_data_sheet_page, configure_summary_sheet_page, data_cell_format,
    error_cell_format, guide_body_format, guide_table_header_format, hero_subtitle_format,
    hero_title_format, internal_sheet_url, link_format, section_heading_format,
    table_header_format,
};

/// Header of the trailing diagnostic column appended to `failed_rows.xlsx`.
pub const ERROR_COLUMN_HEADER: &str = "Lỗi / Ghi chú";

/// Default workbook file name inside a run directory.
pub use nexa_platform::storage::FAILED_ROWS_FILENAME;

const MAX_SUMMARY_DETAIL_ROWS: usize = 200;
const IDENTIFIER_CANDIDATE_HEADERS: &[&str] = &[
    "Mã định danh",
    "Số CCCD/Mã định danh công dân*",
    "Số CCCD / Mã định danh",
    "CCCD / Mã BHYT",
    "Mã BHYT",
    "identifier",
    "Identifier",
];

/// Input pair linking a failed [`RawRow`] to its human-readable diagnostic note.
#[derive(Debug, Clone)]
pub struct FailedRowEntry<'a> {
    pub raw_row: &'a RawRow,
    pub diagnostic: String,
}

/// Options controlling sheet placement and header offset in `failed_rows.xlsx`.
#[derive(Debug, Clone, Copy, Default)]
pub struct FailedRowsOptions<'a> {
    pub data_sheet_name: Option<&'a str>,
    pub header_row: usize,
    pub brand_label: Option<&'a str>,
}

fn collect_ordered_headers<'a>(entries: &[FailedRowEntry<'a>]) -> Vec<&'a str> {
    // Headers usually recur in all three collections and across every failed row.
    // Borrow their names while preserving first appearance, even for sparse rows.
    let mut seen = HashSet::new();
    let mut headers = Vec::new();
    for entry in entries {
        let row = entry.raw_row;
        for (index, name) in row
            .headers
            .iter()
            .enumerate()
            .chain(row.raw.keys().enumerate())
            .chain(row.raw_strings.keys().enumerate())
        {
            let name = name.as_str();
            // Rows from one sheet normally have the same columns in the same order.
            if headers.get(index).copied() == Some(name) {
                continue;
            }
            if name != ERROR_COLUMN_HEADER && seen.insert(name) {
                headers.push(name);
            }
        }
    }
    headers
}

struct CellFormats {
    base: Format,
    num: Format,
    text: Format,
    date: Format,
}

fn write_raw_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    raw_row: &RawRow,
    header: &str,
    fmts: &CellFormats,
) -> Result<usize, XlsxError> {
    if let Some(cell) = raw_row.raw.get(header) {
        match cell {
            CellValue::Empty => {
                ws.write_blank(row, col, &fmts.base)?;
                return Ok(0);
            }
            CellValue::String(s) => {
                ws.write_string_with_format(row, col, s, &fmts.text)?;
                return Ok(s.chars().count());
            }
            CellValue::Int(i) => {
                ws.write_number_with_format(row, col, *i as f64, &fmts.num)?;
                return Ok(i.to_string().len());
            }
            CellValue::Float(f) => {
                ws.write_number_with_format(row, col, *f, &fmts.num)?;
                return Ok(f.to_string().len());
            }
            CellValue::Bool(b) => {
                ws.write_boolean_with_format(row, col, *b, &fmts.num)?;
                return Ok(5);
            }
            CellValue::DateTime(dt) => {
                let d = dt.date();
                let t = dt.time();
                use chrono::{Datelike, Timelike};
                if (1900..=9999).contains(&d.year())
                    && let Ok(edt) =
                        ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)
                            .and_then(|base| {
                                base.and_hms(t.hour() as u16, t.minute() as u8, t.second() as u8)
                            })
                {
                    ws.write_datetime_with_format(row, col, &edt, &fmts.date)?;
                    return Ok(19);
                }
                let text = dt.format("%Y-%m-%d %H:%M:%S").to_string();
                ws.write_string_with_format(row, col, &text, &fmts.text)?;
                return Ok(text.chars().count());
            }
        }
    }

    if let Some(s) = raw_row.raw_strings.get(header)
        && !s.is_empty()
    {
        ws.write_string_with_format(row, col, s, &fmts.text)?;
        return Ok(s.chars().count());
    }

    ws.write_blank(row, col, &fmts.base)?;
    Ok(0)
}

fn wrapped_row_height(text: &str, chars_per_line: usize) -> f64 {
    let explicit_lines = text.split('\n').map(|line| {
        let count = line.chars().count();
        count.div_ceil(chars_per_line.max(1)).max(1)
    });
    let total_lines: usize = explicit_lines.sum::<usize>().max(1);
    if total_lines <= 1 {
        21.0
    } else {
        ((total_lines as f64) * 14.5 + 6.5).clamp(21.0, 120.0)
    }
}

fn summary_cell_format(align: FormatAlign, num_fmt: Option<&str>, color: u32) -> Format {
    let mut fmt = Format::new()
        .set_font_name(FONT_NAME)
        .set_font_size(10.0)
        .set_font_color(Color::RGB(color))
        .set_background_color(Color::RGB(FILL_WHITE))
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(Color::RGB(BORDER_HAIRLINE))
        .set_align(align)
        .set_align(FormatAlign::VerticalCenter);
    if let Some(nf) = num_fmt {
        fmt = fmt.set_num_format(nf);
    }
    fmt
}

fn extract_identifier_label(raw_row: &RawRow) -> String {
    for candidate in IDENTIFIER_CANDIDATE_HEADERS {
        if let Some(val) = raw_row.cell_str(candidate) {
            return val.to_string();
        }
        let norm_candidate = normalize_header_key(candidate);
        if let Some(val) = raw_row.raw_strings.iter().find_map(|(header, value)| {
            let trimmed = value.trim();
            (!trimmed.is_empty() && normalize_header_key(header) == norm_candidate)
                .then_some(trimmed)
        }) {
            return val.to_string();
        }
    }
    format!("Dòng gốc {}", raw_row.row_index)
}

struct ErrorSummaryContext<'a> {
    failed_rows: &'a [FailedRowEntry<'a>],
    sorted_indices: &'a [usize],
    orig_col_count: usize,
    data_sheet_name: &'a str,
    summary_sheet_name: &'a str,
    first_data_excel_row: usize,
    brand_label: Option<&'a str>,
}

fn build_error_summary_sheet(
    wb: &mut Workbook,
    ctx: &ErrorSummaryContext<'_>,
) -> Result<(), XlsxError> {
    let failed_rows = ctx.failed_rows;
    let sorted_indices = ctx.sorted_indices;
    let orig_col_count = ctx.orig_col_count;
    let data_sheet_name = ctx.data_sheet_name;
    let summary_sheet_name = ctx.summary_sheet_name;
    let first_data_excel_row = ctx.first_data_excel_row;
    let brand_label = ctx.brand_label;
    let ws = wb.add_worksheet();
    ws.set_name(summary_sheet_name)?;
    configure_summary_sheet_page(ws, TAB_GUIDE);

    for (col, width) in [3.0_f64, 14.0, 22.0, 48.0, 18.0].into_iter().enumerate() {
        ws.set_column_width(col as u16, width)?;
    }

    let total_failed = sorted_indices.len();

    // Hero banner B2:E2 and subtitle bar B3:E3
    ws.set_row_height(1, 28.0)?;
    ws.set_row_height(2, 22.0)?;
    let fmt_hero = hero_title_format(TAB_ERROR);
    let fmt_sub = hero_subtitle_format();
    let hero_title = match brand_label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(label) => format!("TỔNG HỢP DÒNG LỖI — {}", label.to_uppercase()),
        None => "TỔNG HỢP DÒNG LỖI".to_string(),
    };
    ws.merge_range(1, 1, 1, 4, &hero_title, &fmt_hero)?;
    ws.merge_range(
        2,
        1,
        2,
        4,
        &format!("Tổng số dòng lỗi: {total_failed}  ·  Số cột dữ liệu gốc: {orig_col_count}"),
        &fmt_sub,
    )?;

    let fmt_sec = section_heading_format();
    let fmt_hdr_center = guide_table_header_format(FormatAlign::Center);
    let fmt_hdr_left = guide_table_header_format(FormatAlign::Left);
    let fmt_body = guide_body_format();
    let fmt_stt = summary_cell_format(FormatAlign::Center, Some(FMT_INT), TEXT_DARK);
    let fmt_count = summary_cell_format(FormatAlign::Center, Some("#,##0"), TEXT_DARK);
    let fmt_pct = summary_cell_format(FormatAlign::Center, Some("0.0%"), TEXT_BODY);
    let fmt_ident = summary_cell_format(FormatAlign::Left, Some(FMT_TEXT), TEXT_DARK).set_indent(1);
    let fmt_link = link_format(FormatAlign::Center, true);

    // Table 1: Phân loại lỗi
    let mut row: u32 = 4;
    ws.set_row_height(row, 24.0)?;
    ws.merge_range(row, 1, row, 4, "1. Phân loại lỗi", &fmt_sec)?;
    row += 1;

    ws.set_row_height(row, 24.0)?;
    ws.write_string_with_format(row, 1, "STT", &fmt_hdr_center)?;
    ws.write_string_with_format(row, 2, "Nội dung lỗi", &fmt_hdr_left)?;
    ws.write_string_with_format(row, 3, "Số dòng", &fmt_hdr_center)?;
    ws.write_string_with_format(row, 4, "Tỷ lệ", &fmt_hdr_center)?;
    row += 1;

    let mut freq_map: HashMap<&str, usize> = HashMap::new();
    for &idx in sorted_indices {
        *freq_map
            .entry(failed_rows[idx].diagnostic.as_str())
            .or_insert(0) += 1;
    }
    let mut grouped: Vec<(&str, usize)> = freq_map.into_iter().collect();
    grouped.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

    for (i, (msg, count)) in grouped.iter().enumerate() {
        let ratio = if total_failed == 0 {
            0.0
        } else {
            (*count as f64) / (total_failed as f64)
        };
        ws.set_row_height(row, wrapped_row_height(msg, 20))?;
        ws.write_number_with_format(row, 1, (i + 1) as f64, &fmt_stt)?;
        ws.write_string_with_format(row, 2, *msg, &fmt_body)?;
        ws.write_number_with_format(row, 3, *count as f64, &fmt_count)?;
        ws.write_number_with_format(row, 4, ratio, &fmt_pct)?;
        row += 1;
    }

    // Spacer + Table 2: Chi tiết dòng lỗi — bấm để mở dòng
    row += 1;
    ws.set_row_height(row, 24.0)?;
    ws.merge_range(
        row,
        1,
        row,
        4,
        "2. Chi tiết dòng lỗi — bấm để mở dòng",
        &fmt_sec,
    )?;
    row += 1;

    ws.set_row_height(row, 24.0)?;
    ws.write_string_with_format(row, 1, "Dòng (Sheet 1)", &fmt_hdr_center)?;
    ws.write_string_with_format(row, 2, "Mã định danh", &fmt_hdr_left)?;
    ws.write_string_with_format(row, 3, "Nội dung lỗi", &fmt_hdr_left)?;
    ws.write_string_with_format(row, 4, "Mở dòng", &fmt_hdr_center)?;
    row += 1;

    for (idx, &entry_idx) in sorted_indices
        .iter()
        .take(MAX_SUMMARY_DETAIL_ROWS)
        .enumerate()
    {
        let entry = &failed_rows[entry_idx];
        let excel_row = first_data_excel_row + idx;
        let ident = extract_identifier_label(entry.raw_row);
        let url = internal_sheet_url(
            data_sheet_name,
            &format!("A{excel_row}"),
            &format!("Dòng {excel_row} →"),
            &format!("Mở dòng lỗi tương ứng trong sheet {data_sheet_name}"),
        );

        ws.set_row_height(row, wrapped_row_height(&entry.diagnostic, 45))?;
        ws.write_number_with_format(row, 1, excel_row as f64, &fmt_stt)?;
        ws.write_string_with_format(row, 2, &ident, &fmt_ident)?;
        ws.write_string_with_format(row, 3, &entry.diagnostic, &fmt_body)?;
        ws.write_url_with_format(row, 4, &url, &fmt_link)?;
        row += 1;
    }

    if total_failed > MAX_SUMMARY_DETAIL_ROWS {
        let remaining = total_failed - MAX_SUMMARY_DETAIL_ROWS;
        let fmt_note = summary_cell_format(FormatAlign::Left, None, TEXT_MUTED)
            .set_italic()
            .set_indent(1);
        ws.set_row_height(row, 22.0)?;
        ws.merge_range(
            row,
            1,
            row,
            4,
            &format!(
                "… và {remaining} dòng lỗi khác (xem đầy đủ trong sheet \"{data_sheet_name}\")."
            ),
            &fmt_note,
        )?;
    }

    Ok(())
}

/// Write `failed_rows.xlsx` directly to `out_path` containing only failed rows.
///
/// Returns `Ok(None)` without creating a file when `failed_rows` is empty.
pub fn write_failed_rows(
    out_path: &Path,
    failed_rows: &[FailedRowEntry<'_>],
) -> Result<Option<PathBuf>, NexaError> {
    write_failed_rows_with_options(out_path, failed_rows, FailedRowsOptions::default())
}

/// Write `failed_rows.xlsx` directly to `out_path` with custom sheet/header-row options.
///
/// Returns `Ok(None)` without creating a file when `failed_rows` is empty.
pub fn write_failed_rows_with_options(
    out_path: &Path,
    failed_rows: &[FailedRowEntry<'_>],
    options: FailedRowsOptions<'_>,
) -> Result<Option<PathBuf>, NexaError> {
    if failed_rows.is_empty() {
        return Ok(None);
    }

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let headers = collect_ordered_headers(failed_rows);
    let mut sorted_indices: Vec<usize> = (0..failed_rows.len()).collect();
    sorted_indices.sort_by_key(|&i| failed_rows[i].raw_row.row_index);

    let header_row_1based = options.header_row.clamp(1, 64);
    let hdr_row = (header_row_1based - 1) as u32;
    let first_data_excel_row = header_row_1based + 1;

    let mut wb = Workbook::new();
    let default_fmt = Format::new().set_font_name(FONT_NAME).set_font_size(10.0);
    wb.set_default_format(&default_fmt, 20, 64)
        .map_err(|e| NexaError::Excel(format!("Failed to set default workbook format: {e}")))?;
    let ws = wb.add_worksheet();
    let requested_sheet = options
        .data_sheet_name
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let actual_data_sheet = match requested_sheet {
        Some(name) if ws.set_name(name).is_ok() => name,
        _ => {
            ws.set_name("Dữ liệu")
                .map_err(|e| NexaError::Excel(format!("Failed to name failed_rows sheet: {e}")))?;
            "Dữ liệu"
        }
    };
    let summary_sheet_name = if actual_data_sheet.eq_ignore_ascii_case("Tóm tắt lỗi")
        || actual_data_sheet.to_lowercase() == "tóm tắt lỗi"
    {
        "Tóm tắt lỗi (2)"
    } else {
        "Tóm tắt lỗi"
    };

    configure_data_sheet_page(ws, TAB_ERROR, hdr_row, hdr_row)
        .map_err(|e| NexaError::Excel(format!("Failed to configure failed_rows page: {e}")))?;

    let fmt_data_hdr = table_header_format(GUIDE_TBL_HDR_BG, TEXT_PRIMARY, HERO_BG);
    let fmt_err_hdr = table_header_format(FILL_ERR_HEADER, TEXT_REQ_CRIMSON, TEXT_REQ_CRIMSON);

    let cell_fmts = CellFormats {
        base: data_cell_format(None, FormatAlign::Left, false, false, false),
        num: data_cell_format(None, FormatAlign::Center, false, false, false),
        text: data_cell_format(Some(FMT_TEXT), FormatAlign::Left, false, false, false),
        date: data_cell_format(
            Some("dd/mm/yyyy hh:mm:ss"),
            FormatAlign::Center,
            false,
            false,
            false,
        ),
    };
    let fmt_err_cell = error_cell_format().set_align(FormatAlign::Top);

    let mut col_widths: Vec<usize> = headers.iter().map(|h| h.chars().count() + 4).collect();
    let mut err_col_width = ERROR_COLUMN_HEADER.chars().count() + 4;

    // Leave leading rows 0..hdr_row genuinely empty: `reader::row_at_1based` offsets
    // by `range.start()`, and keeping those rows empty prevents `resolve_headers_at_row`
    // from treating them as section/subgroup headers when `header_row >= 3`.

    ws.set_row_height(hdr_row, 28.0)
        .map_err(|e| NexaError::Excel(format!("Failed to set header row height: {e}")))?;
    for (c_idx, &h) in headers.iter().enumerate() {
        ws.write_string_with_format(hdr_row, c_idx as u16, h, &fmt_data_hdr)
            .map_err(|e| NexaError::Excel(format!("Failed to write header: {e}")))?;
    }
    let err_col = headers.len() as u16;
    ws.write_string_with_format(hdr_row, err_col, ERROR_COLUMN_HEADER, &fmt_err_hdr)
        .map_err(|e| NexaError::Excel(format!("Failed to write error column header: {e}")))?;

    for (row_offset, &entry_idx) in sorted_indices.iter().enumerate() {
        let row = hdr_row + 1 + row_offset as u32;
        let entry = &failed_rows[entry_idx];
        ws.set_row_height(row, wrapped_row_height(&entry.diagnostic, 55))
            .map_err(|e| NexaError::Excel(format!("Failed to set failed row height: {e}")))?;

        for (c_idx, header) in headers.iter().enumerate() {
            let len = write_raw_cell(ws, row, c_idx as u16, entry.raw_row, header, &cell_fmts)
                .map_err(|e| NexaError::Excel(format!("Failed to write failed row cell: {e}")))?;
            col_widths[c_idx] = col_widths[c_idx].max(len + 2);
        }

        ws.write_string_with_format(row, err_col, &entry.diagnostic, &fmt_err_cell)
            .map_err(|e| NexaError::Excel(format!("Failed to write diagnostic cell: {e}")))?;
        err_col_width = err_col_width.max(entry.diagnostic.chars().count() + 2);
    }

    for (c_idx, w) in col_widths.iter().enumerate() {
        ws.set_column_width(c_idx as u16, (*w).clamp(12, 42) as f64)
            .map_err(|e| NexaError::Excel(format!("Failed to set column width: {e}")))?;
    }
    ws.set_column_width(err_col, err_col_width.clamp(36, 65) as f64)
        .map_err(|e| NexaError::Excel(format!("Failed to set error column width: {e}")))?;

    let freeze_col = if headers.len() >= 2 { 1 } else { 0 };
    ws.set_freeze_panes(hdr_row + 1, freeze_col)
        .map_err(|e| NexaError::Excel(format!("Failed to freeze panes: {e}")))?;
    ws.autofilter(hdr_row, 0, hdr_row, err_col)
        .map_err(|e| NexaError::Excel(format!("Failed to enable autofilter: {e}")))?;

    build_error_summary_sheet(
        &mut wb,
        &ErrorSummaryContext {
            failed_rows,
            sorted_indices: &sorted_indices,
            orig_col_count: headers.len(),
            data_sheet_name: actual_data_sheet,
            summary_sheet_name,
            first_data_excel_row,
            brand_label: options.brand_label,
        },
    )
    .map_err(|e| NexaError::Excel(format!("Failed to build error summary sheet: {e}")))?;

    wb.save(out_path).map_err(|e| {
        NexaError::Excel(format!(
            "Failed to save failed_rows workbook {}: {e}",
            out_path.display()
        ))
    })?;

    Ok(Some(out_path.to_path_buf()))
}

/// Write `<run_dir>/failed_rows.xlsx` containing only failed rows.
///
/// Returns `Ok(None)` without creating a file when `failed_rows` is empty.
pub fn write_failed_rows_in_dir(
    run_dir: &Path,
    failed_rows: &[FailedRowEntry<'_>],
) -> Result<Option<PathBuf>, NexaError> {
    write_failed_rows_in_dir_with_options(run_dir, failed_rows, FailedRowsOptions::default())
}

/// Write `<run_dir>/failed_rows.xlsx` with custom sheet/header-row options.
///
/// Returns `Ok(None)` without creating a file when `failed_rows` is empty.
pub fn write_failed_rows_in_dir_with_options(
    run_dir: &Path,
    failed_rows: &[FailedRowEntry<'_>],
    options: FailedRowsOptions<'_>,
) -> Result<Option<PathBuf>, NexaError> {
    write_failed_rows_with_options(&run_dir.join(FAILED_ROWS_FILENAME), failed_rows, options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::{Data, Reader, open_workbook_auto};
    use indexmap::IndexMap;
    use tempfile::tempdir;

    #[test]
    fn sparse_failed_rows_merge_all_header_sources_in_first_seen_order() {
        let mut first = RawRow::new(
            9,
            vec![
                "B".into(),
                ERROR_COLUMN_HEADER.into(),
                "A".into(),
                "B".into(),
            ],
            IndexMap::from([
                ("A".into(), CellValue::Int(1)),
                ("C".into(), CellValue::Int(2)),
            ]),
        );
        first.raw_strings.insert("D".into(), "text".into());
        let second = RawRow::from_strings(
            3,
            IndexMap::from([
                ("C".into(), "other".into()),
                ("E".into(), "last".into()),
                (ERROR_COLUMN_HEADER.into(), "old diagnostic".into()),
            ]),
        );
        let entries = [&first, &second].map(|raw_row| FailedRowEntry {
            raw_row,
            diagnostic: "new diagnostic".into(),
        });
        assert_eq!(collect_ordered_headers(&entries), ["B", "A", "C", "D", "E"]);
    }

    #[test]
    fn identifier_alias_lookup_skips_blanks_and_respects_candidate_order() {
        let row = RawRow::from_strings(
            9,
            IndexMap::from([
                ("Mã định danh".into(), "  ".into()),
                ("identifier".into(), "later candidate".into()),
                ("MÃ  ĐỊNH DANH".into(), " 001 ".into()),
                ("Mã\tđịnh danh".into(), "002".into()),
            ]),
        );
        assert_eq!(extract_identifier_label(&row), "001");
    }

    #[test]
    fn failed_rows_creates_summary_sheet_with_grouped_counts_and_jump_links() {
        let dir = tempdir().unwrap();
        let headers = vec!["Mã định danh".to_string(), "Mạch".to_string()];

        let mut r2 = IndexMap::new();
        r2.insert("Mã định danh".into(), CellValue::String("001".into()));
        r2.insert("Mạch".into(), CellValue::String("bad".into()));
        let raw2 = RawRow::new(2, headers.clone(), r2);

        let mut r3 = IndexMap::new();
        r3.insert("Mã định danh".into(), CellValue::String("002".into()));
        r3.insert("Mạch".into(), CellValue::Int(80));
        let raw3 = RawRow::new(3, headers.clone(), r3);

        let mut r4 = IndexMap::new();
        r4.insert("Mã định danh".into(), CellValue::String("003".into()));
        r4.insert("Mạch".into(), CellValue::String("xyz".into()));
        let raw4 = RawRow::new(4, headers, r4);

        let entries = vec![
            FailedRowEntry {
                raw_row: &raw4,
                diagnostic: "Lỗi parse".to_string(),
            },
            FailedRowEntry {
                raw_row: &raw2,
                diagnostic: "Lỗi parse".to_string(),
            },
            FailedRowEntry {
                raw_row: &raw3,
                diagnostic: "Không tìm thấy bệnh nhân".to_string(),
            },
        ];

        let path = write_failed_rows_in_dir(dir.path(), &entries)
            .unwrap()
            .unwrap();
        let mut wb = open_workbook_auto(&path).unwrap();
        assert_eq!(
            wb.sheet_names(),
            &["Dữ liệu".to_string(), "Tóm tắt lỗi".to_string()]
        );

        let summary = wb.worksheet_range("Tóm tắt lỗi").unwrap();
        let text: Vec<String> = summary
            .rows()
            .flat_map(|r| r.iter().map(|c| c.to_string()))
            .collect();
        assert!(text.iter().any(|s| s == "TỔNG HỢP DÒNG LỖI"));
        assert!(text.iter().any(|s| s.contains("Tổng số dòng lỗi: 3")));
        assert!(text.iter().any(|s| s == "Lỗi parse"));
        assert!(text.iter().any(|s| s == "Dòng 2 →"));
        assert!(text.iter().any(|s| s == "Dòng 4 →"));

        // Table 1 sorted descending: "Lỗi parse" (count 2) before "Không tìm thấy bệnh nhân" (count 1)
        let parse_row = summary
            .rows()
            .find(|r| {
                r.iter()
                    .any(|c| matches!(c, Data::String(s) if s == "Lỗi parse"))
            })
            .unwrap();
        assert!(parse_row.contains(&Data::Float(2.0)));
    }

    fn test_mapping(sheet: Option<&str>, header_row: usize) -> crate::mapping::MappingConfig {
        use crate::mapping::{ColumnSpec, ColumnType, IdentifierSpec, MappingConfig};

        let mut columns = IndexMap::new();
        columns.insert(
            "Mã định danh".to_string(),
            ColumnSpec {
                target: "medicalIdentifierCode".to_string(),
                col_type: ColumnType::Str,
                required: true,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: None,
                options: Vec::new(),
                strict: None,
            },
        );
        columns.insert(
            "Mạch".to_string(),
            ColumnSpec {
                target: "pulse".to_string(),
                col_type: ColumnType::Int,
                required: false,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: None,
                options: Vec::new(),
                strict: None,
            },
        );
        MappingConfig {
            sheet: sheet.map(str::to_string),
            header_row,
            identifier: IdentifierSpec {
                column: "Mã định danh".to_string(),
            },
            columns,
            computed: Default::default(),
            search: Default::default(),
            defaults: Default::default(),
        }
    }

    #[test]
    fn failed_rows_preserves_custom_sheet_and_header_row_and_reloads_cleanly() {
        let dir = tempdir().unwrap();
        let headers = vec!["Mã định danh".to_string(), "Mạch".to_string()];

        let mut r5 = IndexMap::new();
        r5.insert("Mã định danh".into(), CellValue::String("001".into()));
        r5.insert("Mạch".into(), CellValue::String("bad".into()));
        let raw5 = RawRow::new(5, headers.clone(), r5);

        let mut r7 = IndexMap::new();
        r7.insert("Mã định danh".into(), CellValue::String("002".into()));
        r7.insert("Mạch".into(), CellValue::Int(80));
        let raw7 = RawRow::new(7, headers, r7);

        let entries = vec![
            FailedRowEntry {
                raw_row: &raw5,
                diagnostic: "Lỗi 1".to_string(),
            },
            FailedRowEntry {
                raw_row: &raw7,
                diagnostic: "Lỗi 2".to_string(),
            },
        ];

        let out_path = dir.path().join("failed_rows.xlsx");
        write_failed_rows_with_options(
            &out_path,
            &entries,
            FailedRowsOptions {
                data_sheet_name: Some("Danh sách KSK"),
                header_row: 3,
                brand_label: None,
            },
        )
        .unwrap()
        .unwrap();

        let mut wb = open_workbook_auto(&out_path).unwrap();
        assert_eq!(
            wb.sheet_names(),
            &["Danh sách KSK".to_string(), "Tóm tắt lỗi".to_string()]
        );
        let data_range = wb.worksheet_range("Danh sách KSK").unwrap();
        assert_eq!(data_range.start(), Some((2, 0)));

        let summary = wb.worksheet_range("Tóm tắt lỗi").unwrap();
        let text: Vec<String> = summary
            .rows()
            .flat_map(|r| r.iter().map(|c| c.to_string()))
            .collect();
        assert!(text.iter().any(|s| s == "Dòng 4 →"));
        assert!(text.iter().any(|s| s == "Dòng 5 →"));

        for header_row in [3, 1] {
            let mapping = test_mapping(Some("Danh sách KSK"), header_row);
            let reloaded =
                crate::excel::reader::read_rows::<fn(_)>(&out_path, &mapping, None).unwrap();
            assert_eq!(reloaded.len(), 2, "header_row={header_row}");
            assert_eq!(reloaded[0].row_index, 4);
            assert_eq!(reloaded[0].cell_str("Mã định danh"), Some("001"));
            assert_eq!(reloaded[0].cell_str("Mạch"), Some("bad"));
            assert_eq!(reloaded[0].cell_str(ERROR_COLUMN_HEADER), Some("Lỗi 1"));
            assert_eq!(reloaded[1].row_index, 5);
            assert_eq!(reloaded[1].cell_str("Mã định danh"), Some("002"));
            assert_eq!(reloaded[1].cell_str("Mạch"), Some("80"));
        }
    }

    #[test]
    fn failed_rows_handles_summary_sheet_name_collision_and_invalid_sheet_fallback() {
        let dir = tempdir().unwrap();
        let headers = vec!["Mã định danh".to_string(), "Mạch".to_string()];

        let mut r2 = IndexMap::new();
        r2.insert("Mã định danh".into(), CellValue::String("001".into()));
        r2.insert("Mạch".into(), CellValue::Int(75));
        let raw2 = RawRow::new(2, headers, r2);
        let entries = vec![FailedRowEntry {
            raw_row: &raw2,
            diagnostic: "Lỗi".to_string(),
        }];

        let collision_path = dir.path().join("collision.xlsx");
        write_failed_rows_with_options(
            &collision_path,
            &entries,
            FailedRowsOptions {
                data_sheet_name: Some("Tóm tắt lỗi"),
                header_row: 1,
                brand_label: None,
            },
        )
        .unwrap()
        .unwrap();
        let wb = open_workbook_auto(&collision_path).unwrap();
        assert_eq!(
            wb.sheet_names(),
            &["Tóm tắt lỗi".to_string(), "Tóm tắt lỗi (2)".to_string()]
        );

        let mapping = test_mapping(Some("Tóm tắt lỗi"), 1);
        let reloaded =
            crate::excel::reader::read_rows::<fn(_)>(&collision_path, &mapping, None).unwrap();
        assert_eq!(reloaded.len(), 1);
        assert_eq!(reloaded[0].cell_str("Mã định danh"), Some("001"));

        let fallback_path = dir.path().join("fallback.xlsx");
        write_failed_rows_with_options(
            &fallback_path,
            &entries,
            FailedRowsOptions {
                data_sheet_name: Some("Bad:Sheet*Name"),
                header_row: 1,
                brand_label: None,
            },
        )
        .unwrap()
        .unwrap();
        let wb_fallback = open_workbook_auto(&fallback_path).unwrap();
        assert_eq!(
            wb_fallback.sheet_names(),
            &["Dữ liệu".to_string(), "Tóm tắt lỗi".to_string()]
        );
    }

    #[test]
    fn failed_rows_summary_title_renders_explicit_brand_label() {
        let dir = tempdir().unwrap();
        let headers = vec!["Mã định danh".to_string(), "Mạch".to_string()];

        let mut r2 = IndexMap::new();
        r2.insert("Mã định danh".into(), CellValue::String("001".into()));
        r2.insert("Mạch".into(), CellValue::String("bad".into()));
        let raw2 = RawRow::new(2, headers, r2);
        let entries = vec![FailedRowEntry {
            raw_row: &raw2,
            diagnostic: "Lỗi parse".to_string(),
        }];

        let out_path = dir.path().join("branded_failed_rows.xlsx");
        write_failed_rows_with_options(
            &out_path,
            &entries,
            FailedRowsOptions {
                data_sheet_name: None,
                header_row: 1,
                brand_label: Some("DEMO"),
            },
        )
        .unwrap()
        .unwrap();

        let mut wb = open_workbook_auto(&out_path).unwrap();
        let summary = wb.worksheet_range("Tóm tắt lỗi").unwrap();
        let text: Vec<String> = summary
            .rows()
            .flat_map(|r| r.iter().map(|c| c.to_string()))
            .collect();
        assert!(text.iter().any(|s| s == "TỔNG HỢP DÒNG LỖI — DEMO"));
    }
}
