//! Per-row type coercion and validation: Excel cells -> API-ready values.
//!
//! Driven by [`RecordSchema`] ([`FieldMeta`]) and [`MappingConfig`], preserving exact
//! parity with Vietnamese comma/dot decimals, day-first & Excel serial dates, money,
//! integers, booleans, `str_num`, `list` splitting, BMI auto-calculation, soft out-of-range
//! warnings, and `finishExaminationDate < examinationDate` validation.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Number, Value};

use nexa_platform::errors::NexaError;
use nexa_platform::events::{MessageCode, Msg, format_py_repr_str};

use crate::excel::reader::{
    CellValue, OFFICIAL_FACILITY_COLUMN_HEADER, RawRow, make_dedup_key, map_rows,
    normalize_header_key,
};
use crate::mapping::{ColumnSpec, ColumnType, MappingConfig};
use crate::schema::{FieldKind, FieldMeta, RecordSchema, find_field};

static LIST_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[;\n]+").expect("valid list split regex"));

/// Coerced outcome for a single Excel row.
#[derive(Debug, Clone, PartialEq)]
pub struct RowResult {
    /// 1-based Excel row number.
    pub row_index: usize,
    pub raw: IndexMap<String, CellValue>,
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
            .or_else(|| self.values.get("citizenIdentification"))
            .and_then(value_as_display_str)
    }

    pub fn exam_date(&self) -> Option<String> {
        self.values
            .get("examinationDate")
            .and_then(value_as_display_str)
    }

    pub fn dedup_key(&self) -> String {
        make_dedup_key(self.identifier().as_deref(), self.exam_date().as_deref())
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

fn is_vn_thousands_grouped(s: &str) -> bool {
    let body = s
        .strip_prefix('-')
        .or_else(|| s.strip_prefix('+'))
        .unwrap_or(s);
    let mut parts = body.split('.');
    let Some(head) = parts.next() else {
        return false;
    };
    if head.is_empty() || head.len() > 3 || !head.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    rest.len() >= 2
        && rest
            .iter()
            .all(|p| p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn parse_number_str(raw: &str) -> Result<f64, String> {
    let mut s = raw.trim().replace(' ', "");
    if s.contains(',') && s.contains('.') {
        // Assume '.' thousands separator, ',' decimal -> "1.234,5" => "1234.5"
        s = s.replace('.', "").replace(',', ".");
    } else if s.contains(',') {
        s = s.replace(',', ".");
    } else if is_vn_thousands_grouped(&s) {
        // Handle multi-group VN thousands without decimal: "1.500.000" => "1500000"
        s = s.replace('.', "");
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

/// Parse a monetary amount from a [`CellValue`], stripping common currency markers (`VND`, `VNĐ`, `₫`, `đ`).
pub fn parse_money(value: &CellValue) -> Result<f64, String> {
    match value {
        CellValue::String(s) => {
            let trimmed = s.trim();
            let lower = trimmed.to_ascii_lowercase();
            let stripped = if let Some(prefix) = trimmed
                .strip_suffix("VNĐ")
                .or_else(|| trimmed.strip_suffix("vnđ"))
            {
                prefix
            } else if lower.ends_with("vnd") {
                &trimmed[..trimmed.len() - 3]
            } else if let Some(prefix) = trimmed.strip_suffix('₫') {
                prefix
            } else if let Some(prefix) = trimmed
                .strip_suffix('đ')
                .or_else(|| trimmed.strip_suffix('Đ'))
            {
                prefix
            } else {
                trimmed
            };
            parse_number_str(stripped)
        }
        other => parse_number(other),
    }
}

/// Parse a boolean from a [`CellValue`], supporting English/Vietnamese/numeric tokens.
pub fn parse_bool(value: &CellValue) -> Result<bool, String> {
    match value {
        CellValue::Bool(b) => Ok(*b),
        CellValue::Int(0) => Ok(false),
        CellValue::Int(1) => Ok(true),
        CellValue::Int(other) => Err(format!("invalid boolean integer: {other}")),
        CellValue::Float(f) if *f == 0.0 => Ok(false),
        CellValue::Float(f) if *f == 1.0 => Ok(true),
        CellValue::Float(other) => Err(format!("invalid boolean float: {other}")),
        CellValue::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "y" | "có" | "co" | "x" => Ok(true),
            "false" | "0" | "no" | "n" | "không" | "khong" => Ok(false),
            other => Err(format!(
                "invalid boolean value: {}",
                format_py_repr_str(other)
            )),
        },
        CellValue::Empty => Err("empty cell is not a boolean".to_string()),
        CellValue::DateTime(_) => Err("datetime is not a boolean".to_string()),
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

fn numeric_to_json(n: f64) -> Result<Value, String> {
    if n.fract() == 0.0 && n >= (i64::MIN as f64) && n <= (i64::MAX as f64) {
        Ok(Value::Number((n as i64).into()))
    } else {
        Number::from_f64(n)
            .map(Value::Number)
            .ok_or_else(|| "not a finite number".to_string())
    }
}

/// Resolve the effective coercion type for a column from `spec.col_type` and optional [`FieldMeta`].
fn effective_col_type(spec: &ColumnSpec, field_meta: Option<&FieldMeta>) -> ColumnType {
    match (spec.col_type, field_meta.map(|f| f.kind)) {
        // Preserve explicit `str` when the field itself is String/Date, otherwise honor schema Boolean/Money
        // when the YAML column omitted `type:` (defaulting to `str`) or explicitly matched.
        (ColumnType::Str, Some(FieldKind::Boolean)) => ColumnType::Bool,
        (other, _) => other,
    }
}

/// Coerce a single non-blank [`CellValue`] according to `spec` and optional schema [`FieldMeta`].
pub fn coerce_one(
    value: &CellValue,
    spec: &ColumnSpec,
    field_meta: Option<&FieldMeta>,
) -> Result<Value, String> {
    let is_money = field_meta.is_some_and(|f| f.is_money || f.kind == FieldKind::Money);
    let parse_num = |v: &CellValue| -> Result<f64, String> {
        if is_money {
            parse_money(v)
        } else {
            parse_number(v)
        }
    };

    match effective_col_type(spec, field_meta) {
        ColumnType::Str => Ok(Value::String(cell_to_string(value))),
        ColumnType::Int => {
            let n = parse_num(value)?;
            let rounded = n.round_ties_even();
            if !rounded.is_finite() || rounded < (i64::MIN as f64) || rounded > (i64::MAX as f64) {
                return Err("integer overflow".to_string());
            }
            Ok(Value::Number((rounded as i64).into()))
        }
        ColumnType::Float => {
            let n = parse_num(value)?;
            Number::from_f64(n)
                .map(Value::Number)
                .ok_or_else(|| "not a finite number".to_string())
        }
        ColumnType::Money => {
            let n = parse_money(value)?;
            numeric_to_json(n)
        }
        ColumnType::StrNum => {
            let n = parse_num(value)?;
            Ok(Value::String(format_number_str_f64(n)?))
        }
        ColumnType::Bool => Ok(Value::Bool(parse_bool(value)?)),
        ColumnType::Datetime => {
            let mut dt = to_datetime(value)?;
            if let Some(default_t) = &spec.default_time
                && dt.time() == NaiveTime::MIN
            {
                let parsed_t = NaiveTime::parse_from_str(default_t, "%H:%M:%S")
                    .map_err(|e| format!("invalid default_time '{default_t}': {e}"))?;
                dt = dt.date().and_time(parsed_t);
            }
            use std::fmt::Write as _;
            let mut formatted = String::new();
            write!(&mut formatted, "{}", dt.format(&spec.out_format))
                .map_err(|_| format!("invalid datetime out_format '{}'", spec.out_format))?;
            Ok(Value::String(formatted))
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

/// Coerce and validate an entire [`RawRow`] against `mapping` and `schema`.
pub fn coerce_row(raw: &RawRow, mapping: &MappingConfig, schema: &dyn RecordSchema) -> RowResult {
    coerce_cells(&raw.raw, raw.row_index, mapping, schema)
}

/// Validate rows directly from the worksheet without allocating a second set of
/// headers and display strings for each row. Preserve all typed cells in the result.
pub fn read_coerced_rows<F>(
    path: &Path,
    mapping: &MappingConfig,
    schema: &dyn RecordSchema,
    on_warning: Option<F>,
) -> Result<Vec<RowResult>, NexaError>
where
    F: FnMut(Msg),
{
    map_rows(path, mapping, None, on_warning, |index, _, cells| {
        coerce_owned_cells(cells, index, mapping, schema)
    })
}

/// Coerce and validate raw cell values against `mapping` and `schema`.
pub fn coerce_cells(
    raw: &IndexMap<String, CellValue>,
    row_index: usize,
    mapping: &MappingConfig,
    schema: &dyn RecordSchema,
) -> RowResult {
    coerce_owned_cells(raw.clone(), row_index, mapping, schema)
}

fn coerce_owned_cells(
    raw: IndexMap<String, CellValue>,
    row_index: usize,
    mapping: &MappingConfig,
    schema: &dyn RecordSchema,
) -> RowResult {
    let mut result = RowResult {
        row_index,
        raw,
        values: BTreeMap::new(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    for (column, spec) in &mapping.columns {
        let value = result.raw.get(column).unwrap_or(&CellValue::Empty);
        if value.is_blank() {
            if spec.required {
                result.errors.push(
                    Msg::new(MessageCode::CoerceMissingRequired)
                        .with("col", format_py_repr_str(column)),
                );
            }
            continue;
        }
        let field_meta = find_field(schema, &spec.target);
        let eff_type = effective_col_type(spec, field_meta);
        match coerce_one(value, spec, field_meta) {
            Ok(coerced) => {
                if let Some(bounds) = field_meta.and_then(|f| f.soft_range) {
                    range_check(&spec.target, bounds, &coerced, &mut result);
                }
                result.values.insert(spec.target.clone(), coerced);
            }
            Err(err) => {
                result.errors.push(
                    Msg::new(MessageCode::CoerceCannotParse)
                        .with("col", format_py_repr_str(column))
                        .with("value", repr_cell(value))
                        .with("type", eff_type.as_str())
                        .with_detail(err),
                );
            }
        }
    }

    compute_bmi(mapping, &mut result);
    check_dates(&mut result, mapping);
    result
}

fn range_check(target: &str, (lo, hi): (f64, f64), value: &Value, result: &mut RowResult) {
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
    if weight_kg <= 0.0 || height_m <= 0.0 {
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

    // The last datetime mapping for a target determines its display format.
    let format_for = |target: &str| {
        mapping
            .columns
            .values()
            .rfind(|spec| spec.col_type == ColumnType::Datetime && spec.target == target)
            .map_or("%d/%m/%Y %H:%M:%S", |spec| spec.out_format.as_str())
    };

    let (Some(s), Some(f)) = (
        parse_with_out_format(start, format_for("examinationDate")),
        parse_with_out_format(finish, format_for("finishExaminationDate")),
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

/// Extract a declared facility code from a coerced row, checking either an explicitly mapped
/// `facility_target` value in `row.values` or the official display column
/// `"Mã Cơ sở KCB thực hiện khám*"`.
pub fn extract_row_facility_code(row: &RowResult, facility_target: Option<&str>) -> Option<String> {
    if let Some(target_key) = facility_target
        && let Some(val) = row.values.get(target_key)
    {
        let s = match val {
            Value::String(s) => s.trim().to_string(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if !s.is_empty() {
            return Some(s);
        }
    }

    static FACILITY_HEADER: LazyLock<String> =
        LazyLock::new(|| normalize_header_key(OFFICIAL_FACILITY_COLUMN_HEADER));
    for (col, cell) in &row.raw {
        if cell.is_blank() {
            continue;
        }
        if col == OFFICIAL_FACILITY_COLUMN_HEADER || normalize_header_key(col) == *FACILITY_HEADER {
            return Some(cell.to_raw_string().trim().to_string());
        }
    }

    None
}

/// Verify that any non-blank Excel facility code matches `expected_facility_id` (the signed-in
/// account's facility). Blank cells, omitted columns, and `None` expected facility IDs pass.
pub fn check_row_facility_mismatch(
    row: &RowResult,
    expected_facility_id: Option<&str>,
    facility_target: Option<&str>,
) -> Option<Msg> {
    let account_fid = expected_facility_id
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let excel_fid = extract_row_facility_code(row, facility_target)?;
    if excel_fid.eq_ignore_ascii_case(account_fid) {
        return None;
    }
    Some(
        Msg::new(MessageCode::RowFacilityMismatch)
            .with("excel", excel_fid)
            .with("account", account_fid.to_string()),
    )
}
