//! Read Excel workbooks into ordered [`RawRow`] records using `calamine`.
//!
//! Preserves original worksheet column order and both typed [`CellValue`]s (for exact coercion
//! parity) and raw string representations (`raw_strings: IndexMap<String, String>`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use calamine::{Data, Range, Reader, open_workbook_auto};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use indexmap::IndexMap;
use serde_json::Value;

use nexa_platform::errors::NexaError;
use nexa_platform::events::{MessageCode, Msg, format_py_repr_str};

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

/// Recover the identifier and secondary value from a composite dedup key.
pub fn parse_dedup_key(key: &str) -> Option<(String, String)> {
    let mut identifier = None;
    let mut part = String::new();
    let mut chars = key.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => part.push(chars.next().unwrap_or('\\')),
            '|' if identifier.is_none() => identifier = Some(std::mem::take(&mut part)),
            _ => part.push(ch),
        }
    }
    identifier.map(|identifier| (identifier, part))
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

/// Official Column DC display header for health checkup facility code (`Mã Cơ sở KCB thực hiện khám*`).
pub const OFFICIAL_FACILITY_COLUMN_HEADER: &str = "Mã Cơ sở KCB thực hiện khám*";

/// Non-mapped contextual columns commonly included in display-friendly templates.
///
/// `check_headers` suppresses `LOG_UNMAPPED_COLUMNS` warnings for these headers so templates
/// containing display context columns stay warning-free while genuinely unknown columns still warn.
pub const STANDARD_DISPLAY_COLUMNS: &[&str] = &[
    "STT",
    "Họ và tên",
    "Ngày tháng năm sinh",
    "Giới tính",
    "TT",
    "Nơi công tác, học tập",
    "Ngày đo*",
    OFFICIAL_FACILITY_COLUMN_HEADER,
];

const HINT_ROW_MARKERS: &[&str] = &[
    "\n",
    "Tự động",
    "Để trống =",
    "Mặc định:",
    "Số nguyên",
    "Số thập phân",
    "dd/mm/yyyy",
    "(bắt buộc)",
    "Nhập theo định dạng:",
    "Nhập theo mã dưới:",
];

const IDENTIFIER_HINT_MARKERS: &[&str] = &["\n", "bắt buộc", "CCCD", "Mã hồ sơ"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum VnShape {
    Circumflex, // \u{0302}: â, ê, ô
    Breve,      // \u{0306}: ă
    Horn,       // \u{031B}: ơ, ư
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VnTone {
    Grave,    // \u{0300}
    Acute,    // \u{0301}
    Tilde,    // \u{0303}
    Hook,     // \u{0309}
    DotBelow, // \u{0323}
}

fn combining_shape(ch: char) -> Option<VnShape> {
    match ch {
        '\u{0302}' => Some(VnShape::Circumflex),
        '\u{0306}' => Some(VnShape::Breve),
        '\u{031B}' => Some(VnShape::Horn),
        _ => None,
    }
}

fn combining_tone(ch: char) -> Option<VnTone> {
    match ch {
        '\u{0300}' => Some(VnTone::Grave),
        '\u{0301}' => Some(VnTone::Acute),
        '\u{0303}' => Some(VnTone::Tilde),
        '\u{0309}' => Some(VnTone::Hook),
        '\u{0323}' => Some(VnTone::DotBelow),
        _ => None,
    }
}

fn decompose_vn_vowel(ch: char) -> Option<(char, Option<VnShape>, Option<VnTone>)> {
    use VnShape::*;
    use VnTone::*;
    Some(match ch {
        'a' | 'A' => (ch, None, None),
        'à' => ('a', None, Some(Grave)),
        'À' => ('A', None, Some(Grave)),
        'á' => ('a', None, Some(Acute)),
        'Á' => ('A', None, Some(Acute)),
        'ã' => ('a', None, Some(Tilde)),
        'Ã' => ('A', None, Some(Tilde)),
        'ả' => ('a', None, Some(Hook)),
        'Ả' => ('A', None, Some(Hook)),
        'ạ' => ('a', None, Some(DotBelow)),
        'Ạ' => ('A', None, Some(DotBelow)),
        'â' => ('a', Some(Circumflex), None),
        'Â' => ('A', Some(Circumflex), None),
        'ầ' => ('a', Some(Circumflex), Some(Grave)),
        'Ầ' => ('A', Some(Circumflex), Some(Grave)),
        'ấ' => ('a', Some(Circumflex), Some(Acute)),
        'Ấ' => ('A', Some(Circumflex), Some(Acute)),
        'ẫ' => ('a', Some(Circumflex), Some(Tilde)),
        'Ẫ' => ('A', Some(Circumflex), Some(Tilde)),
        'ẩ' => ('a', Some(Circumflex), Some(Hook)),
        'Ẩ' => ('A', Some(Circumflex), Some(Hook)),
        'ậ' => ('a', Some(Circumflex), Some(DotBelow)),
        'Ậ' => ('A', Some(Circumflex), Some(DotBelow)),
        'ă' => ('a', Some(Breve), None),
        'Ă' => ('A', Some(Breve), None),
        'ằ' => ('a', Some(Breve), Some(Grave)),
        'Ằ' => ('A', Some(Breve), Some(Grave)),
        'ắ' => ('a', Some(Breve), Some(Acute)),
        'Ắ' => ('A', Some(Breve), Some(Acute)),
        'ẵ' => ('a', Some(Breve), Some(Tilde)),
        'Ẵ' => ('A', Some(Breve), Some(Tilde)),
        'ẳ' => ('a', Some(Breve), Some(Hook)),
        'Ẳ' => ('A', Some(Breve), Some(Hook)),
        'ặ' => ('a', Some(Breve), Some(DotBelow)),
        'Ặ' => ('A', Some(Breve), Some(DotBelow)),

        'e' | 'E' => (ch, None, None),
        'è' => ('e', None, Some(Grave)),
        'È' => ('E', None, Some(Grave)),
        'é' => ('e', None, Some(Acute)),
        'É' => ('E', None, Some(Acute)),
        'ẽ' => ('e', None, Some(Tilde)),
        'Ẽ' => ('E', None, Some(Tilde)),
        'ẻ' => ('e', None, Some(Hook)),
        'Ẻ' => ('E', None, Some(Hook)),
        'ẹ' => ('e', None, Some(DotBelow)),
        'Ẹ' => ('E', None, Some(DotBelow)),
        'ê' => ('e', Some(Circumflex), None),
        'Ê' => ('E', Some(Circumflex), None),
        'ề' => ('e', Some(Circumflex), Some(Grave)),
        'Ề' => ('E', Some(Circumflex), Some(Grave)),
        'ế' => ('e', Some(Circumflex), Some(Acute)),
        'Ế' => ('E', Some(Circumflex), Some(Acute)),
        'ễ' => ('e', Some(Circumflex), Some(Tilde)),
        'Ễ' => ('E', Some(Circumflex), Some(Tilde)),
        'ể' => ('e', Some(Circumflex), Some(Hook)),
        'Ể' => ('E', Some(Circumflex), Some(Hook)),
        'ệ' => ('e', Some(Circumflex), Some(DotBelow)),
        'Ệ' => ('E', Some(Circumflex), Some(DotBelow)),

        'i' | 'I' => (ch, None, None),
        'ì' => ('i', None, Some(Grave)),
        'Ì' => ('I', None, Some(Grave)),
        'í' => ('i', None, Some(Acute)),
        'Í' => ('I', None, Some(Acute)),
        'ĩ' => ('i', None, Some(Tilde)),
        'Ĩ' => ('I', None, Some(Tilde)),
        'ỉ' => ('i', None, Some(Hook)),
        'Ỉ' => ('I', None, Some(Hook)),
        'ị' => ('i', None, Some(DotBelow)),
        'Ị' => ('I', None, Some(DotBelow)),

        'o' | 'O' => (ch, None, None),
        'ò' => ('o', None, Some(Grave)),
        'Ò' => ('O', None, Some(Grave)),
        'ó' => ('o', None, Some(Acute)),
        'Ó' => ('O', None, Some(Acute)),
        'õ' => ('o', None, Some(Tilde)),
        'Õ' => ('O', None, Some(Tilde)),
        'ỏ' => ('o', None, Some(Hook)),
        'Ỏ' => ('O', None, Some(Hook)),
        'ọ' => ('o', None, Some(DotBelow)),
        'Ọ' => ('O', None, Some(DotBelow)),
        'ô' => ('o', Some(Circumflex), None),
        'Ô' => ('O', Some(Circumflex), None),
        'ồ' => ('o', Some(Circumflex), Some(Grave)),
        'Ồ' => ('O', Some(Circumflex), Some(Grave)),
        'ố' => ('o', Some(Circumflex), Some(Acute)),
        'Ố' => ('O', Some(Circumflex), Some(Acute)),
        'ỗ' => ('o', Some(Circumflex), Some(Tilde)),
        'Ỗ' => ('O', Some(Circumflex), Some(Tilde)),
        'ổ' => ('o', Some(Circumflex), Some(Hook)),
        'Ổ' => ('O', Some(Circumflex), Some(Hook)),
        'ộ' => ('o', Some(Circumflex), Some(DotBelow)),
        'Ộ' => ('O', Some(Circumflex), Some(DotBelow)),
        'ơ' => ('o', Some(Horn), None),
        'Ơ' => ('O', Some(Horn), None),
        'ờ' => ('o', Some(Horn), Some(Grave)),
        'Ờ' => ('O', Some(Horn), Some(Grave)),
        'ớ' => ('o', Some(Horn), Some(Acute)),
        'Ớ' => ('O', Some(Horn), Some(Acute)),
        'ỡ' => ('o', Some(Horn), Some(Tilde)),
        'Ỡ' => ('O', Some(Horn), Some(Tilde)),
        'ở' => ('o', Some(Horn), Some(Hook)),
        'Ở' => ('O', Some(Horn), Some(Hook)),
        'ợ' => ('o', Some(Horn), Some(DotBelow)),
        'Ợ' => ('O', Some(Horn), Some(DotBelow)),

        'u' | 'U' => (ch, None, None),
        'ù' => ('u', None, Some(Grave)),
        'Ù' => ('U', None, Some(Grave)),
        'ú' => ('u', None, Some(Acute)),
        'Ú' => ('U', None, Some(Acute)),
        'ũ' => ('u', None, Some(Tilde)),
        'Ũ' => ('U', None, Some(Tilde)),
        'ủ' => ('u', None, Some(Hook)),
        'Ủ' => ('U', None, Some(Hook)),
        'ụ' => ('u', None, Some(DotBelow)),
        'Ụ' => ('U', None, Some(DotBelow)),
        'ư' => ('u', Some(Horn), None),
        'Ư' => ('U', Some(Horn), None),
        'ừ' => ('u', Some(Horn), Some(Grave)),
        'Ừ' => ('U', Some(Horn), Some(Grave)),
        'ứ' => ('u', Some(Horn), Some(Acute)),
        'Ứ' => ('U', Some(Horn), Some(Acute)),
        'ữ' => ('u', Some(Horn), Some(Tilde)),
        'Ữ' => ('U', Some(Horn), Some(Tilde)),
        'ử' => ('u', Some(Horn), Some(Hook)),
        'Ử' => ('U', Some(Horn), Some(Hook)),
        'ự' => ('u', Some(Horn), Some(DotBelow)),
        'Ự' => ('U', Some(Horn), Some(DotBelow)),

        'y' | 'Y' => (ch, None, None),
        'ỳ' => ('y', None, Some(Grave)),
        'Ỳ' => ('Y', None, Some(Grave)),
        'ý' => ('y', None, Some(Acute)),
        'Ý' => ('Y', None, Some(Acute)),
        'ỹ' => ('y', None, Some(Tilde)),
        'Ỹ' => ('Y', None, Some(Tilde)),
        'ỷ' => ('y', None, Some(Hook)),
        'Ỷ' => ('Y', None, Some(Hook)),
        'ỵ' => ('y', None, Some(DotBelow)),
        'Ỵ' => ('Y', None, Some(DotBelow)),
        _ => return None,
    })
}

fn compose_vn_vowel(base: char, shape: Option<VnShape>, tone: Option<VnTone>) -> Option<char> {
    use VnShape::*;
    use VnTone::*;
    Some(match (base, shape, tone) {
        ('a', None, None) => 'a',
        ('A', None, None) => 'A',
        ('a', None, Some(Grave)) => 'à',
        ('A', None, Some(Grave)) => 'À',
        ('a', None, Some(Acute)) => 'á',
        ('A', None, Some(Acute)) => 'Á',
        ('a', None, Some(Tilde)) => 'ã',
        ('A', None, Some(Tilde)) => 'Ã',
        ('a', None, Some(Hook)) => 'ả',
        ('A', None, Some(Hook)) => 'Ả',
        ('a', None, Some(DotBelow)) => 'ạ',
        ('A', None, Some(DotBelow)) => 'Ạ',
        ('a', Some(Circumflex), None) => 'â',
        ('A', Some(Circumflex), None) => 'Â',
        ('a', Some(Circumflex), Some(Grave)) => 'ầ',
        ('A', Some(Circumflex), Some(Grave)) => 'Ầ',
        ('a', Some(Circumflex), Some(Acute)) => 'ấ',
        ('A', Some(Circumflex), Some(Acute)) => 'Ấ',
        ('a', Some(Circumflex), Some(Tilde)) => 'ẫ',
        ('A', Some(Circumflex), Some(Tilde)) => 'Ẫ',
        ('a', Some(Circumflex), Some(Hook)) => 'ẩ',
        ('A', Some(Circumflex), Some(Hook)) => 'Ẩ',
        ('a', Some(Circumflex), Some(DotBelow)) => 'ậ',
        ('A', Some(Circumflex), Some(DotBelow)) => 'Ậ',
        ('a', Some(Breve), None) => 'ă',
        ('A', Some(Breve), None) => 'Ă',
        ('a', Some(Breve), Some(Grave)) => 'ằ',
        ('A', Some(Breve), Some(Grave)) => 'Ằ',
        ('a', Some(Breve), Some(Acute)) => 'ắ',
        ('A', Some(Breve), Some(Acute)) => 'Ắ',
        ('a', Some(Breve), Some(Tilde)) => 'ẵ',
        ('A', Some(Breve), Some(Tilde)) => 'Ẵ',
        ('a', Some(Breve), Some(Hook)) => 'ẳ',
        ('A', Some(Breve), Some(Hook)) => 'Ẳ',
        ('a', Some(Breve), Some(DotBelow)) => 'ặ',
        ('A', Some(Breve), Some(DotBelow)) => 'Ặ',

        ('e', None, None) => 'e',
        ('E', None, None) => 'E',
        ('e', None, Some(Grave)) => 'è',
        ('E', None, Some(Grave)) => 'È',
        ('e', None, Some(Acute)) => 'é',
        ('E', None, Some(Acute)) => 'É',
        ('e', None, Some(Tilde)) => 'ẽ',
        ('E', None, Some(Tilde)) => 'Ẽ',
        ('e', None, Some(Hook)) => 'ẻ',
        ('E', None, Some(Hook)) => 'Ẻ',
        ('e', None, Some(DotBelow)) => 'ẹ',
        ('E', None, Some(DotBelow)) => 'Ẹ',
        ('e', Some(Circumflex), None) => 'ê',
        ('E', Some(Circumflex), None) => 'Ê',
        ('e', Some(Circumflex), Some(Grave)) => 'ề',
        ('E', Some(Circumflex), Some(Grave)) => 'Ề',
        ('e', Some(Circumflex), Some(Acute)) => 'ế',
        ('E', Some(Circumflex), Some(Acute)) => 'Ế',
        ('e', Some(Circumflex), Some(Tilde)) => 'ễ',
        ('E', Some(Circumflex), Some(Tilde)) => 'Ễ',
        ('e', Some(Circumflex), Some(Hook)) => 'ể',
        ('E', Some(Circumflex), Some(Hook)) => 'Ể',
        ('e', Some(Circumflex), Some(DotBelow)) => 'ệ',
        ('E', Some(Circumflex), Some(DotBelow)) => 'Ệ',

        ('i', None, None) => 'i',
        ('I', None, None) => 'I',
        ('i', None, Some(Grave)) => 'ì',
        ('I', None, Some(Grave)) => 'Ì',
        ('i', None, Some(Acute)) => 'í',
        ('I', None, Some(Acute)) => 'Í',
        ('i', None, Some(Tilde)) => 'ĩ',
        ('I', None, Some(Tilde)) => 'Ĩ',
        ('i', None, Some(Hook)) => 'ỉ',
        ('I', None, Some(Hook)) => 'Ỉ',
        ('i', None, Some(DotBelow)) => 'ị',
        ('I', None, Some(DotBelow)) => 'Ị',

        ('o', None, None) => 'o',
        ('O', None, None) => 'O',
        ('o', None, Some(Grave)) => 'ò',
        ('O', None, Some(Grave)) => 'Ò',
        ('o', None, Some(Acute)) => 'ó',
        ('O', None, Some(Acute)) => 'Ó',
        ('o', None, Some(Tilde)) => 'õ',
        ('O', None, Some(Tilde)) => 'Õ',
        ('o', None, Some(Hook)) => 'ỏ',
        ('O', None, Some(Hook)) => 'Ỏ',
        ('o', None, Some(DotBelow)) => 'ọ',
        ('O', None, Some(DotBelow)) => 'Ọ',
        ('o', Some(Circumflex), None) => 'ô',
        ('O', Some(Circumflex), None) => 'Ô',
        ('o', Some(Circumflex), Some(Grave)) => 'ồ',
        ('O', Some(Circumflex), Some(Grave)) => 'Ồ',
        ('o', Some(Circumflex), Some(Acute)) => 'ố',
        ('O', Some(Circumflex), Some(Acute)) => 'Ố',
        ('o', Some(Circumflex), Some(Tilde)) => 'ỗ',
        ('O', Some(Circumflex), Some(Tilde)) => 'Ỗ',
        ('o', Some(Circumflex), Some(Hook)) => 'ổ',
        ('O', Some(Circumflex), Some(Hook)) => 'Ổ',
        ('o', Some(Circumflex), Some(DotBelow)) => 'ộ',
        ('O', Some(Circumflex), Some(DotBelow)) => 'Ộ',
        ('o', Some(Horn), None) => 'ơ',
        ('O', Some(Horn), None) => 'Ơ',
        ('o', Some(Horn), Some(Grave)) => 'ờ',
        ('O', Some(Horn), Some(Grave)) => 'Ờ',
        ('o', Some(Horn), Some(Acute)) => 'ớ',
        ('O', Some(Horn), Some(Acute)) => 'Ớ',
        ('o', Some(Horn), Some(Tilde)) => 'ỡ',
        ('O', Some(Horn), Some(Tilde)) => 'Ỡ',
        ('o', Some(Horn), Some(Hook)) => 'ở',
        ('O', Some(Horn), Some(Hook)) => 'Ở',
        ('o', Some(Horn), Some(DotBelow)) => 'ợ',
        ('O', Some(Horn), Some(DotBelow)) => 'Ợ',

        ('u', None, None) => 'u',
        ('U', None, None) => 'U',
        ('u', None, Some(Grave)) => 'ù',
        ('U', None, Some(Grave)) => 'Ù',
        ('u', None, Some(Acute)) => 'ú',
        ('U', None, Some(Acute)) => 'Ú',
        ('u', None, Some(Tilde)) => 'ũ',
        ('U', None, Some(Tilde)) => 'Ũ',
        ('u', None, Some(Hook)) => 'ủ',
        ('U', None, Some(Hook)) => 'Ủ',
        ('u', None, Some(DotBelow)) => 'ụ',
        ('U', None, Some(DotBelow)) => 'Ụ',
        ('u', Some(Horn), None) => 'ư',
        ('U', Some(Horn), None) => 'Ư',
        ('u', Some(Horn), Some(Grave)) => 'ừ',
        ('U', Some(Horn), Some(Grave)) => 'Ừ',
        ('u', Some(Horn), Some(Acute)) => 'ứ',
        ('U', Some(Horn), Some(Acute)) => 'Ứ',
        ('u', Some(Horn), Some(Tilde)) => 'ữ',
        ('U', Some(Horn), Some(Tilde)) => 'Ữ',
        ('u', Some(Horn), Some(Hook)) => 'ử',
        ('U', Some(Horn), Some(Hook)) => 'Ử',
        ('u', Some(Horn), Some(DotBelow)) => 'ự',
        ('U', Some(Horn), Some(DotBelow)) => 'Ự',

        ('y', None, None) => 'y',
        ('Y', None, None) => 'Y',
        ('y', None, Some(Grave)) => 'ỳ',
        ('Y', None, Some(Grave)) => 'Ỳ',
        ('y', None, Some(Acute)) => 'ý',
        ('Y', None, Some(Acute)) => 'Ý',
        ('y', None, Some(Tilde)) => 'ỹ',
        ('Y', None, Some(Tilde)) => 'Ỹ',
        ('y', None, Some(Hook)) => 'ỷ',
        ('Y', None, Some(Hook)) => 'Ỷ',
        ('y', None, Some(DotBelow)) => 'ỵ',
        ('Y', None, Some(DotBelow)) => 'Ỵ',
        _ => return None,
    })
}

/// Compose Vietnamese NFD combining marks into NFC form.
pub fn nfc_vietnamese(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut iter = raw.chars().peekable();
    while let Some(ch) = iter.next() {
        if let Some((base, mut shape, mut tone)) = decompose_vn_vowel(ch) {
            let mut trailing = Vec::new();
            while let Some(&next) = iter.peek() {
                if let Some(s) = combining_shape(next)
                    && shape.is_none()
                    && compose_vn_vowel(base, Some(s), tone).is_some()
                {
                    shape = Some(s);
                    iter.next();
                } else if let Some(t) = combining_tone(next)
                    && tone.is_none()
                    && compose_vn_vowel(base, shape, Some(t)).is_some()
                {
                    tone = Some(t);
                    iter.next();
                } else if ('\u{0300}'..='\u{036F}').contains(&next) {
                    trailing.push(next);
                    iter.next();
                } else {
                    break;
                }
            }
            if let Some(composed) = compose_vn_vowel(base, shape, tone) {
                out.push(composed);
            } else {
                out.push(ch);
            }
            for extra in trailing {
                out.push(extra);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Normalize an Excel header or mapping key:
/// - Composes Vietnamese NFD combining marks (including `a\u{0323}` -> `ạ`, `ê\u{0323}` -> `ệ`,
///   and all Vietnamese vowel+shape+tone combinations) into NFC.
/// - Replaces newlines, tabs, NBSP, and other whitespace with spaces, collapsing repeated spaces.
/// - Trims leading/trailing whitespace and lowercases.
pub fn normalize_header_key(raw: &str) -> String {
    let composed = nfc_vietnamese(raw);
    let mut collapsed = String::with_capacity(composed.len());
    let mut prev_space = true;
    for ch in composed.chars() {
        if ch.is_whitespace() || ch == '\u{00A0}' {
            if !prev_space {
                collapsed.push(' ');
                prev_space = true;
            }
        } else {
            collapsed.push(ch);
            prev_space = false;
        }
    }
    collapsed.trim_end().to_lowercase()
}

fn is_standard_display_column(header: &str) -> bool {
    let norm = normalize_header_key(header);
    STANDARD_DISPLAY_COLUMNS
        .iter()
        .any(|&col| normalize_header_key(col) == norm)
}

/// Non-fatal header diagnostics: Excel columns not in `mapping.columns` that will be ignored.
///
/// Returns at most one combined [`Msg`] (`LOG_UNMAPPED_COLUMNS`).
pub fn check_headers(headers: &[String], mapping: &MappingConfig) -> Vec<Msg> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut extra: Vec<&str> = Vec::new();
    for h in headers {
        if !h.is_empty()
            && !is_standard_display_column(h)
            && !mapping.columns.contains_key(h)
            && seen.insert(h.as_str())
        {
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

fn row_at_1based(range: &calamine::Range<Data>, row_1based: usize) -> Option<&[Data]> {
    let start_row = range.start().map(|(r, _)| r as usize).unwrap_or(0);
    let min_row_1based = start_row + 1;
    if row_1based < min_row_1based {
        return None;
    }
    range.rows().nth(row_1based - min_row_1based)
}

struct MappingHeaderLookup<'a> {
    norm_to_canonical: HashMap<String, &'a str>,
    norm_id: String,
}

impl<'a> MappingHeaderLookup<'a> {
    fn new(mapping: &'a MappingConfig) -> Self {
        let mut norm_to_canonical = HashMap::with_capacity(mapping.columns.len());
        for key in mapping.columns.keys() {
            norm_to_canonical
                .entry(normalize_header_key(key))
                .or_insert(key.as_str());
        }
        let norm_id = normalize_header_key(&mapping.identifier.column);
        Self {
            norm_to_canonical,
            norm_id,
        }
    }

    fn resolve_leaf_only(&self, leaf: &str, mapping: &MappingConfig) -> String {
        if leaf.is_empty() {
            return String::new();
        }
        if mapping.columns.contains_key(leaf) {
            return leaf.to_string();
        }
        let norm_leaf = normalize_header_key(leaf);
        if let Some(&canon) = self.norm_to_canonical.get(&norm_leaf) {
            return canon.to_string();
        }
        if !self.norm_id.is_empty() && norm_leaf == self.norm_id {
            return mapping.identifier.column.clone();
        }
        nfc_vietnamese(leaf)
    }
}

fn resolve_headers_at_row(
    range: &calamine::Range<Data>,
    header_row_1based: usize,
    mapping: &MappingConfig,
) -> Vec<String> {
    let lookup = MappingHeaderLookup::new(mapping);
    let Some(leaf_cells) = row_at_1based(range, header_row_1based) else {
        return Vec::new();
    };

    if header_row_1based < 3 {
        return leaf_cells
            .iter()
            .map(|c| {
                let h = clean_header(c);
                lookup.resolve_leaf_only(&h, mapping)
            })
            .collect();
    }

    let section_cells = row_at_1based(range, header_row_1based - 2).unwrap_or(&[]);
    let subgroup_cells = row_at_1based(range, header_row_1based - 1).unwrap_or(&[]);
    let col_count = section_cells
        .len()
        .max(subgroup_cells.len())
        .max(leaf_cells.len());

    let mut resolved = Vec::with_capacity(col_count);
    let mut current_subgroup = String::new();

    for c in 0..col_count {
        let sec_text = section_cells.get(c).map(clean_header).unwrap_or_default();
        if !sec_text.is_empty() {
            current_subgroup.clear();
        }
        let sub_text = subgroup_cells.get(c).map(clean_header).unwrap_or_default();
        if !sub_text.is_empty() {
            current_subgroup = sub_text.clone();
        }
        let leaf = leaf_cells.get(c).map(clean_header).unwrap_or_default();

        let header = if !current_subgroup.is_empty() && !leaf.is_empty() {
            let composite = normalize_header_key(&format!("{current_subgroup} > {leaf}"));
            if let Some(&canon) = lookup.norm_to_canonical.get(&composite) {
                canon.to_string()
            } else {
                lookup.resolve_leaf_only(&leaf, mapping)
            }
        } else if leaf.is_empty() && !sub_text.is_empty() {
            let norm_sub = normalize_header_key(&sub_text);
            if let Some(&canon) = lookup.norm_to_canonical.get(&norm_sub) {
                canon.to_string()
            } else {
                nfc_vietnamese(&sub_text)
            }
        } else {
            lookup.resolve_leaf_only(&leaf, mapping)
        };
        resolved.push(header);
    }

    resolved
}

fn header_row_match_score(
    range: &calamine::Range<Data>,
    row_1based: usize,
    mapping: &MappingConfig,
) -> (bool, usize) {
    let headers = resolve_headers_at_row(range, row_1based, mapping);
    let mut has_id = false;
    let mut matched_cols = 0usize;
    for h in &headers {
        if h.is_empty() {
            continue;
        }
        if !mapping.identifier.column.is_empty() && h == &mapping.identifier.column {
            has_id = true;
        }
        if mapping.columns.contains_key(h) {
            matched_cols += 1;
        }
    }
    (has_id, matched_cols)
}

/// Resolve the 1-based Excel header row for `range`, auto-detecting:
/// - Row 1 (1-row `failed_rows.xlsx` / flat workbooks)
/// - Row 2 (3-row legacy template)
/// - Row 3 (4-row official generated template)
/// - Row 4 (5-row official workbook with Row 1 title banner, e.g. `DS_Kham_Suc_Khoe_New.xlsx`)
pub fn resolve_header_row(range: &calamine::Range<Data>, mapping: &MappingConfig) -> usize {
    if mapping.header_row != 1 {
        return mapping.header_row;
    }

    let mut best_multi_match: Option<(usize, usize)> = None;
    for candidate in [1usize, 2, 3, 4] {
        let (has_id, matched_cols) = header_row_match_score(range, candidate, mapping);
        if has_id {
            return candidate;
        }
        if matched_cols >= 2
            && best_multi_match.is_none_or(|(_, best_cols)| matched_cols > best_cols)
        {
            best_multi_match = Some((candidate, matched_cols));
        }
    }

    best_multi_match.map_or(mapping.header_row, |(row, _)| row)
}

/// Return `true` when `row_cells` (aligned with `headers`) looks like an inline template hint row.
pub fn is_template_hint_row(
    row_cells: &[Data],
    headers: &[String],
    mapping: &MappingConfig,
) -> bool {
    let mut id_cell_text = String::new();
    let mut mapped_hint_matches = 0usize;

    for (header, cell) in headers.iter().zip(row_cells.iter()) {
        if header.is_empty() {
            continue;
        }
        let text = data_to_cell_value(cell).to_raw_string();
        let trimmed = nfc_vietnamese(text.trim());

        if header == &mapping.identifier.column {
            id_cell_text = trimmed.clone();
            if IDENTIFIER_HINT_MARKERS.iter().any(|m| trimmed.contains(m)) {
                return true;
            }
        }

        if mapping.columns.contains_key(header)
            && HINT_ROW_MARKERS.iter().any(|m| trimmed.contains(m))
        {
            mapped_hint_matches += 1;
        }
    }

    let id_is_plain_token =
        !id_cell_text.is_empty() && !id_cell_text.chars().any(char::is_whitespace);

    !id_is_plain_token && mapped_hint_matches >= 2
}

fn check_columns(
    headers: &[String],
    mapping: &MappingConfig,
    path: &Path,
) -> Result<(), NexaError> {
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
        return Err(NexaError::config_msg(msg));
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
        return Err(NexaError::config_msg(msg));
    }

    Ok(())
}

/// Read all non-empty data rows from an already-loaded worksheet `range` according to `mapping`.
///
/// `path_label` is used only for diagnostic messages (missing/duplicate columns or missing header
/// row). If `on_warning` is provided, non-fatal header diagnostics (unmapped Excel columns) are
/// emitted through it at most once.
pub fn read_rows_from_range<F>(
    path_label: &Path,
    range: &Range<Data>,
    mapping: &MappingConfig,
    on_warning: Option<F>,
) -> Result<Vec<RawRow>, NexaError>
where
    F: FnMut(Msg),
{
    map_rows_from_range(
        path_label,
        range,
        mapping,
        None,
        on_warning,
        |_| true,
        make_raw_row,
    )
}

/// Retain only mapped cells and caller-selected context columns for lookups.
/// Check headers, hint rows and blank rows against the entire original range.
/// Use the original range, not these projected rows, to write a workbook copy.
pub fn read_lookup_rows_from_range(
    path_label: &Path,
    range: &Range<Data>,
    mapping: &MappingConfig,
    keep_context: impl Fn(&str) -> bool,
) -> Result<Vec<RawRow>, NexaError> {
    map_rows_from_range(
        path_label,
        range,
        mapping,
        None,
        None::<fn(Msg)>,
        |header| mapping.columns.contains_key(header) || keep_context(header),
        make_raw_row,
    )
}

fn make_raw_row(
    row_index: usize,
    headers: &[String],
    cells: IndexMap<String, CellValue>,
) -> RawRow {
    RawRow::new(row_index, headers.to_vec(), cells)
}

fn map_rows_from_range<F, T>(
    path_label: &Path,
    range: &Range<Data>,
    mapping: &MappingConfig,
    limit: Option<usize>,
    mut on_warning: Option<F>,
    keep_header: impl Fn(&str) -> bool,
    mut make_row: impl FnMut(usize, &[String], IndexMap<String, CellValue>) -> T,
) -> Result<Vec<T>, NexaError>
where
    F: FnMut(Msg),
{
    let effective_header_row = resolve_header_row(range, mapping);
    let start_row = range.start().map(|(r, _)| r as usize).unwrap_or(0);
    let headers = resolve_headers_at_row(range, effective_header_row, mapping);
    if headers.is_empty() {
        return Err(NexaError::Config(format!(
            "No header row found at row {} in {}",
            effective_header_row,
            path_label.display()
        )));
    }
    // Check the schema before passing any cells to a consumer.
    check_columns(&headers, mapping, path_label)?;
    // Keep the original indices, including gaps. Evaluate the projection once per sheet.
    let selected: Vec<_> = headers
        .iter()
        .map(|h| (!h.is_empty() && keep_header(h)).then_some(h))
        .collect();
    let ordered_headers: Vec<_> = selected.iter().filter_map(|h| h.cloned()).collect();
    let mut rows = Vec::new();

    for (offset, row_cells) in range.rows().enumerate() {
        let r_idx = start_row + offset + 1; // 1-based Excel row index
        if r_idx <= effective_header_row {
            continue;
        }
        // Count the same nonblank data rows as truncating the finished vector.
        // Even a zero limit must still check headers and emit diagnostics below.
        if limit == Some(rows.len()) {
            break;
        }
        if effective_header_row >= 2
            && r_idx == effective_header_row + 1
            && is_template_hint_row(row_cells, &headers, mapping)
        {
            continue;
        }
        let values: Vec<CellValue> = row_cells.iter().map(data_to_cell_value).collect();
        if values.iter().all(CellValue::is_blank) {
            continue;
        }
        let mut raw: IndexMap<String, CellValue> = IndexMap::with_capacity(ordered_headers.len());
        for (header, value) in selected.iter().copied().zip(values) {
            if let Some(header) = header {
                raw.insert(header.clone(), value);
            }
        }
        rows.push(make_row(r_idx, &ordered_headers, raw));
    }

    if let Some(cb) = on_warning.as_mut() {
        for warning in check_headers(&headers, mapping) {
            cb(warning);
        }
    }

    Ok(rows)
}

/// Read all non-empty data rows from `path` according to `mapping`.
///
/// If `on_warning` is provided, non-fatal header diagnostics (unmapped Excel columns) are
/// emitted through it at most once.
pub fn read_rows<F>(
    path: &Path,
    mapping: &MappingConfig,
    on_warning: Option<F>,
) -> Result<Vec<RawRow>, NexaError>
where
    F: FnMut(Msg),
{
    read_rows_with_limit(path, mapping, None, on_warning)
}

/// Read at most `limit` data rows, skipping blanks and template hints.
/// Calamine loads the sheet range, but only selected rows become owned [`RawRow`]s.
pub fn read_rows_with_limit<F>(
    path: &Path,
    mapping: &MappingConfig,
    limit: Option<usize>,
    on_warning: Option<F>,
) -> Result<Vec<RawRow>, NexaError>
where
    F: FnMut(Msg),
{
    map_rows(path, mapping, limit, on_warning, make_raw_row)
}

/// Share sheet selection, header checks and row filtering with validation.
/// Only callers that need reports or deduplication build the display strings.
pub(super) fn map_rows<F, T>(
    path: &Path,
    mapping: &MappingConfig,
    limit: Option<usize>,
    on_warning: Option<F>,
    make_row: impl FnMut(usize, &[String], IndexMap<String, CellValue>) -> T,
) -> Result<Vec<T>, NexaError>
where
    F: FnMut(Msg),
{
    if !path.exists() {
        return Err(NexaError::Config(format!(
            "Excel file not found: {}",
            path.display()
        )));
    }

    let mut wb = open_workbook_auto(path).map_err(|err| {
        NexaError::Config(format!(
            "Failed to open Excel file {}: {err}",
            path.display()
        ))
    })?;

    let sheet_names: Vec<String> = wb.sheet_names().to_vec();
    let sheet_name = match &mapping.sheet {
        Some(requested) => {
            if !sheet_names.iter().any(|s| s == requested) {
                return Err(NexaError::Config(format!(
                    "Sheet '{}' not found. Available: {:?}",
                    requested, sheet_names
                )));
            }
            requested.clone()
        }
        None => sheet_names.first().cloned().ok_or_else(|| {
            NexaError::Config(format!("Workbook has no sheets: {}", path.display()))
        })?,
    };

    let range = wb.worksheet_range(&sheet_name).map_err(|err| {
        NexaError::Config(format!(
            "Failed to read sheet '{}' in {}: {err}",
            sheet_name,
            path.display()
        ))
    })?;

    map_rows_from_range(path, &range, mapping, limit, on_warning, |_| true, make_row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::{ColumnSpec, ColumnType, IdentifierSpec};
    use rust_xlsxwriter::Workbook;
    use tempfile::tempdir;

    #[test]
    fn parse_dedup_key_round_trips_and_requires_a_separator() {
        for (identifier, secondary) in [
            ("001090000001", "2026-12-07"),
            ("001090000001", ""),
            (r"syn|id\", r"example\|value"),
            ("", ""),
        ] {
            let key = make_dedup_key(Some(identifier), Some(secondary));
            assert_eq!(
                parse_dedup_key(&key),
                Some((identifier.to_owned(), secondary.to_owned()))
            );
        }
        assert_eq!(parse_dedup_key(r"missing\|separator"), None);
        assert_eq!(
            parse_dedup_key(r"unknown\x|"),
            Some(("unknownx".to_owned(), String::new()))
        );
    }
    fn sample_mapping() -> MappingConfig {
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
            "Ngày khám".to_string(),
            ColumnSpec {
                target: "examinationDate".to_string(),
                col_type: ColumnType::Datetime,
                required: true,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: Some("07:00:00".to_string()),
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
            sheet: None,
            header_row: 1,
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
    fn check_headers_ignores_standard_display_columns_only() {
        let mapping = sample_mapping();
        let headers = vec![
            "STT".to_string(),
            "Họ và tên".to_string(),
            "Ngày tháng năm sinh".to_string(),
            "Giới tính".to_string(),
            "Mã định danh".to_string(),
            "Ngày khám".to_string(),
            "Mạch".to_string(),
        ];
        assert!(check_headers(&headers, &mapping).is_empty());

        let mut with_extra = headers;
        with_extra.push("Ghi chú lạ".to_string());
        let warnings = check_headers(&with_extra, &mapping);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].code, MessageCode::LogUnmappedColumns);
    }

    #[test]
    fn read_rows_detects_three_row_template_and_preserves_excel_row_indices() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("three_row.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        // Row 1 (0): section banners
        ws.write_string(0, 0, "THÔNG TIN HÀNH CHÍNH").unwrap();
        ws.write_string(0, 5, "KHÁM THỂ LỰC").unwrap();
        // Row 2 (1): actual headers with standard display columns
        for (c, h) in [
            "STT",
            "Họ và tên",
            "Ngày tháng năm sinh",
            "Giới tính",
            "Mã định danh",
            "Ngày khám",
            "Mạch",
        ]
        .iter()
        .enumerate()
        {
            ws.write_string(1, c as u16, *h).unwrap();
        }
        // Row 3 (2): inline hints
        ws.write_string(2, 0, "Tự động\n(không nhập)").unwrap();
        ws.write_string(2, 4, "CCCD / thẻ BHYT\n(bắt buộc)")
            .unwrap();
        ws.write_string(2, 5, "dd/mm/yyyy\n(bắt buộc)").unwrap();
        ws.write_string(2, 6, "Số nguyên\n30–220 l/ph").unwrap();
        // Row 4 (3): data row 1
        ws.write_number(3, 0, 1.0).unwrap();
        ws.write_string(3, 1, "Nguyễn Văn An").unwrap();
        ws.write_string(3, 4, "027148003240").unwrap();
        ws.write_string(3, 5, "17/06/2026").unwrap();
        ws.write_number(3, 6, 80.0).unwrap();
        wb.save(&path).unwrap();

        let mapping = sample_mapping();
        let mut warnings = Vec::new();
        let rows = read_rows(&path, &mapping, Some(|m| warnings.push(m))).unwrap();

        assert!(warnings.is_empty());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].row_index, 4);
        assert_eq!(rows[0].cell_str("Mã định danh"), Some("027148003240"));
        assert_eq!(rows[0].cell_str("Mạch"), Some("80"));
    }

    #[test]
    fn limited_reads_count_only_data_and_preserve_indices_cells_and_warnings() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("limited.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.write_string(0, 0, "Section").unwrap();
        for (col, header) in [
            "Mã định danh",
            "Ngày khám",
            "Mạch",
            OFFICIAL_FACILITY_COLUMN_HEADER,
            "Extra",
        ]
        .iter()
        .enumerate()
        {
            ws.write_string(1, col as u16, *header).unwrap();
        }
        ws.write_string(2, 0, "CCCD\n(bắt buộc)").unwrap();
        ws.write_string(3, 0, "  ").unwrap();
        ws.write_string(4, 0, "001").unwrap();
        ws.write_number(4, 2, 70.0).unwrap();
        ws.write_string(4, 3, "facility-a").unwrap();
        // The next physical row is empty. A row missing a required value still counts.
        ws.write_string(6, 3, "facility-b").unwrap();
        ws.write_string(7, 0, "003").unwrap();
        wb.save(&path).unwrap();

        let mapping = sample_mapping();
        let mut warnings = Vec::new();
        let all = read_rows(&path, &mapping, Some(|m| warnings.push(m))).unwrap();
        assert_eq!(
            all.iter().map(|r| r.row_index).collect::<Vec<_>>(),
            [5, 7, 8]
        );
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            all[1].cell_str(OFFICIAL_FACILITY_COLUMN_HEADER),
            Some("facility-b")
        );
        for limit in [0, 1, 2, 3, usize::MAX] {
            let mut actual_warnings = Vec::new();
            let rows = read_rows_with_limit(
                &path,
                &mapping,
                Some(limit),
                Some(|m| actual_warnings.push(m)),
            )
            .unwrap();
            assert_eq!(rows, all[..limit.min(all.len())]);
            assert_eq!(actual_warnings, warnings);
        }
    }

    #[test]
    fn zero_limit_still_rejects_missing_and_duplicate_headers() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("bad-headers.xlsx");
        for (last, expected) in [
            (None, MessageCode::FileMissingColumns),
            (Some("Mạch"), MessageCode::FileDuplicateColumns),
        ] {
            let mut wb = Workbook::new();
            let ws = wb.add_worksheet();
            ws.write_string(0, 0, "Mã định danh").unwrap();
            ws.write_string(0, 1, "Ngày khám").unwrap();
            if let Some(name) = last {
                ws.write_string(0, 2, name).unwrap();
                ws.write_string(0, 3, name).unwrap();
            }
            ws.write_string(1, 0, "001").unwrap();
            wb.save(&path).unwrap();
            let err = read_rows_with_limit::<fn(Msg)>(&path, &sample_mapping(), Some(0), None)
                .unwrap_err();
            assert_eq!(err.msg().unwrap().code, expected);
        }
    }

    #[test]
    fn read_rows_keeps_one_row_template_data_at_row_two() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("one_row.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        ws.write_string(0, 0, "Mã định danh").unwrap();
        ws.write_string(0, 1, "Ngày khám").unwrap();
        ws.write_string(0, 2, "Mạch").unwrap();
        ws.write_string(1, 0, "027148003240").unwrap();
        ws.write_string(1, 1, "17/06/2026").unwrap();
        ws.write_number(1, 2, 75.0).unwrap();
        wb.save(&path).unwrap();

        let mapping = sample_mapping();
        let rows = read_rows::<fn(Msg)>(&path, &mapping, None).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].row_index, 2);
    }

    #[test]
    fn is_template_hint_row_does_not_false_positive_on_real_id_row() {
        let mapping = sample_mapping();
        let headers = vec![
            "Mã định danh".to_string(),
            "Ngày khám".to_string(),
            "Mạch".to_string(),
        ];
        // Even if two mapped cells happen to contain newlines or marker text, a plain ID token
        // keeps it classified as real data.
        let real_row = vec![
            Data::String("027148003240".to_string()),
            Data::String("line1\nline2".to_string()),
            Data::String("Mặc định:\n80".to_string()),
        ];
        assert!(!is_template_hint_row(&real_row, &headers, &mapping));

        let hint_row = vec![
            Data::Empty,
            Data::String("dd/mm/yyyy\n(bắt buộc)".to_string()),
            Data::String("Số nguyên\n30–220".to_string()),
        ];
        assert!(is_template_hint_row(&hint_row, &headers, &mapping));
    }

    #[test]
    fn lookup_rows_keep_indices_context_and_rows_populated_only_outside_the_mapping() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("lookup.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        for (col, h) in [
            "Notes",
            "Mã định danh",
            "Extra",
            "Ngày khám",
            "Mạch",
            "Context",
        ]
        .iter()
        .enumerate()
        {
            ws.write_string(0, col as u16, *h).unwrap();
        }
        ws.write_string(1, 0, "nonblank outside lookup").unwrap();
        ws.write_string(2, 2, "  ").unwrap();
        ws.write_string(3, 1, "001").unwrap();
        ws.write_string(3, 3, "17/06/2026").unwrap();
        ws.write_number(3, 4, 75.0).unwrap();
        ws.write_string(3, 5, "FAC-1").unwrap();
        wb.save(&path).unwrap();
        let mapping = sample_mapping();
        let mut workbook = open_workbook_auto(&path).unwrap();
        let range = workbook.worksheet_range_at(0).unwrap().unwrap();
        let rows =
            read_lookup_rows_from_range(&path, &range, &mapping, |h| h == "Context").unwrap();
        let all = read_rows_from_range::<fn(Msg)>(&path, &range, &mapping, None).unwrap();
        assert_eq!(rows.iter().map(|r| r.row_index).collect::<Vec<_>>(), [2, 4]);
        assert_eq!(rows.len(), all.len());
        for (row, full) in rows.iter().zip(&all) {
            assert_eq!(
                row.headers,
                ["Mã định danh", "Ngày khám", "Mạch", "Context"]
            );
            assert_eq!(row.raw.len(), 4);
            assert_eq!(row.raw_strings.len(), 4);
            assert_eq!(row.dedup_key(&mapping), full.dedup_key(&mapping));
            for name in &row.headers {
                assert_eq!(row.raw[name], full.raw[name]);
                assert_eq!(row.cell_str(name), full.cell_str(name));
            }
        }
        assert_eq!(rows[1].cell_str("Context"), Some("FAC-1"));
    }

    #[test]
    fn read_rows_from_range_matches_read_rows_and_omits_blank_headers() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("range_parity.xlsx");
        let mut wb = Workbook::new();
        let ws = wb.add_worksheet();
        // Header row with an intentionally blank column in the middle and an extra unmapped column
        ws.write_string(0, 0, "Mã định danh").unwrap();
        ws.write_string(0, 1, "Ngày khám").unwrap();
        // col 2 intentionally blank
        ws.write_string(0, 3, "Mạch").unwrap();
        ws.write_string(0, 4, "Cột lạ").unwrap();
        // Two data rows
        ws.write_string(1, 0, "001090000001").unwrap();
        ws.write_string(1, 1, "17/06/2026").unwrap();
        ws.write_string(1, 2, "ignored").unwrap();
        ws.write_number(1, 3, 72.0).unwrap();
        ws.write_string(1, 4, "extra1").unwrap();

        ws.write_string(2, 0, "001090000002").unwrap();
        ws.write_string(2, 1, "18/06/2026").unwrap();
        ws.write_number(2, 3, 78.0).unwrap();
        wb.save(&path).unwrap();

        let mapping = sample_mapping();
        let mut direct_warnings = Vec::new();
        let direct_rows = read_rows(&path, &mapping, Some(|m| direct_warnings.push(m))).unwrap();

        let mut loaded = open_workbook_auto(&path).unwrap();
        let first_sheet = loaded.sheet_names()[0].clone();
        let range = loaded.worksheet_range(&first_sheet).unwrap();
        let mut range_warnings = Vec::new();
        let range_rows =
            read_rows_from_range(&path, &range, &mapping, Some(|m| range_warnings.push(m)))
                .unwrap();

        assert_eq!(range_rows, direct_rows);
        assert_eq!(range_warnings, direct_warnings);
        assert_eq!(range_warnings.len(), 1);
        assert_eq!(range_warnings[0].code, MessageCode::LogUnmappedColumns);
        assert_eq!(range_rows.len(), 2);
        let expected_headers = vec![
            "Mã định danh".to_string(),
            "Ngày khám".to_string(),
            "Mạch".to_string(),
            "Cột lạ".to_string(),
        ];
        assert_eq!(range_rows[0].headers, expected_headers);
        assert_eq!(range_rows[1].headers, expected_headers);

        // Missing column diagnostic uses path_label file name
        let mut strict_mapping = mapping;
        strict_mapping.columns.insert(
            "Thiếu cột".to_string(),
            ColumnSpec {
                target: "temperature".to_string(),
                col_type: ColumnType::Float,
                required: false,
                out_format: "%d/%m/%Y %H:%M:%S".to_string(),
                default_time: None,
                options: Vec::new(),
                strict: None,
            },
        );
        let err = read_rows_from_range::<fn(Msg)>(
            Path::new("/virtual/labeled.xlsx"),
            &range,
            &strict_mapping,
            None,
        )
        .unwrap_err();
        let msg = err
            .msg()
            .expect("expected structured FileMissingColumns error");
        assert_eq!(msg.code, MessageCode::FileMissingColumns);
        assert_eq!(
            msg.params.get("name"),
            Some(&Value::String("labeled.xlsx".to_string()))
        );
    }
}
