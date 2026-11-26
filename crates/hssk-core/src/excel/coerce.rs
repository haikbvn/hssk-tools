//! Per-row type coercion and validation: Excel cells -> API-ready values.
//!
//! Mirrors `src/hssk/excel/coerce.py`: Vietnamese comma/dot decimals, Excel serial and
//! day-first date strings, `default_time`, `str_num`, `list` splitting, BMI auto-calculation,
//! soft out-of-range warnings, and `finishExaminationDate < examinationDate` errors.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use regex::Regex;
use serde_json::{Number, Value};

use crate::events::{MessageCode, Msg, format_py_repr_str};
use crate::excel::reader::CellValue;
use crate::mapping::{ColumnSpec, ColumnType, MappingConfig};

/// Soft sanity ranges (warn, don't block) keyed by API target field.
/// Shared single source of truth with `excel::template`.
pub const RANGES: &[(&str, (f64, f64))] = &[
    ("pulse", (30.0, 220.0)),
    ("temperature", (34.0, 43.0)),
    ("bloodPressureMax", (60.0, 260.0)),
    ("bloodPressureMin", (30.0, 160.0)),
    ("breath", (8.0, 60.0)),
    ("weight", (1.0, 300.0)),
    ("height", (30.0, 230.0)),
];

static LIST_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[;\n]+").expect("valid list split regex"));

/// Coerced outcome for a single Excel row.
#[derive(Debug, Clone, PartialEq)]
pub struct RowResult {
    /// 1-based Excel row number.
    pub row_index: usize,
    pub raw: BTreeMap<String, CellValue>,
    /// API target -> coerced JSON value.
    pub values: BTreeMap<String, Value>,
    pub errors: Vec<Msg>,
    pub warnings: Vec<Msg>,
}

impl RowResult {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }

    pub fn identifier(&self) -> Option<String> {
        self.values
            .get("medicalIdentifierCode")
            .and_then(value_as_display_str)
    }

    pub fn exam_date(&self) -> Option<String> {
        self.values
            .get("examinationDate")
            .and_then(value_as_display_str)
    }
}

fn value_as_display_str(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "True" } else { "False" }.to_string()),
        other => Some(other.to_string()),
    }
}

fn is_blank_value(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        _ => false,
    }
}

/// Look up the soft sanity range `(lo, hi)` for an API target, if any.
pub fn range_for_target(target: &str) -> Option<(f64, f64)> {
    RANGES
        .iter()
        .find_map(|(k, bounds)| (*k == target).then_some(*bounds))
}

fn parse_number_str(raw: &str) -> Result<f64, String> {
    let mut s = raw.trim().replace(' ', "");
    if s.contains(',') && s.contains('.') {
        // Assume '.' thousands separator, ',' decimal -> "1.234,5" => "1234.5"
        s = s.replace('.', "").replace(',', ".");
    } else if s.contains(',') {
        s = s.replace(',', ".");
    }
    let result: f64 = s.parse().map_err(|_| {
        format!(
            "could not convert string to float: {}",
            format_py_repr_str(&s)
        )
    })?;
    if !result.is_finite() {
        return Err("not a finite number".to_string());
    }
    Ok(result)
}

/// Parse a finite number from a [`CellValue`] (supports VN comma/dot decimals).
pub fn parse_number(value: &CellValue) -> Result<f64, String> {
    match value {
        CellValue::Bool(_) => Err("boolean is not a number".to_string()),
        CellValue::Int(i) => Ok(*i as f64),
        CellValue::Float(f) => {
            if f.is_finite() {
                Ok(*f)
            } else {
                Err("not a finite number".to_string())
            }
        }
        CellValue::String(s) => parse_number_str(s),
        CellValue::Empty => Err("empty cell is not a number".to_string()),
        CellValue::DateTime(_) => Err("datetime is not a number".to_string()),
    }
}

fn parse_number_json(value: &Value) -> Result<f64, String> {
    match value {
        Value::Bool(_) => Err("boolean is not a number".to_string()),
        Value::Number(n) => {
            let f = n
                .as_f64()
                .ok_or_else(|| "not a finite number".to_string())?;
            if f.is_finite() {
                Ok(f)
            } else {
                Err("not a finite number".to_string())
            }
        }
        Value::String(s) => parse_number_str(s),
        _ => Err("not a number".to_string()),
    }
}

/// Format a finite float as a clean API numeric string (`"18"`, `"55.5"`, `"9.18"`).
pub fn format_number_str_f64(n: f64) -> Result<String, String> {
    if !n.is_finite() {
        return Err("not a finite number".to_string());
    }
    if n.fract() == 0.0 && n >= (i64::MIN as f64) && n <= (i64::MAX as f64) {
        let i = n as i64;
        return Ok(i.to_string());
    }
    let s = n.to_string();
    if s.contains('.') && !s.contains(['e', 'E']) {
        Ok(s.trim_end_matches('0').trim_end_matches('.').to_string())
    } else {
        Ok(s)
    }
}

/// Format a numeric cell as the API's `str_num` string form.
pub fn format_number_str(value: &CellValue) -> Result<String, String> {
    let n = parse_number(value)?;
    format_number_str_f64(n)
}

fn excel_serial_to_datetime(days: f64) -> Result<NaiveDateTime, String> {
    if !days.is_finite() {
        return Err("not a finite date serial".to_string());
    }
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30)
        .expect("valid excel epoch")
        .and_time(NaiveTime::MIN);
    let total_ms = (days * 86_400_000.0).round();
    if !total_ms.is_finite() || total_ms < (i64::MIN as f64) || total_ms > (i64::MAX as f64) {
        return Err("date serial out of range".to_string());
    }
    epoch
        .checked_add_signed(Duration::milliseconds(total_ms as i64))
        .ok_or_else(|| "date serial overflow".to_string())
}

fn parse_dayfirst_datetime(raw: &str) -> Result<NaiveDateTime, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("empty datetime string".to_string());
    }

    // Try explicit datetime formats first (day-first prioritized, then ISO).
    let cleaned = s.trim_end_matches('Z');
    for fmt in [
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%Y %H:%M",
        "%d-%m-%Y %H:%M:%S",
        "%d-%m-%Y %H:%M",
        "%d.%m.%Y %H:%M:%S",
        "%d.%m.%Y %H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
    ] {
        if let Ok(dt) = NaiveDateTime::parse_from_str(cleaned, fmt) {
            return Ok(dt);
        }
    }

    // Date-only formats (time defaults to 00:00:00 so `default_time` applies).
    for fmt in ["%d/%m/%Y", "%d-%m-%Y", "%d.%m.%Y", "%Y-%m-%d", "%Y/%m/%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(cleaned, fmt) {
            return Ok(d.and_time(NaiveTime::MIN));
        }
    }

    Err(format!("Unknown string format: {s}"))
}

fn to_datetime(value: &CellValue) -> Result<NaiveDateTime, String> {
    match value {
        CellValue::DateTime(dt) => Ok(*dt),
        CellValue::Int(i) => excel_serial_to_datetime(*i as f64),
        CellValue::Float(f) => excel_serial_to_datetime(*f),
        CellValue::String(s) => parse_dayfirst_datetime(s),
        CellValue::Bool(_) => Err("boolean is not a datetime".to_string()),
        CellValue::Empty => Err("empty cell is not a datetime".to_string()),
    }
}

fn cell_to_string(value: &CellValue) -> String {
    match value {
        CellValue::Empty => String::new(),
        CellValue::String(s) => s.trim().to_string(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Float(f) => {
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
        CellValue::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        CellValue::DateTime(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
    }
}

fn repr_cell(value: &CellValue) -> String {
    match value {
        CellValue::Empty => "None".to_string(),
        CellValue::String(s) => format_py_repr_str(s),
        CellValue::Int(i) => i.to_string(),
        CellValue::Float(f) => f.to_string(),
        CellValue::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        CellValue::DateTime(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
    }
}

fn scalar_bound_value(v: f64) -> Value {
    if v.fract() == 0.0 && v >= (i64::MIN as f64) && v <= (i64::MAX as f64) {
        Value::Number((v as i64).into())
    } else {
        Number::from_f64(v)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

/// Coerce a single non-blank [`CellValue`] according to `spec`.
pub fn coerce_one(value: &CellValue, spec: &ColumnSpec) -> Result<Value, String> {
    match spec.col_type {
        ColumnType::Str => Ok(Value::String(cell_to_string(value))),
        ColumnType::Int => {
            let n = parse_number(value)?;
            let rounded = n.round_ties_even();
            if !rounded.is_finite() || rounded < (i64::MIN as f64) || rounded > (i64::MAX as f64) {
                return Err("integer overflow".to_string());
            }
            Ok(Value::Number((rounded as i64).into()))
        }
        ColumnType::Float => {
            let n = parse_number(value)?;
            Number::from_f64(n)
                .map(Value::Number)
                .ok_or_else(|| "not a finite number".to_string())
        }
        ColumnType::StrNum => Ok(Value::String(format_number_str(value)?)),
        ColumnType::Datetime => {
            let mut dt = to_datetime(value)?;
            if let Some(default_t) = &spec.default_time
                && dt.time() == NaiveTime::MIN
            {
                let parsed_t = NaiveTime::parse_from_str(default_t, "%H:%M:%S")
                    .map_err(|e| format!("invalid default_time '{default_t}': {e}"))?;
                dt = dt.date().and_time(parsed_t);
            }
            Ok(Value::String(dt.format(&spec.out_format).to_string()))
        }
        ColumnType::List => {
            let text = match value {
                CellValue::String(s) => s.clone(),
                other => cell_to_string(other),
            };
            let items: Vec<Value> = LIST_SPLIT_RE
                .split(&text)
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(|p| Value::String(p.to_string()))
                .collect();
            Ok(Value::Array(items))
        }
    }
}

/// Coerce and validate an entire Excel row against `mapping`.
pub fn coerce_row(
    raw: &BTreeMap<String, CellValue>,
    mapping: &MappingConfig,
    row_index: usize,
) -> RowResult {
    let mut result = RowResult {
        row_index,
        raw: raw.clone(),
        values: BTreeMap::new(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    for (column, spec) in &mapping.columns {
        let value = raw.get(column).unwrap_or(&CellValue::Empty);
        if value.is_blank() {
            if spec.required {
                result.errors.push(
                    Msg::new(MessageCode::CoerceMissingRequired)
                        .with("col", format_py_repr_str(column)),
                );
            }
            continue;
        }
        match coerce_one(value, spec) {
            Ok(coerced) => {
                range_check(&spec.target, &coerced, &mut result);
                result.values.insert(spec.target.clone(), coerced);
            }
            Err(err) => {
                result.errors.push(
                    Msg::new(MessageCode::CoerceCannotParse)
                        .with("col", format_py_repr_str(column))
                        .with("value", repr_cell(value))
                        .with("type", spec.col_type.as_str())
                        .with_detail(err),
                );
            }
        }
    }

    compute_bmi(mapping, &mut result);
    check_dates(&mut result, mapping);
    result
}

fn range_check(target: &str, value: &Value, result: &mut RowResult) {
    let Some((lo, hi)) = range_for_target(target) else {
        return;
    };
    let Ok(n) = parse_number_json(value) else {
        return;
    };
    if !(lo <= n && n <= hi) {
        result.warnings.push(
            Msg::new(MessageCode::CoerceRange)
                .with("target", target)
                .with("value", value.clone())
                .with("lo", scalar_bound_value(lo))
                .with("hi", scalar_bound_value(hi)),
        );
    }
}

fn compute_bmi(mapping: &MappingConfig, result: &mut RowResult) {
    let Some(cfg) = &mapping.computed.bmi else {
        return;
    };
    if cfg.source.len() < 2 {
        return;
    }
    let has_bmi = !is_blank_value(result.values.get("bmi"));
    if has_bmi && cfg.only_if_missing {
        return;
    }
    let w = result.values.get(&cfg.source[0]);
    let h = result.values.get(&cfg.source[1]);
    if is_blank_value(w) || is_blank_value(h) {
        return;
    }
    let (Some(w_val), Some(h_val)) = (w, h) else {
        return;
    };
    let Ok(weight_kg) = parse_number_json(w_val) else {
        return;
    };
    let Ok(height_cm) = parse_number_json(h_val) else {
        return;
    };
    let height_m = height_cm / 100.0;
    if height_m <= 0.0 {
        return;
    }
    let raw_bmi = weight_kg / (height_m * height_m);
    let factor = 10_f64.powi(cfg.round as i32);
    let bmi = (raw_bmi * factor).round_ties_even() / factor;
    if !bmi.is_finite() {
        return;
    }
    if let Ok(formatted) = format_number_str_f64(bmi) {
        result
            .values
            .insert("bmi".to_string(), Value::String(formatted));
    }
}

fn parse_with_out_format(value: &str, fmt: &str) -> Option<NaiveDateTime> {
    if let Ok(dt) = NaiveDateTime::parse_from_str(value, fmt) {
        return Some(dt);
    }
    if let Ok(d) = NaiveDate::parse_from_str(value, fmt) {
        return Some(d.and_time(NaiveTime::MIN));
    }
    None
}

fn check_dates(result: &mut RowResult, mapping: &MappingConfig) {
    let formats: HashMap<&str, &str> = mapping
        .columns
        .values()
        .filter(|spec| spec.col_type == ColumnType::Datetime)
        .map(|spec| (spec.target.as_str(), spec.out_format.as_str()))
        .collect();

    let Some(start) = result.values.get("examinationDate").and_then(Value::as_str) else {
        return;
    };
    let Some(finish) = result
        .values
        .get("finishExaminationDate")
        .and_then(Value::as_str)
    else {
        return;
    };

    let start_fmt = formats
        .get("examinationDate")
        .copied()
        .unwrap_or("%d/%m/%Y %H:%M:%S");
    let finish_fmt = formats
        .get("finishExaminationDate")
        .copied()
        .unwrap_or("%d/%m/%Y %H:%M:%S");

    let (Some(s), Some(f)) = (
        parse_with_out_format(start, start_fmt),
        parse_with_out_format(finish, finish_fmt),
    ) else {
        return;
    };

    if f < s {
        result.errors.push(
            Msg::new(MessageCode::CoerceDateBefore)
                .with("finish", finish)
                .with("start", start),
        );
    }
}
