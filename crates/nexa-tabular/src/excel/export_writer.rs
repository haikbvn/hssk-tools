//! Stream selected [`FieldMeta`] columns and JSON rows into `.xlsx` or `.csv`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use rust_xlsxwriter::{Format, FormatAlign, Workbook, Worksheet, XlsxError};
use serde_json::{Map, Value};

use nexa_platform::errors::NexaError;
use nexa_platform::events::Language;

use crate::excel::style::{
    FMT_DATETIME, FMT_FLOAT, FMT_INT, FMT_MONEY, FMT_TEXT, FONT_NAME, GUIDE_TBL_HDR_BG, HERO_BG,
    TAB_DATA, TEXT_PRIMARY, configure_data_sheet_page, data_cell_format, table_header_format,
};
use crate::schema::{FieldKind, FieldMeta};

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

/// Neutralize Excel/spreadsheet CSV formula injection (OWASP CSV Injection).
///
/// Prefixes a leading `'` when `cell` starts with `=`, `+`, `@`, `\t`, or `\r`, or when
/// it starts with `-` and is not a plain finite negative number (e.g. `-42.5` stays as-is,
/// while `-1+cmd|...`, `-inf`, `-NaN`, or `---` are prefixed with `'`).
pub fn escape_csv_formula(cell: &str) -> Cow<'_, str> {
    let needs_escape = match cell.as_bytes().first().copied() {
        Some(b'=' | b'+' | b'@' | b'\t' | b'\r') => true,
        Some(b'-') => !cell.parse::<f64>().is_ok_and(f64::is_finite),
        _ => false,
    };
    if needs_escape {
        let mut escaped = String::with_capacity(cell.len() + 1);
        escaped.push('\'');
        escaped.push_str(cell);
        Cow::Owned(escaped)
    } else {
        Cow::Borrowed(cell)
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

fn cell_format_for_field(field: &FieldMeta) -> Format {
    if field.is_money || field.kind == FieldKind::Money {
        data_cell_format(Some(FMT_MONEY), FormatAlign::Right, false, false, false)
    } else {
        match field.kind {
            FieldKind::Integer => {
                data_cell_format(Some(FMT_INT), FormatAlign::Center, false, false, false)
            }
            FieldKind::Float => {
                data_cell_format(Some(FMT_FLOAT), FormatAlign::Center, false, false, false)
            }
            FieldKind::Date => {
                data_cell_format(Some(FMT_DATETIME), FormatAlign::Center, false, false, false)
            }
            FieldKind::Boolean => data_cell_format(None, FormatAlign::Center, false, false, false),
            FieldKind::String => {
                data_cell_format(Some(FMT_TEXT), FormatAlign::Left, false, false, false)
            }
            FieldKind::Money => {
                data_cell_format(Some(FMT_MONEY), FormatAlign::Right, false, false, false)
            }
        }
    }
}

struct XlsxExportState {
    workbook: Workbook,
    row_cursor: u32,
    col_widths: Vec<usize>,
    col_formats: Vec<Format>,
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
    ) -> Result<Self, NexaError> {
        if fields.is_empty() {
            return Err(NexaError::Config(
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
                let default_fmt = Format::new().set_font_name(FONT_NAME).set_font_size(10.0);
                workbook
                    .set_default_format(&default_fmt, 20, 64)
                    .map_err(xlsx_err)?;
                let ws = workbook.add_worksheet();
                ws.set_name("Dữ liệu").map_err(xlsx_err)?;
                configure_data_sheet_page(ws, TAB_DATA, 0, 0).map_err(xlsx_err)?;

                let fmt_hdr = table_header_format(GUIDE_TBL_HDR_BG, TEXT_PRIMARY, HERO_BG);
                ws.set_row_height(0, 28.0).map_err(xlsx_err)?;

                let mut col_widths = Vec::with_capacity(headers.len());
                for (idx, h) in headers.iter().enumerate() {
                    ws.write_string_with_format(0, idx as u16, *h, &fmt_hdr)
                        .map_err(xlsx_err)?;
                    col_widths.push(h.chars().count() + 4);
                }

                let freeze_col = if headers.len() >= 2 { 1 } else { 0 };
                ws.set_freeze_panes(1, freeze_col).map_err(xlsx_err)?;
                ws.autofilter(0, 0, 0, (headers.len() - 1) as u16)
                    .map_err(xlsx_err)?;

                let col_formats: Vec<Format> = fields.iter().map(cell_format_for_field).collect();

                ExportBackend::Xlsx(Box::new(XlsxExportState {
                    workbook,
                    row_cursor: 1,
                    col_widths,
                    col_formats,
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
    pub fn write_row(&mut self, row: &BTreeMap<String, Value>) -> Result<(), NexaError> {
        self.write_lookup(|k| row.get(k))
    }

    /// Stream one JSON object row keyed by `field.id` or `field.api_path`.
    pub fn write_json_row(&mut self, row: &Map<String, Value>) -> Result<(), NexaError> {
        self.write_lookup(|k| row.get(k))
    }

    /// Stream an iterator of rows, returning the count written.
    pub fn write_rows<'a>(
        &mut self,
        rows: impl IntoIterator<Item = &'a BTreeMap<String, Value>>,
    ) -> Result<usize, NexaError> {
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
    ) -> Result<(), NexaError> {
        match &mut self.backend {
            ExportBackend::Csv { writer } => {
                let record: Vec<String> = self
                    .fields
                    .iter()
                    .map(|f| {
                        let raw = value_as_csv_string(lookup_field_value(&get, f));
                        escape_csv_formula(&raw).into_owned()
                    })
                    .collect();
                writer.write_record(&record).map_err(csv_to_io)?;
            }
            ExportBackend::Xlsx(state) => {
                let ws = state.workbook.worksheet_from_index(0).map_err(xlsx_err)?;
                let row_idx = state.row_cursor;
                ws.set_row_height(row_idx, 21.0).map_err(xlsx_err)?;
                for (c_idx, field) in self.fields.iter().enumerate() {
                    let val = lookup_field_value(&get, field);
                    let len =
                        write_xlsx_cell(ws, row_idx, c_idx as u16, val, &state.col_formats[c_idx])
                            .map_err(xlsx_err)?;
                    state.col_widths[c_idx] = state.col_widths[c_idx].max(len + 2);
                }
                state.row_cursor += 1;
            }
        }
        Ok(())
    }

    /// Flush and finalize the output file on disk.
    pub fn finish(self) -> Result<PathBuf, NexaError> {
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

fn write_xlsx_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    val: Option<&Value>,
    fmt: &Format,
) -> Result<usize, XlsxError> {
    match val {
        None | Some(Value::Null) => {
            ws.write_blank(row, col, fmt)?;
            Ok(0)
        }
        Some(Value::String(s)) => {
            ws.write_string_with_format(row, col, s, fmt)?;
            Ok(s.chars().count())
        }
        Some(Value::Number(n)) => {
            if let Some(f) = n.as_f64() {
                ws.write_number_with_format(row, col, f, fmt)?;
                Ok(n.to_string().len())
            } else {
                let s = n.to_string();
                ws.write_string_with_format(row, col, &s, fmt)?;
                Ok(s.len())
            }
        }
        Some(Value::Bool(b)) => {
            ws.write_boolean_with_format(row, col, *b, fmt)?;
            Ok(5)
        }
        Some(Value::Array(_)) => {
            let joined = value_as_csv_string(val);
            ws.write_string_with_format(row, col, &joined, fmt)?;
            Ok(joined.chars().count())
        }
        Some(other) => {
            let s = other.to_string();
            ws.write_string_with_format(row, col, &s, fmt)?;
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
) -> Result<PathBuf, NexaError> {
    let mut writer = ExportWriter::create(out_path, format, fields.to_vec(), language)?;
    writer.write_rows(rows)?;
    writer.finish()
}

fn csv_to_io(err: csv::Error) -> NexaError {
    NexaError::Io(io::Error::other(err.to_string()))
}

fn xlsx_err(err: XlsxError) -> NexaError {
    NexaError::Excel(format!("Failed to write export workbook: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{ExampleVal, ExportSource, FieldDefault, FieldGroup, FieldSection};
    use calamine::{Reader, open_workbook_auto};
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn export_writer_xlsx_uses_du_lieu_sheet_and_typed_columns() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("typed.xlsx");
        let fields = vec![
            FieldMeta {
                id: "code",
                api_path: "code",
                section: FieldSection::Identifier,
                group: FieldGroup::PatientId,
                kind: FieldKind::String,
                default_value: FieldDefault::None,
                is_desc: false,
                is_money: false,
                soft_range: None,
                export_source: ExportSource::ListSummary,
                label_vi: "Mã",
                label_en: "Code",
                hint_vi: "",
                range_label_vi: "",
                examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
            },
            FieldMeta {
                id: "fee",
                api_path: "fee",
                section: FieldSection::RecordInfo,
                group: FieldGroup::Costs,
                kind: FieldKind::Money,
                default_value: FieldDefault::ZeroInt,
                is_desc: false,
                is_money: true,
                soft_range: None,
                export_source: ExportSource::ListSummary,
                label_vi: "Tiền khám",
                label_en: "Fee",
                hint_vi: "",
                range_label_vi: "",
                examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
            },
        ];

        let mut row = BTreeMap::new();
        row.insert("code".to_string(), json!("00123"));
        row.insert("fee".to_string(), json!(150000));

        write_export(&path, ExportFormat::Xlsx, &fields, &[row], Language::Vi).unwrap();
        let wb = open_workbook_auto(&path).unwrap();
        assert_eq!(wb.sheet_names(), &["Dữ liệu".to_string()]);
    }
}
