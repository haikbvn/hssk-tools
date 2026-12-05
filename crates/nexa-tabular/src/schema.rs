//! Unified field metadata and payload validation traits (`RecordSchema`).
//!
//! Serves as the single source of truth shared across payload validation,
//! Excel coercion, dynamic template generation, and export field selection.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use nexa_platform::errors::NexaError;
use nexa_platform::events::{MessageCode, Msg};

/// Payload/workbook section to which a [`FieldMeta`] belongs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldSection {
    Root,
    RecordInfo,
    PatientDetail,
    Identifier,
}

/// Logical grouping used for template layout and UI field browsers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldGroup {
    General,
    PatientId,
    VisitInfo,
    Vitals,
    OrganSystems,
    LabAndImaging,
    Diagnosis,
    Costs,
}

/// Canonical domain data type of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    String,
    Integer,
    Float,
    Date,
    Money,
    Boolean,
}

/// Where a field's value originates during record export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportSource {
    ListSummary,
    RequiresDetailFetch,
}

/// Canonical default value when a field is omitted from input rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldDefault {
    None,
    ZeroInt,
    ZeroFloat,
    NormalText,
    Fixed(&'static str),
}

impl FieldDefault {
    /// Materialize this default into a JSON value using `normal_text` for [`FieldDefault::NormalText`].
    pub fn to_json_value(self, normal_text: &str) -> Value {
        match self {
            Self::None => Value::Null,
            Self::ZeroInt => Value::Number(0.into()),
            Self::ZeroFloat => serde_json::Number::from_f64(0.0)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            Self::NormalText => Value::String(normal_text.to_string()),
            Self::Fixed(s) => Value::String(s.to_string()),
        }
    }
}

/// Underlying typed representation for [`ExampleVal`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExampleValKind {
    Empty,
    Str(&'static str),
    Int(i64),
    Float(f64),
    Normal,
    DateTime {
        year: u16,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
    },
}

/// Example cell value attached to a [`FieldMeta`] for template generation and hover notes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExampleVal {
    kind: ExampleValKind,
}

impl ExampleVal {
    pub const EMPTY: Self = Self {
        kind: ExampleValKind::Empty,
    };

    pub const NORMAL: Self = Self {
        kind: ExampleValKind::Normal,
    };

    pub const fn str(value: &'static str) -> Self {
        Self {
            kind: ExampleValKind::Str(value),
        }
    }

    pub const fn int(value: i64) -> Self {
        Self {
            kind: ExampleValKind::Int(value),
        }
    }

    pub const fn float(value: f64) -> Self {
        Self {
            kind: ExampleValKind::Float(value),
        }
    }

    pub const fn datetime(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Self {
        Self {
            kind: ExampleValKind::DateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
            },
        }
    }

    pub const fn kind(&self) -> ExampleValKind {
        self.kind
    }

    /// Format this example value for display in a header hover note.
    pub fn formatted_for_note(&self, normal_text: &str) -> Option<String> {
        match self.kind {
            ExampleValKind::Empty => None,
            ExampleValKind::Str(s) => Some(s.to_string()),
            ExampleValKind::Int(i) => Some(i.to_string()),
            ExampleValKind::Float(f) => Some(format!("{f}")),
            ExampleValKind::Normal => Some(normal_text.to_string()),
            ExampleValKind::DateTime {
                year,
                month,
                day,
                hour,
                minute,
                ..
            } => Some(format!(
                "{day:02}/{month:02}/{year:04} {hour:02}:{minute:02}"
            )),
        }
    }
}

/// Static metadata describing one clinical record field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FieldMeta {
    pub id: &'static str,
    pub api_path: &'static str,
    pub section: FieldSection,
    pub group: FieldGroup,
    pub kind: FieldKind,
    pub default_value: FieldDefault,
    pub is_desc: bool,
    pub is_money: bool,
    pub soft_range: Option<(f64, f64)>,
    pub export_source: ExportSource,
    pub label_vi: &'static str,
    pub label_en: &'static str,
    pub hint_vi: &'static str,
    pub range_label_vi: &'static str,
    pub examples: [ExampleVal; 2],
}

/// High-level clinical workbook section for template banners, grouping, and guide navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TemplateSection {
    AdminInfo,
    PhysicalExam,
    ClinicalExam,
    Conclusion,
}

/// Well-known non-mapped contextual columns a module may prepend to templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtraColumnKind {
    AutoSequence,
    FullName,
    DateOfBirth,
    GenderCode,
}

/// Definition of a non-mapped contextual column in a generated workbook template.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TemplateExtraColumn {
    pub header: &'static str,
    pub section: TemplateSection,
    pub kind: ExtraColumnKind,
    pub width: f64,
    pub required: bool,
}

/// Cell alignment for columns in an [`Official4RowLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficialCellAlign {
    LeftIndent,
    Center,
}

/// Dropdown validation source for a column in an [`Official4RowLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficialColumnDropdown {
    None,
    Inline {
        options: &'static [&'static str],
        strict: bool,
    },
    ProvinceRef,
    WardCascadeRef {
        province_col: u16,
    },
    JobRef,
    ExamObjectRef,
}

/// Top-row major section span and color palette in an [`Official4RowLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialSectionSpan {
    pub title: &'static str,
    pub description: &'static str,
    pub start_col: u16,
    pub end_col: u16,
    pub merge_rows_1_2: bool,
    pub banner_bg: u32,
    pub header_bg: u32,
    pub hint_bg: u32,
    pub border_color: u32,
}

/// Row-2 sub-group span and styling in an [`Official4RowLayout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialSubGroupSpan {
    pub title: &'static str,
    pub start_col: u16,
    pub end_col: u16,
    pub merge_rows_2_3: bool,
    pub bg: u32,
    pub fg: u32,
    pub border_color: u32,
    pub top_border_color: u32,
}

/// Definition of a single column in an [`Official4RowLayout`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OfficialColumnDef {
    pub header: &'static str,
    pub hint: &'static str,
    pub canonical_key: Option<&'static str>,
    pub width: f64,
    pub align: OfficialCellAlign,
    pub num_format: Option<&'static str>,
    pub is_auto_seq: bool,
    pub required: bool,
    pub dropdown: OfficialColumnDropdown,
    pub examples: [ExampleVal; 2],
}

/// Static specification for a 4-row official styled workbook layout (no Row 1 title banner).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Official4RowLayout {
    pub sheet_name: &'static str,
    pub freeze_rows: u32,
    pub freeze_cols: u16,
    pub data_row_count: u32,
    pub sections: &'static [OfficialSectionSpan],
    pub sub_groups: &'static [OfficialSubGroupSpan],
    pub columns: &'static [OfficialColumnDef],
}

/// Schema contract implemented by each concrete clinical module.
pub trait RecordSchema: Send + Sync {
    fn module_id(&self) -> &'static str;
    fn fields(&self) -> &'static [FieldMeta];
    fn record_info_targets(&self) -> HashSet<&'static str>;
    fn patient_detail_targets(&self) -> HashSet<&'static str>;
    fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta>;
    fn validate_payload(&self, payload: &Value) -> Result<(), NexaError>;

    /// Contextual non-mapped columns prepended to templates when `include_context` is true.
    fn template_extra_columns(&self, _include_context: bool) -> &'static [TemplateExtraColumn] {
        &[]
    }

    /// Map a field `target` (`api_path` or `id`) to a [`TemplateSection`].
    fn template_section_for(&self, target: &str) -> TemplateSection {
        let field = field_by_api_path_from_fields(self.fields(), target)
            .or_else(|| self.field_by_id(target));
        match field.map(|f| f.group) {
            Some(FieldGroup::General | FieldGroup::PatientId) => TemplateSection::AdminInfo,
            Some(FieldGroup::Vitals) => TemplateSection::PhysicalExam,
            Some(FieldGroup::Diagnosis | FieldGroup::Costs) => TemplateSection::Conclusion,
            _ => TemplateSection::ClinicalExam,
        }
    }

    /// Optional preferred Excel column width for a mapped field `target`.
    fn template_column_width(&self, _target: &str) -> Option<f64> {
        None
    }

    /// Optional 4-row official styled workbook layout used in Create mode.
    fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
        None
    }
}

/// Look up a [`FieldMeta`] by `api_path` first, falling back to `id` (via [`RecordSchema::field_by_id`]).
pub fn find_field(schema: &dyn RecordSchema, target: &str) -> Option<&'static FieldMeta> {
    field_by_api_path_from_fields(schema.fields(), target).or_else(|| schema.field_by_id(target))
}

/// Return `true` when `target` is a recognized field `api_path`, `id`, or section target.
pub fn is_valid_target(schema: &dyn RecordSchema, target: &str) -> bool {
    find_field(schema, target).is_some()
        || schema.record_info_targets().contains(target)
        || schema.patient_detail_targets().contains(target)
}

/// Build the `record_info_targets` set from a static slice of [`FieldMeta`].
///
/// Includes [`FieldSection::Root`], [`FieldSection::RecordInfo`], and [`FieldSection::Identifier`]
/// entries so flat root-level fields and identifiers inside `medicalRecordInfo` are both accepted.
pub fn record_info_targets_from_fields(fields: &'static [FieldMeta]) -> HashSet<&'static str> {
    fields
        .iter()
        .filter(|f| {
            matches!(
                f.section,
                FieldSection::Root | FieldSection::RecordInfo | FieldSection::Identifier
            )
        })
        .map(|f| f.api_path)
        .collect()
}

/// Build the `patient_detail_targets` set from a static slice of [`FieldMeta`].
pub fn patient_detail_targets_from_fields(fields: &'static [FieldMeta]) -> HashSet<&'static str> {
    fields
        .iter()
        .filter(|f| f.section == FieldSection::PatientDetail)
        .map(|f| f.api_path)
        .collect()
}

/// Look up a [`FieldMeta`] by its `id` in a static slice.
pub fn field_by_id_from_fields(
    fields: &'static [FieldMeta],
    id: &str,
) -> Option<&'static FieldMeta> {
    fields.iter().find(|f| f.id == id)
}

/// Look up a [`FieldMeta`] by its `api_path` in a static slice.
pub fn field_by_api_path_from_fields(
    fields: &'static [FieldMeta],
    api_path: &str,
) -> Option<&'static FieldMeta> {
    fields.iter().find(|f| f.api_path == api_path)
}

/// Permissive wire JSON value shapes used by [`validate_object_fields`] and [`validate_sectioned_payload`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueShape {
    /// `str | null`
    Text,
    /// `str | int | null`
    IdCode,
    /// `str | int | float | null`
    Numeric,
    /// `list[str]`
    StringList,
    /// `bool | null`
    Bool,
}

/// Check a single JSON value against an expected [`ValueShape`], returning a PII-free error reason.
pub fn check_value_shape(shape: ValueShape, val: &Value) -> Option<&'static str> {
    match shape {
        ValueShape::Text => match val {
            Value::Null | Value::String(_) => None,
            _ => Some("Input should be a valid string or null"),
        },
        ValueShape::IdCode => match val {
            Value::Null | Value::String(_) => None,
            Value::Number(n) if n.is_i64() || n.is_u64() => None,
            _ => Some("Input should be a valid string, integer, or null"),
        },
        ValueShape::Numeric => match val {
            Value::Null | Value::String(_) | Value::Number(_) => None,
            _ => Some("Input should be a valid string, number, or null"),
        },
        ValueShape::StringList => match val {
            Value::Array(items) if items.iter().all(Value::is_string) => None,
            Value::Array(_) => Some("List items should be valid strings"),
            _ => Some("Input should be a valid list of strings"),
        },
        ValueShape::Bool => match val {
            Value::Null | Value::Bool(_) => None,
            _ => Some("Input should be a valid boolean or null"),
        },
    }
}

/// Validate an object map against a fixed slice of `(field_name, ValueShape)`.
///
/// Rejects unknown keys (`Extra inputs are not permitted`), missing keys (`Field required`),
/// and mismatched value shapes without ever echoing cell values (zero PII leakage).
pub fn validate_object_fields(
    prefix: &str,
    obj: &Map<String, Value>,
    expected: &[(&str, ValueShape)],
    errors: &mut Vec<String>,
) {
    for key in obj.keys() {
        if !expected.iter().any(|(name, _)| *name == key.as_str()) {
            errors.push(format!("{prefix}.{key}: Extra inputs are not permitted"));
        }
    }
    for &(name, shape) in expected {
        match obj.get(name) {
            None => errors.push(format!("{prefix}.{name}: Field required")),
            Some(val) => {
                if let Some(reason) = check_value_shape(shape, val) {
                    errors.push(format!("{prefix}.{name}: {reason}"));
                }
            }
        }
    }
}

/// Format at most 5 validation errors into a concise summary string.
pub fn format_validation_errors(errors: &[String]) -> String {
    let mut parts: Vec<String> = errors.iter().take(5).cloned().collect();
    if errors.len() > 5 {
        parts.push(format!("(+{} more)", errors.len() - 5));
    }
    parts.join("; ")
}

/// Construct a [`NexaError::PayloadInvalid`] carrying [`MessageCode::RowPayloadInvalid`].
pub fn payload_invalid_error(detail: impl Into<String>) -> NexaError {
    let detail = detail.into();
    NexaError::PayloadInvalid {
        message: format!("payload failed validation: {detail}"),
        msg: Msg::new(MessageCode::RowPayloadInvalid).with_detail(detail),
    }
}

/// Validate a multi-section JSON payload without mutating it or leaking PII values.
pub fn validate_sectioned_payload(
    payload: &Value,
    top_level_keys: &[&str],
    record_info_key: &str,
    record_info_fields: &[(&str, ValueShape)],
    patient_detail_key: &str,
    patient_detail_fields: &[(&str, ValueShape)],
    list_keys: &[&str],
) -> Result<(), NexaError> {
    let Some(root) = payload.as_object() else {
        return Err(payload_invalid_error(
            "(root): Input should be a valid dictionary",
        ));
    };

    let mut errors: Vec<String> = Vec::new();
    for key in root.keys() {
        if !top_level_keys.contains(&key.as_str()) {
            errors.push(format!("{key}: Extra inputs are not permitted"));
        }
    }

    match root.get(record_info_key) {
        None => errors.push(format!("{record_info_key}: Field required")),
        Some(Value::Object(rec)) => {
            validate_object_fields(record_info_key, rec, record_info_fields, &mut errors);
        }
        Some(_) => errors.push(format!(
            "{record_info_key}: Input should be a valid dictionary"
        )),
    }

    match root.get(patient_detail_key) {
        None => errors.push(format!("{patient_detail_key}: Field required")),
        Some(Value::Object(det)) => {
            validate_object_fields(patient_detail_key, det, patient_detail_fields, &mut errors);
        }
        Some(_) => errors.push(format!(
            "{patient_detail_key}: Input should be a valid dictionary"
        )),
    }

    for &list_key in list_keys {
        match root.get(list_key) {
            None => errors.push(format!("{list_key}: Field required")),
            Some(Value::Array(_)) => {}
            Some(_) => errors.push(format!("{list_key}: Input should be a valid list")),
        }
    }

    if !errors.is_empty() {
        return Err(payload_invalid_error(format_validation_errors(&errors)));
    }

    Ok(())
}

/// Default payload validator driven directly by [`RecordSchema::fields`].
///
/// Useful for modules or test schemas whose wire sections match `medicalRecordInfo` and
/// `medicalPatientDetailInfo` with `serviceList` / `drugList`.
pub fn validate_payload_against_schema(
    schema: &dyn RecordSchema,
    payload: &Value,
) -> Result<(), NexaError> {
    let rec_targets = schema.record_info_targets();
    let det_targets = schema.patient_detail_targets();

    let mut rec_shapes: Vec<(&str, ValueShape)> = Vec::new();
    let mut det_shapes: Vec<(&str, ValueShape)> = Vec::new();

    for field in schema.fields() {
        let shape = match field.kind {
            FieldKind::String | FieldKind::Date => ValueShape::Text,
            FieldKind::Integer => ValueShape::IdCode,
            FieldKind::Float | FieldKind::Money => ValueShape::Numeric,
            FieldKind::Boolean => ValueShape::Bool,
        };
        if rec_targets.contains(field.api_path) {
            rec_shapes.push((field.api_path, shape));
        }
        if det_targets.contains(field.api_path) {
            det_shapes.push((field.api_path, shape));
        }
    }

    validate_sectioned_payload(
        payload,
        &[
            "medicalRecordInfo",
            "medicalPatientDetailInfo",
            "serviceList",
            "drugList",
        ],
        "medicalRecordInfo",
        &rec_shapes,
        "medicalPatientDetailInfo",
        &det_shapes,
        &["serviceList", "drugList"],
    )
}
