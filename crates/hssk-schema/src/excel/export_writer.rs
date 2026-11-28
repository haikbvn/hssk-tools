//! Stream selected [`FieldMeta`] columns and JSON rows into `.xlsx` or `.csv`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError};
use serde_json::{Map, Value};

use hssk_platform::errors::HsskError;
use hssk_platform::events::Language;

use crate::schema::{FieldKind, FieldMeta};

const FILL_HEADER: u32 = 0xDDEBF7;
const COLOR_HEADER: u32 = 0x1F4E78;
const COLOR_BORDER_THIN: u32 = 0xBFBFBF;
const COLOR_BORDER_MED: u32 = 0x808080;

/// Supported output formats for [`ExportWriter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Xlsx,
    Csv,
}

impl ExportFormat {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "xlsx" => Some(Self::Xlsx),
            "csv" => Some(Self::Csv),
            _ => None,
        }
    }
}

fn header_label(field: &FieldMeta, language: Language) -> &'static str {
    let preferred = match language {
        Language::Vi => field.label_vi,
        Language::En => field.label_en,
    };
    if preferred.is_empty() {
        field.api_path
    } else {
        preferred
    }
}

fn value_as_csv_string(val: Option<&Value>) -> String {
    match val {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|v| match v {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            })
            .collect::<Vec<_>>()
            .join("; "),
        Some(other) => other.to_string(),
    }
}

fn lookup_field_value<'a>(
    get: impl Fn(&str) -> Option<&'a Value>,
    field: &FieldMeta,
) -> Option<&'a Value> {
    get(field.id).or_else(|| get(field.api_path))
}

struct XlsxExportState {
    workbook: Workbook,
    row_cursor: u32,
    col_widths: Vec<usize>,
    fmt_base: Format,
    fmt_text: Format,
    fmt_money: Format,
}

enum ExportBackend {
    Csv {
        writer: Box<csv::Writer<BufWriter<File>>>,
    },
    Xlsx(Box<XlsxExportState>),
}

/// Streaming exporter writing selected [`FieldMeta`] columns into `.xlsx` or `.csv`.
pub struct ExportWriter {
    out_path: PathBuf,
    fields: Vec<FieldMeta>,
    backend: ExportBackend,
}

impl ExportWriter {
    /// Open a streaming export writer targeting `out_path` in `format`.
    pub fn create(
        out_path: &Path,
        format: ExportFormat,
        fields: Vec<FieldMeta>,
        language: Language,
    ) -> Result<Self, HsskError> {
        if fields.is_empty() {
            return Err(HsskError::Config(
                "ExportWriter requires at least one selected FieldMeta column".to_string(),
            ));
        }

        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let headers: Vec<&'static str> = fields.iter().map(|f| header_label(f, language)).collect();

        let backend = match format {
            ExportFormat::Csv => {
                let mut file = BufWriter::new(File::create(out_path)?);
                file.write_all(b"\xEF\xBB\xBF")?; // UTF-8 BOM for Excel CSV compatibility
                let mut writer = csv::WriterBuilder::new()
                    .terminator(csv::Terminator::CRLF)
                    .from_writer(file);
                writer.write_record(&headers).map_err(csv_to_io)?;
                ExportBackend::Csv {
                    writer: Box::new(writer),
                }
            }
            ExportFormat::Xlsx => {
                let mut workbook = Workbook::new();
                let ws = workbook.add_worksheet();
                ws.set_name("Export").map_err(xlsx_err)?;

                let fmt_hdr = Format::new()
                    .set_bold()
                    .set_font_size(11)
                    .set_font_color(Color::RGB(COLOR_HEADER))
                    .set_background_color(Color::RGB(FILL_HEADER))
                    .set_border(FormatBorder::Thin)
                    .set_border_color(Color::RGB(COLOR_BORDER_THIN))
                    .set_border_bottom(FormatBorder::Medium)
                    .set_border_bottom_color(Color::RGB(COLOR_BORDER_MED))
                    .set_align(FormatAlign::Center)
                    .set_align(FormatAlign::VerticalCenter)
                    .set_text_wrap();

                let mut col_widths = Vec::with_capacity(headers.len());
                for (idx, h) in headers.iter().enumerate() {
                    ws.write_string_with_format(0, idx as u16, *h, &fmt_hdr)
                        .map_err(xlsx_err)?;
                    col_widths.push(h.chars().count() + 4);
                }
                ws.set_freeze_panes(1, 0).map_err(xlsx_err)?;
                ws.autofilter(0, 0, 0, (headers.len() - 1) as u16)
                    .map_err(xlsx_err)?;

                let fmt_base = Format::new()
                    .set_font_size(11)
                    .set_border(FormatBorder::Thin)
                    .set_border_color(Color::RGB(COLOR_BORDER_THIN));
                let fmt_text = Format::new()
                    .set_font_size(11)
                    .set_num_format("@")
                    .set_border(FormatBorder::Thin)
                    .set_border_color(Color::RGB(COLOR_BORDER_THIN));
                let fmt_money = Format::new()
                    .set_font_size(11)
                    .set_num_format("#,##0")
                    .set_border(FormatBorder::Thin)
                    .set_border_color(Color::RGB(COLOR_BORDER_THIN));

                ExportBackend::Xlsx(Box::new(XlsxExportState {
                    workbook,
                    row_cursor: 1,
                    col_widths,
                    fmt_base,
                    fmt_text,
                    fmt_money,
                }))
            }
        };

        Ok(Self {
            out_path: out_path.to_path_buf(),
            fields,
            backend,
        })
    }

    /// Stream one row keyed by `field.id` or `field.api_path`.
    pub fn write_row(&mut self, row: &BTreeMap<String, Value>) -> Result<(), HsskError> {
        self.write_lookup(|k| row.get(k))
    }

    /// Stream one JSON object row keyed by `field.id` or `field.api_path`.
    pub fn write_json_row(&mut self, row: &Map<String, Value>) -> Result<(), HsskError> {
        self.write_lookup(|k| row.get(k))
    }

    /// Stream an iterator of rows, returning the count written.
    pub fn write_rows<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a BTreeMap<String, Value>>,
    ) -> Result<usize, HsskError> {
        let mut count = 0usize;
        for row in rows {
            self.write_row(row)?;
            count += 1;
        }
        Ok(count)
    }

    fn write_lookup<'a>(
        &mut self,
        get: impl Fn(&str) -> Option<&'a Value>,
    ) -> Result<(), HsskError> {
        match &mut self.backend {
            ExportBackend::Csv { writer } => {
                let record: Vec<String> = self
                    .fields
                    .iter()
                    .map(|f| value_as_csv_string(lookup_field_value(&get, f)))
                    .collect();
                writer.write_record(&record).map_err(csv_to_io)?;
            }
            ExportBackend::Xlsx(state) => {
                let ws = state.workbook.worksheet_from_index(0).map_err(xlsx_err)?;
                let row_idx = state.row_cursor;
                for (c_idx, field) in self.fields.iter().enumerate() {
                    let val = lookup_field_value(&get, field);
                    let len = write_xlsx_cell(
                        ws,
                        row_idx,
                        c_idx as u16,
                        field,
                        val,
                        &state.fmt_base,
                        &state.fmt_text,
                        &state.fmt_money,
                    )
                    .map_err(xlsx_err)?;
                    state.col_widths[c_idx] = state.col_widths[c_idx].max(len + 2);
                }
                state.row_cursor += 1;
            }
        }
        Ok(())
    }

    /// Flush and finalize the output file on disk.
    pub fn finish(self) -> Result<PathBuf, HsskError> {
        match self.backend {
            ExportBackend::Csv { mut writer } => {
                writer.flush()?;
            }
            ExportBackend::Xlsx(mut state) => {
                let ws = state.workbook.worksheet_from_index(0).map_err(xlsx_err)?;
                for (c_idx, w) in state.col_widths.iter().enumerate() {
                    ws.set_column_width(c_idx as u16, (*w).clamp(12, 45) as f64)
                        .map_err(xlsx_err)?;
                }
                state.workbook.save(&self.out_path).map_err(xlsx_err)?;
            }
        }
        Ok(self.out_path)
    }
}

#[allow(clippy::too_many_arguments)]
fn write_xlsx_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    field: &FieldMeta,
    val: Option<&Value>,
    fmt_base: &Format,
    fmt_text: &Format,
    fmt_money: &Format,
) -> Result<usize, XlsxError> {
    let is_money = field.is_money || field.kind == FieldKind::Money;
    match val {
        None | Some(Value::Null) => {
            ws.write_blank(row, col, fmt_base)?;
            Ok(0)
        }
        Some(Value::String(s)) => {
            ws.write_string_with_format(row, col, s, fmt_text)?;
            Ok(s.chars().count())
        }
        Some(Value::Number(n)) => {
            let fmt = if is_money { fmt_money } else { fmt_base };
            if let Some(f) = n.as_f64() {
                ws.write_number_with_format(row, col, f, fmt)?;
                Ok(n.to_string().len())
            } else {
                let s = n.to_string();
                ws.write_string_with_format(row, col, &s, fmt_text)?;
                Ok(s.len())
            }
        }
        Some(Value::Bool(b)) => {
            ws.write_boolean_with_format(row, col, *b, fmt_base)?;
            Ok(5)
        }
        Some(Value::Array(_)) => {
            let joined = value_as_csv_string(val);
            ws.write_string_with_format(row, col, &joined, fmt_text)?;
            Ok(joined.chars().count())
        }
        Some(other) => {
            let s = other.to_string();
            ws.write_string_with_format(row, col, &s, fmt_text)?;
            Ok(s.chars().count())
        }
    }
}

/// Convenience one-shot helper to export `rows` for `fields` to `.xlsx` or `.csv`.
pub fn write_export(
    out_path: &Path,
    format: ExportFormat,
    fields: &[FieldMeta],
    rows: &[BTreeMap<String, Value>],
    language: Language,
) -> Result<PathBuf, HsskError> {
    let mut writer = ExportWriter::create(out_path, format, fields.to_vec(), language)?;
    writer.write_rows(rows)?;
    writer.finish()
}

fn csv_to_io(err: csv::Error) -> HsskError {
    HsskError::Io(io::Error::other(err.to_string()))
}

fn xlsx_err(err: XlsxError) -> HsskError {
    HsskError::Excel(format!("Failed to write export workbook: {err}"))
}
