//! Read Excel workbooks into ordered [`RawRow`] records using `calamine`.
//!
//! Preserves original worksheet column order and both typed [`CellValue`]s (for exact coercion
//! parity) and raw string representations (`raw_strings: IndexMap<String, String>`).

use std::collections::HashSet;
use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use indexmap::IndexMap;
use serde_json::Value;

use hssk_platform::errors::HsskError;
use hssk_platform::events::{MessageCode, Msg, format_py_repr_str};

use crate::mapping::MappingConfig;

/// Raw cell value preserved from Excel without lossy stringification.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    DateTime(NaiveDateTime),
}

impl CellValue {
    pub fn is_blank(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::String(s) => s.trim().is_empty(),
            _ => false,
        }
    }

    /// Format this cell into its raw display string representation.
    pub fn to_raw_string(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::String(s) => s.clone(),
            Self::Int(i) => i.to_string(),
            Self::Float(f) => {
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
            Self::Bool(true) => "True".to_string(),
            Self::Bool(false) => "False".to_string(),
            Self::DateTime(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
        }
    }
}

/// One non-empty data row extracted from a worksheet, preserving column order and raw values.
#[derive(Debug, Clone, PartialEq)]
pub struct RawRow {
    /// 1-based Excel row number.
    pub row_index: usize,
    /// Original non-empty header names in left-to-right column order.
    pub headers: Vec<String>,
    /// Ordered mapping from trimmed header -> typed raw cell value.
    pub raw: IndexMap<String, CellValue>,
    /// Ordered mapping from trimmed header -> raw cell string representation.
    pub raw_strings: IndexMap<String, String>,
}

impl RawRow {
    /// Construct a [`RawRow`] from ordered headers and typed cell values, populating `raw_strings`.
    pub fn new(row_index: usize, headers: Vec<String>, raw: IndexMap<String, CellValue>) -> Self {
        let raw_strings = raw
            .iter()
            .map(|(k, v)| (k.clone(), v.to_raw_string()))
            .collect();
        Self {
            row_index,
            headers,
            raw,
            raw_strings,
        }
    }

    /// Construct a [`RawRow`] from an ordered map of header -> raw string values (convenient for tests).
    pub fn from_strings(row_index: usize, cells: IndexMap<String, String>) -> Self {
        let headers: Vec<String> = cells.keys().cloned().collect();
        let raw: IndexMap<String, CellValue> = cells
            .iter()
            .map(|(k, v)| {
                let cv = if v.trim().is_empty() {
                    CellValue::Empty
                } else {
                    CellValue::String(v.clone())
                };
                (k.clone(), cv)
            })
            .collect();
        Self {
            row_index,
            headers,
            raw,
            raw_strings: cells,
        }
    }

    /// Look up the trimmed raw string value for `column`, returning `None` if absent or blank.
    pub fn cell_str(&self, column: &str) -> Option<&str> {
        self.raw_strings
            .get(column)
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Compute the collision-safe dedup key `<escaped_id>|<escaped_secondary>` from raw columns.
    pub fn dedup_key_for(&self, identifier_col: &str, secondary_col: Option<&str>) -> String {
        let id_val = self.cell_str(identifier_col);
        let sec_val = secondary_col.and_then(|c| self.cell_str(c));
        make_dedup_key(id_val, sec_val)
    }

    /// Compute the dedup key using `mapping.identifier.column` and any `examinationDate` column.
    pub fn dedup_key(&self, mapping: &MappingConfig) -> String {
        let date_col = mapping
            .columns
            .iter()
            .find_map(|(col, spec)| (spec.target == "examinationDate").then_some(col.as_str()));
        self.dedup_key_for(&mapping.identifier.column, date_col)
    }
}

fn escape_key_part(part: Option<&str>) -> String {
    part.unwrap_or("").replace('\\', "\\\\").replace('|', "\\|")
}

/// Build the collision-safe composite dedup key `<escaped_id>|<escaped_secondary>`.
pub fn make_dedup_key(identifier: Option<&str>, secondary: Option<&str>) -> String {
    format!(
        "{}|{}",
        escape_key_part(identifier),
        escape_key_part(secondary)
    )
}

fn clean_header(cell: &Data) -> String {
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

fn parse_iso_datetime(s: &str) -> Option<NaiveDateTime> {
    let trimmed = s.trim().trim_end_matches('Z');
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(dt);
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return Some(d.and_time(NaiveTime::MIN));
    }
    None
}

fn data_to_cell_value(cell: &Data) -> CellValue {
    match cell {
        Data::Empty => CellValue::Empty,
        Data::String(s) => CellValue::String(s.clone()),
        Data::Int(i) => CellValue::Int(*i),
        Data::Float(f) => CellValue::Float(*f),
        Data::Bool(b) => CellValue::Bool(*b),
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(naive) => CellValue::DateTime(naive),
            None => CellValue::Float(dt.as_f64()),
        },
        Data::DateTimeIso(s) => match parse_iso_datetime(s) {
            Some(naive) => CellValue::DateTime(naive),
            None => CellValue::String(s.clone()),
        },
        Data::DurationIso(s) => CellValue::String(s.clone()),
        Data::Error(e) => CellValue::String(e.to_string()),
    }
}

/// Non-fatal header diagnostics: Excel columns not in `mapping.columns` that will be ignored.
///
/// Returns at most one combined [`Msg`] (`LOG_UNMAPPED_COLUMNS`).
pub fn check_headers(headers: &[String], mapping: &MappingConfig) -> Vec<Msg> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut extra: Vec<&str> = Vec::new();
    for h in headers {
        if !h.is_empty() && !mapping.columns.contains_key(h) && seen.insert(h.as_str()) {
            extra.push(h.as_str());
        }
    }
    if extra.is_empty() {
        return Vec::new();
    }
    let cols = extra
        .iter()
        .map(|h| format_py_repr_str(h))
        .collect::<Vec<_>>()
        .join(", ");
    vec![
        Msg::new(MessageCode::LogUnmappedColumns)
            .with("n", extra.len() as u64)
            .with("cols", cols),
    ]
}

fn check_columns(
    headers: &[String],
    mapping: &MappingConfig,
    path: &Path,
) -> Result<(), HsskError> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();

    let present: HashSet<&str> = headers.iter().map(String::as_str).collect();
    let missing: Vec<Value> = mapping
        .columns
        .keys()
        .filter(|col| !present.contains(col.as_str()))
        .cloned()
        .map(Value::String)
        .collect();
    if !missing.is_empty() {
        let headers_val: Vec<Value> = headers.iter().cloned().map(Value::String).collect();
        let msg = Msg::new(MessageCode::FileMissingColumns)
            .with("name", file_name)
            .with("missing", Value::Array(missing))
            .with("headers", Value::Array(headers_val));
        return Err(HsskError::config_msg(msg));
    }

    let mut counts: IndexMap<&str, usize> = IndexMap::new();
    for h in headers {
        if mapping.columns.contains_key(h) {
            *counts.entry(h.as_str()).or_insert(0) += 1;
        }
    }
    let dups: Vec<Value> = counts
        .into_iter()
        .filter(|&(_, n)| n > 1)
        .map(|(h, _)| Value::String(h.to_string()))
        .collect();
    if !dups.is_empty() {
        let msg = Msg::new(MessageCode::FileDuplicateColumns)
            .with("name", file_name)
            .with("dups", Value::Array(dups));
        return Err(HsskError::config_msg(msg));
    }

    Ok(())
}

/// Read all non-empty data rows from `path` according to `mapping`.
///
/// If `on_warning` is provided, non-fatal header diagnostics (unmapped Excel columns) are
/// emitted through it at most once.
pub fn read_rows<F>(
    path: &Path,
    mapping: &MappingConfig,
    mut on_warning: Option<F>,
) -> Result<Vec<RawRow>, HsskError>
where
    F: FnMut(Msg),
{
    if !path.exists() {
        return Err(HsskError::Config(format!(
            "Excel file not found: {}",
            path.display()
        )));
    }

    let mut wb = open_workbook_auto(path).map_err(|err| {
        HsskError::Config(format!(
            "Failed to open Excel file {}: {err}",
            path.display()
        ))
    })?;

    let sheet_names: Vec<String> = wb.sheet_names().to_vec();
    let sheet_name = match &mapping.sheet {
        Some(requested) => {
            if !sheet_names.iter().any(|s| s == requested) {
                return Err(HsskError::Config(format!(
                    "Sheet '{}' not found. Available: {:?}",
                    requested, sheet_names
                )));
            }
            requested.clone()
        }
        None => sheet_names.first().cloned().ok_or_else(|| {
            HsskError::Config(format!("Workbook has no sheets: {}", path.display()))
        })?,
    };

    let range = wb.worksheet_range(&sheet_name).map_err(|err| {
        HsskError::Config(format!(
            "Failed to read sheet '{}' in {}: {err}",
            sheet_name,
            path.display()
        ))
    })?;

    let start_row = range.start().map(|(r, _)| r as usize).unwrap_or(0);
    let mut headers: Vec<String> = Vec::new();
    let mut found_header = false;
    let mut rows: Vec<RawRow> = Vec::new();

    for (offset, row_cells) in range.rows().enumerate() {
        let r_idx = start_row + offset + 1; // 1-based Excel row index
        if r_idx < mapping.header_row {
            continue;
        }
        if r_idx == mapping.header_row {
            headers = row_cells.iter().map(clean_header).collect();
            found_header = true;
            continue;
        }
        let values: Vec<CellValue> = row_cells.iter().map(data_to_cell_value).collect();
        if values.iter().all(CellValue::is_blank) {
            continue;
        }
        let mut raw: IndexMap<String, CellValue> = IndexMap::new();
        for (h, v) in headers.iter().zip(values) {
            if !h.is_empty() {
                raw.insert(h.clone(), v);
            }
        }
        let ordered_headers: Vec<String> =
            headers.iter().filter(|h| !h.is_empty()).cloned().collect();
        rows.push(RawRow::new(r_idx, ordered_headers, raw));
    }

    if !found_header || headers.is_empty() {
        return Err(HsskError::Config(format!(
            "No header row found at row {} in {}",
            mapping.header_row,
            path.display()
        )));
    }

    check_columns(&headers, mapping, path)?;

    if let Some(cb) = on_warning.as_mut() {
        for warning in check_headers(&headers, mapping) {
            cb(warning);
        }
    }

    Ok(rows)
}
