//! Offline `Mã hồ sơ` (`medicalRecordId`) autofill for Update/Delete Excel workbooks.
//!
//! Matches workbook rows against `StateStore::lookup_record_id(module_id, dedup_key)`
//! without making any network requests, fills ONLY blank `Mã hồ sơ` cells, and writes
//! a separate `<stem>_autofilled.xlsx` (or explicit output path) without ever mutating
//! the input workbook in place.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use calamine::{Data, Reader, open_workbook_auto};
use chrono::{Datelike, Timelike};
use indexmap::IndexMap;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet};
use std::sync::Arc;

use hssk_jobs::operation::BatchMode;
use hssk_modules::traits::ClinicalModule;
use hssk_platform::errors::HsskError;
use hssk_platform::storage::StateStore;
use hssk_schema::excel::coerce::coerce_row;
use hssk_schema::excel::reader::{self, RawRow};
use hssk_schema::mapping::{ColumnSpec, MappingConfig, filter_update_mapping};

use crate::mapping_service::MappingProfileService;

/// Summary returned by [`AutofillService::autofill_workbook`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutofillSummary {
    pub total_rows: usize,
    pub matched: usize,
    pub already_filled: usize,
    pub unmatched: usize,
    pub output_path: PathBuf,
}

/// Derive the default `<stem>_autofilled.xlsx` path next to `input_path`.
pub fn default_autofilled_output_path(input_path: &Path) -> PathBuf {
    let parent = input_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workbook");
    parent.join(format!("{stem}_autofilled.xlsx"))
}

/// Offline `Mã hồ sơ` autofill service backed by [`StateStore`].
#[derive(Clone)]
pub struct AutofillService {
    store: Arc<dyn StateStore>,
    mapping_service: MappingProfileService,
}

impl AutofillService {
    pub fn new(store: Arc<dyn StateStore>, mapping_service: MappingProfileService) -> Self {
        Self {
            store,
            mapping_service,
        }
    }

    pub fn store(&self) -> &Arc<dyn StateStore> {
        &self.store
    }

    /// Resolve `module`'s Update mapping (base + overlay) and enrich `input_path`.
    pub fn autofill_workbook(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        explicit_mapping: Option<&Path>,
    ) -> Result<AutofillSummary, HsskError> {
        let mapping =
            self.mapping_service
                .load_for_mode(module, BatchMode::Update, explicit_mapping)?;
        self.autofill_with_mapping(module, input_path, output_path, &mapping)
    }

    /// Enrich `input_path` using an explicit [`MappingConfig`] (must define `medicalRecordId`),
    /// writing the result to `output_path` or `<stem>_autofilled.xlsx`.
    pub fn autofill_with_mapping(
        &self,
        module: &dyn ClinicalModule,
        input_path: &Path,
        output_path: Option<&Path>,
        mapping: &MappingConfig,
    ) -> Result<AutofillSummary, HsskError> {
        if !input_path.exists() {
            return Err(HsskError::Config(format!(
                "Excel file not found: {}",
                input_path.display()
            )));
        }

        let validated_mapping = filter_update_mapping(mapping)?;
        let record_id_col = validated_mapping
            .columns
            .iter()
            .find_map(|(col, spec)| (spec.target == "medicalRecordId").then(|| col.clone()))
            .ok_or_else(|| {
                HsskError::Config(
                    "Mapping must define a column with target 'medicalRecordId'".to_string(),
                )
            })?;

        let resolved_out = output_path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_autofilled_output_path(input_path));
        ensure_distinct_output_path(input_path, &resolved_out)?;

        let (target_sheet, header_info) =
            inspect_target_sheet(input_path, &validated_mapping, &record_id_col)?;

        let slim_mapping = build_autofill_read_mapping(
            &validated_mapping,
            &record_id_col,
            &header_info.raw_headers,
        );
        let raw_rows = reader::read_rows(
            input_path,
            &slim_mapping,
            None::<fn(hssk_platform::events::Msg)>,
        )?;

        let mut matched = 0usize;
        let mut already_filled = 0usize;
        let mut unmatched = 0usize;
        let mut fills_by_row: HashMap<usize, String> = HashMap::new();

        for row in &raw_rows {
            if is_record_id_filled(row, &record_id_col) {
                already_filled += 1;
                continue;
            }

            let raw_key = row.dedup_key(&slim_mapping);
            let mut found = self.store.lookup_record_id(module.id(), &raw_key)?;

            if found.is_none() {
                let coerced = coerce_row(row, &slim_mapping, module.schema());
                let coerced_key = coerced.dedup_key();
                if coerced_key != raw_key {
                    found = self.store.lookup_record_id(module.id(), &coerced_key)?;
                }
            }

            if let Some(record_id) = found {
                matched += 1;
                fills_by_row.insert(row.row_index, record_id);
            } else {
                unmatched += 1;
            }
        }

        write_enriched_copy(
            input_path,
            &resolved_out,
            &target_sheet,
            header_info.abs_record_id_col,
            &fills_by_row,
        )?;

        Ok(AutofillSummary {
            total_rows: raw_rows.len(),
            matched,
            already_filled,
            unmatched,
            output_path: resolved_out,
        })
    }
}

struct SheetHeaderInfo {
    raw_headers: Vec<String>,
    abs_record_id_col: u16,
}

fn ensure_distinct_output_path(input: &Path, output: &Path) -> Result<(), HsskError> {
    let same = match (fs::canonicalize(input), fs::canonicalize(output)) {
        (Ok(a), Ok(b)) => a == b,
        _ => input == output,
    };
    if same {
        return Err(HsskError::Config(format!(
            "Autofill output path {} must not overwrite input workbook {}",
            output.display(),
            input.display()
        )));
    }
    Ok(())
}

fn clean_header_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) => {
            if f.is_finite()
                && f.fract() == 0.0
                && *f >= (i64::MIN as f64)
                && *f <= (i64::MAX as f64)
            {
                (*f as i64).to_string()
            } else {
                f.to_string()
            }
        }
        Data::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        other => other.to_string().trim().to_string(),
    }
}

fn inspect_target_sheet(
    input_path: &Path,
    mapping: &MappingConfig,
    record_id_col: &str,
) -> Result<(String, SheetHeaderInfo), HsskError> {
    let mut wb = open_workbook_auto(input_path).map_err(|err| {
        HsskError::Config(format!(
            "Failed to open Excel file {}: {err}",
            input_path.display()
        ))
    })?;

    let sheet_names = wb.sheet_names().to_vec();
    let sheet_name = match &mapping.sheet {
        Some(req) => {
            if !sheet_names.iter().any(|s| s == req) {
                return Err(HsskError::Config(format!(
                    "Sheet '{req}' not found. Available: {sheet_names:?}"
                )));
            }
            req.clone()
        }
        None => sheet_names.first().cloned().ok_or_else(|| {
            HsskError::Config(format!("Workbook has no sheets: {}", input_path.display()))
        })?,
    };

    let range = wb.worksheet_range(&sheet_name).map_err(|err| {
        HsskError::Config(format!(
            "Failed to read sheet '{sheet_name}' in {}: {err}",
            input_path.display()
        ))
    })?;

    let (start_row, start_col) = range.start().unwrap_or((0, 0));
    let start_row = start_row as usize;

    for (offset, row_cells) in range.rows().enumerate() {
        let r_idx = start_row + offset + 1;
        if r_idx == mapping.header_row {
            let headers: Vec<String> = row_cells.iter().map(clean_header_cell).collect();
            let col_pos = headers
                .iter()
                .position(|h| h == record_id_col)
                .ok_or_else(|| {
                    HsskError::Config(format!(
                        "Required column '{record_id_col}' not found in header row of {}",
                        input_path.display()
                    ))
                })?;
            let abs_col = u16::try_from(start_col as usize + col_pos)
                .map_err(|_| HsskError::Excel("Excel column index exceeds u16::MAX".to_string()))?;
            return Ok((
                sheet_name,
                SheetHeaderInfo {
                    raw_headers: headers,
                    abs_record_id_col: abs_col,
                },
            ));
        }
    }

    Err(HsskError::Config(format!(
        "No header row found at row {} in {}",
        mapping.header_row,
        input_path.display()
    )))
}

fn build_autofill_read_mapping(
    mapping: &MappingConfig,
    record_id_col: &str,
    headers: &[String],
) -> MappingConfig {
    let mut kept: IndexMap<String, ColumnSpec> = IndexMap::new();
    let id_col = &mapping.identifier.column;
    if let Some(spec) = mapping.columns.get(id_col) {
        kept.insert(id_col.clone(), spec.clone());
    }
    if let Some((date_col, date_spec)) = mapping
        .columns
        .iter()
        .find(|(col, spec)| spec.target == "examinationDate" && headers.iter().any(|h| h == *col))
    {
        kept.insert(date_col.clone(), date_spec.clone());
    }
    if let Some(rid_spec) = mapping.columns.get(record_id_col) {
        kept.insert(record_id_col.to_string(), rid_spec.clone());
    }

    let mut slim = mapping.clone();
    slim.columns = kept;
    slim
}

fn is_record_id_filled(row: &RawRow, record_id_col: &str) -> bool {
    if let Some(cell) = row.raw.get(record_id_col) {
        return !cell.is_blank();
    }
    row.cell_str(record_id_col).is_some()
}

fn write_enriched_copy(
    input_path: &Path,
    output_path: &Path,
    target_sheet: &str,
    abs_record_id_col: u16,
    fills_by_row: &HashMap<usize, String>,
) -> Result<(), HsskError> {
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let mut in_wb = open_workbook_auto(input_path).map_err(|err| {
        HsskError::Excel(format!(
            "Failed to open input workbook {}: {err}",
            input_path.display()
        ))
    })?;
    let sheet_names = in_wb.sheet_names().to_vec();

    let mut out_wb = Workbook::new();
    let text_fmt = Format::new().set_num_format("@");
    let date_fmt = Format::new().set_num_format("dd/mm/yyyy hh:mm:ss");

    for sheet_name in sheet_names {
        let range = in_wb.worksheet_range(&sheet_name).map_err(|err| {
            HsskError::Excel(format!("Failed to read sheet '{sheet_name}': {err}"))
        })?;
        let ws = out_wb.add_worksheet();
        ws.set_name(&sheet_name)
            .map_err(|e| HsskError::Excel(format!("Failed to name sheet '{sheet_name}': {e}")))?;

        let (start_row, start_col) = range.start().unwrap_or((0, 0));
        for (r_off, row_cells) in range.rows().enumerate() {
            let abs_row = start_row + r_off as u32;
            for (c_off, cell) in row_cells.iter().enumerate() {
                let abs_col = start_col as u16 + c_off as u16;
                write_calamine_cell(ws, abs_row, abs_col, cell, &text_fmt, &date_fmt)?;
            }
        }

        if sheet_name == target_sheet {
            for (&excel_row_1based, record_id) in fills_by_row {
                let abs_row = (excel_row_1based - 1) as u32;
                write_record_id_value(ws, abs_row, abs_record_id_col, record_id, &text_fmt)?;
            }
        }
    }

    out_wb.save(output_path).map_err(|e| {
        HsskError::Excel(format!(
            "Failed to save autofilled workbook {}: {e}",
            output_path.display()
        ))
    })?;

    Ok(())
}

fn write_calamine_cell(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    cell: &Data,
    text_fmt: &Format,
    date_fmt: &Format,
) -> Result<(), HsskError> {
    let res = match cell {
        Data::Empty => Ok(()),
        Data::String(s) => ws
            .write_string_with_format(row, col, s, text_fmt)
            .map(|_| ()),
        Data::Int(i) => ws.write_number(row, col, *i as f64).map(|_| ()),
        Data::Float(f) => ws.write_number(row, col, *f).map(|_| ()),
        Data::Bool(b) => ws.write_boolean(row, col, *b).map(|_| ()),
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(naive) => {
                let d = naive.date();
                let t = naive.time();
                let edt = ExcelDateTime::from_ymd(d.year() as u16, d.month() as u8, d.day() as u8)
                    .and_then(|e| e.and_hms(t.hour() as u16, t.minute() as u8, t.second() as u8))
                    .map_err(|e| HsskError::Excel(format!("Invalid datetime cell: {e}")))?;
                ws.write_datetime_with_format(row, col, &edt, date_fmt)
                    .map(|_| ())
            }
            None => ws.write_number(row, col, dt.as_f64()).map(|_| ()),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => ws
            .write_string_with_format(row, col, s, text_fmt)
            .map(|_| ()),
        Data::Error(e) => ws
            .write_string_with_format(row, col, e.to_string(), text_fmt)
            .map(|_| ()),
    };
    res.map_err(|e| HsskError::Excel(format!("Failed to write Excel cell: {e}")))
}

fn write_record_id_value(
    ws: &mut Worksheet,
    row: u32,
    col: u16,
    record_id: &str,
    text_fmt: &Format,
) -> Result<(), HsskError> {
    let trimmed = record_id.trim();
    let is_plain_int = !trimmed.is_empty()
        && trimmed.len() <= 15
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && (!trimmed.starts_with('0') || trimmed == "0");

    let res = if is_plain_int && let Ok(num) = trimmed.parse::<i64>() {
        ws.write_number(row, col, num as f64).map(|_| ())
    } else {
        ws.write_string_with_format(row, col, trimmed, text_fmt)
            .map(|_| ())
    };
    res.map_err(|e| HsskError::Excel(format!("Failed to write autofilled recordId: {e}")))
}
