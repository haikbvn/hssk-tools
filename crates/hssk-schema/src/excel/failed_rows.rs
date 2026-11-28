//! Generate `<run_dir>/failed_rows.xlsx` containing only failed input rows with
//! original column headers, preserved raw cell values, and a styled `"Lỗi / Ghi chú"` column.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use rust_xlsxwriter::{
    Color, ExcelDateTime, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError,
};

use hssk_platform::errors::HsskError;

use crate::excel::reader::{CellValue, RawRow};

/// Header of the trailing diagnostic column appended to `failed_rows.xlsx`.
pub const ERROR_COLUMN_HEADER: &str = "Lỗi / Ghi chú";

/// Default workbook file name inside a run directory.
pub const FAILED_ROWS_FILENAME: &str = "failed_rows.xlsx";

const FILL_DATA_HEADER: u32 = 0xDDEBF7;
const COLOR_DATA_HEADER: u32 = 0x1F4E78;
const FILL_ERR_HEADER: u32 = 0xFFC7CE;
const COLOR_ERR_HEADER: u32 = 0x9C0006;
const FILL_ERR_CELL: u32 = 0xFFF2F2;
const COLOR_BORDER_THIN: u32 = 0xBFBFBF;
const COLOR_BORDER_MED: u32 = 0x808080;

/// Input pair linking a failed [`RawRow`] to its human-readable diagnostic note.
#[derive(Debug, Clone)]
pub struct FailedRowEntry<'a> {
    pub raw_row: &'a RawRow,
    pub diagnostic: String,
}

fn collect_ordered_headers(entries: &[FailedRowEntry<'_>]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut headers: Vec<String> = Vec::new();
    for entry in entries {
        for h in &entry.raw_row.headers {
            if h != ERROR_COLUMN_HEADER && seen.insert(h.clone()) {
                headers.push(h.clone());
            }
        }
        for k in entry.raw_row.raw.keys() {
            if k != ERROR_COLUMN_HEADER && seen.insert(k.clone()) {
                headers.push(k.clone());
            }
        }
        for k in entry.raw_row.raw_strings.keys() {
            if k != ERROR_COLUMN_HEADER && seen.insert(k.clone()) {
                headers.push(k.clone());
            }
        }
    }
    headers
}

fn header_format(fill_rgb: u32, font_rgb: u32) -> Format {
    Format::new()
        .set_bold()
        .set_font_size(11)
        .set_font_color(Color::RGB(font_rgb))
        .set_background_color(Color::RGB(fill_rgb))
        .set_border_left(FormatBorder::Thin)
        .set_border_left_color(Color::RGB(COLOR_BORDER_THIN))
        .set_border_right(FormatBorder::Thin)
        .set_border_right_color(Color::RGB(COLOR_BORDER_THIN))
        .set_border_top(FormatBorder::Thin)
        .set_border_top_color(Color::RGB(COLOR_BORDER_THIN))
        .set_border_bottom(FormatBorder::Medium)
        .set_border_bottom_color(Color::RGB(COLOR_BORDER_MED))
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

struct CellFormats {
    base: Format,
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
                ws.write_number_with_format(row, col, *i as f64, &fmts.base)?;
                return Ok(i.to_string().len());
            }
            CellValue::Float(f) => {
                ws.write_number_with_format(row, col, *f, &fmts.base)?;
                return Ok(f.to_string().len());
            }
            CellValue::Bool(b) => {
                ws.write_boolean_with_format(row, col, *b, &fmts.base)?;
                return Ok(5);
            }
            CellValue::DateTime(dt) => {
                let d = dt.date();
                let t = dt.time();
                use chrono::{Datelike, Timelike};
                let edt = ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)?
                    .and_hms(t.hour() as u16, t.minute() as u8, t.second() as u8)?;
                ws.write_datetime_with_format(row, col, &edt, &fmts.date)?;
                return Ok(19);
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

/// Write `failed_rows.xlsx` directly to `out_path` containing only failed rows.
///
/// Returns `Ok(None)` without creating a file when `failed_rows` is empty.
pub fn write_failed_rows(
    out_path: &Path,
    failed_rows: &[FailedRowEntry<'_>],
) -> Result<Option<PathBuf>, HsskError> {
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

    let mut wb = Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Dữ liệu")
        .map_err(|e| HsskError::Excel(format!("Failed to name failed_rows sheet: {e}")))?;

    let fmt_data_hdr = header_format(FILL_DATA_HEADER, COLOR_DATA_HEADER);
    let fmt_err_hdr = header_format(FILL_ERR_HEADER, COLOR_ERR_HEADER);

    let cell_fmts = CellFormats {
        base: Format::new()
            .set_font_size(11)
            .set_border(FormatBorder::Thin)
            .set_border_color(Color::RGB(COLOR_BORDER_THIN)),
        text: Format::new()
            .set_font_size(11)
            .set_num_format("@")
            .set_border(FormatBorder::Thin)
            .set_border_color(Color::RGB(COLOR_BORDER_THIN)),
        date: Format::new()
            .set_font_size(11)
            .set_num_format("dd/mm/yyyy hh:mm:ss")
            .set_border(FormatBorder::Thin)
            .set_border_color(Color::RGB(COLOR_BORDER_THIN)),
    };
    let fmt_err_cell = Format::new()
        .set_font_size(11)
        .set_font_color(Color::RGB(COLOR_ERR_HEADER))
        .set_background_color(Color::RGB(FILL_ERR_CELL))
        .set_text_wrap()
        .set_border(FormatBorder::Thin)
        .set_border_color(Color::RGB(COLOR_BORDER_THIN));

    let mut col_widths: Vec<usize> = headers.iter().map(|h| h.chars().count() + 4).collect();
    let mut err_col_width = ERROR_COLUMN_HEADER.chars().count() + 4;

    for (c_idx, h) in headers.iter().enumerate() {
        ws.write_string_with_format(0, c_idx as u16, h, &fmt_data_hdr)
            .map_err(|e| HsskError::Excel(format!("Failed to write header: {e}")))?;
    }
    let err_col = headers.len() as u16;
    ws.write_string_with_format(0, err_col, ERROR_COLUMN_HEADER, &fmt_err_hdr)
        .map_err(|e| HsskError::Excel(format!("Failed to write error column header: {e}")))?;

    for (row_offset, &entry_idx) in sorted_indices.iter().enumerate() {
        let row = (row_offset + 1) as u32;
        let entry = &failed_rows[entry_idx];

        for (c_idx, header) in headers.iter().enumerate() {
            let len = write_raw_cell(ws, row, c_idx as u16, entry.raw_row, header, &cell_fmts)
                .map_err(|e| HsskError::Excel(format!("Failed to write failed row cell: {e}")))?;
            col_widths[c_idx] = col_widths[c_idx].max(len + 2);
        }

        ws.write_string_with_format(row, err_col, &entry.diagnostic, &fmt_err_cell)
            .map_err(|e| HsskError::Excel(format!("Failed to write diagnostic cell: {e}")))?;
        err_col_width = err_col_width.max(entry.diagnostic.chars().count() + 2);
    }

    for (c_idx, w) in col_widths.iter().enumerate() {
        ws.set_column_width(c_idx as u16, (*w).clamp(12, 42) as f64)
            .map_err(|e| HsskError::Excel(format!("Failed to set column width: {e}")))?;
    }
    ws.set_column_width(err_col, err_col_width.clamp(30, 65) as f64)
        .map_err(|e| HsskError::Excel(format!("Failed to set error column width: {e}")))?;

    ws.set_freeze_panes(1, 0)
        .map_err(|e| HsskError::Excel(format!("Failed to freeze panes: {e}")))?;
    ws.autofilter(0, 0, 0, err_col)
        .map_err(|e| HsskError::Excel(format!("Failed to enable autofilter: {e}")))?;

    wb.save(out_path).map_err(|e| {
        HsskError::Excel(format!(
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
) -> Result<Option<PathBuf>, HsskError> {
    write_failed_rows(&run_dir.join(FAILED_ROWS_FILENAME), failed_rows)
}
