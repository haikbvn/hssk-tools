//! Load, validate, filter, and losslessly update `mapping.yaml` configurations.
//!
//! Parameterized by [`RecordSchema`] and module default YAML strings so no domain
//! payload constants or embedded YAML files live in `nexa-tabular`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use yaml_edit::{Document, ScalarStyle, ScalarValue, YamlValue};

use nexa_platform::config::write_atomic;
use nexa_platform::errors::NexaError;

use crate::schema::{FieldSection, RecordSchema, find_field};

/// Supported coercion types for mapped Excel columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnType {
    #[default]
    Str,
    Int,
    Float,
    StrNum,
    Datetime,
    List,
    #[serde(alias = "boolean")]
    Bool,
    Money,
}

impl ColumnType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Str => "str",
            Self::Int => "int",
            Self::Float => "float",
            Self::StrNum => "str_num",
            Self::Datetime => "datetime",
            Self::List => "list",
            Self::Bool => "bool",
            Self::Money => "money",
        }
    }
}

/// Policy when patient search returns more than one candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MultiMatchPolicy {
    #[default]
    Skip,
    First,
    Error,
}

fn default_out_format() -> String {
    "%d/%m/%Y %H:%M:%S".to_string()
}

fn default_header_row() -> usize {
    1
}

fn default_bmi_source() -> Vec<String> {
    vec!["weight".to_string(), "height".to_string()]
}

fn default_true() -> bool {
    true
}

fn default_bmi_round() -> u32 {
    2
}

fn default_profile_status() -> String {
    "1".to_string()
}

fn default_page() -> i64 {
    1
}

fn default_size() -> i64 {
    20
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_null_or_map<'de, D>(deserializer: D) -> Result<Map<String, Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<Map<String, Value>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Specification for a single Excel column -> API field mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnSpec {
    pub target: String,
    #[serde(default, rename = "type")]
    pub col_type: ColumnType,
    #[serde(default)]
    pub required: bool,
    #[serde(default = "default_out_format")]
    pub out_format: String,
    #[serde(default)]
    pub default_time: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strict: Option<bool>,
}

/// Specification identifying the column that holds the patient lookup key (`medicalIdentifierCode`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentifierSpec {
    pub column: String,
}

/// Configuration for automatic BMI calculation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputedBmi {
    #[serde(default = "default_bmi_source", rename = "from")]
    pub source: Vec<String>,
    #[serde(default = "default_true")]
    pub only_if_missing: bool,
    #[serde(default = "default_bmi_round")]
    pub round: u32,
}

impl Default for ComputedBmi {
    fn default() -> Self {
        Self {
            source: default_bmi_source(),
            only_if_missing: true,
            round: default_bmi_round(),
        }
    }
}

/// Container for computed fields (currently only BMI).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputedSpec {
    #[serde(default)]
    pub bmi: Option<ComputedBmi>,
}

/// Configuration for patient search parameters and multi-match handling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchSpec {
    #[serde(default = "default_profile_status", rename = "profileStatus")]
    pub profile_status: String,
    #[serde(default = "default_page")]
    pub page: i64,
    #[serde(default = "default_size")]
    pub size: i64,
    #[serde(default)]
    pub multi_match: MultiMatchPolicy,
    #[serde(default)]
    pub allow_create_patient: bool,
}

impl Default for SearchSpec {
    fn default() -> Self {
        Self {
            profile_status: default_profile_status(),
            page: default_page(),
            size: default_size(),
            multi_match: MultiMatchPolicy::Skip,
            allow_create_patient: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct IgnoredLegacyField;

impl<'de> Deserialize<'de> for IgnoredLegacyField {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        serde::de::IgnoredAny::deserialize(deserializer)?;
        Ok(Self)
    }
}

/// Constant default values layered onto every generated payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultsSpec {
    #[serde(
        default,
        rename = "medicalRecordInfo",
        deserialize_with = "deserialize_null_or_map"
    )]
    pub medical_record_info: Map<String, Value>,
    #[serde(
        default,
        rename = "medicalPatientDetailInfo",
        deserialize_with = "deserialize_null_or_map"
    )]
    pub medical_patient_detail_info: Map<String, Value>,
    #[serde(default, rename = "normal_desc_value", skip_serializing)]
    _legacy_normal_desc_value: IgnoredLegacyField,
}

/// Full mapping configuration parsed from `mapping.yaml` (and optional update overlay).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappingConfig {
    #[serde(default)]
    pub sheet: Option<String>,
    #[serde(default = "default_header_row")]
    pub header_row: usize,
    pub identifier: IdentifierSpec,
    pub columns: IndexMap<String, ColumnSpec>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub computed: ComputedSpec,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub search: SearchSpec,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub defaults: DefaultsSpec,
}

impl MappingConfig {
    /// Enforce structural identifier invariants without hardcoding module field names.
    pub fn validate_identifier(&self) -> Result<(), NexaError> {
        let col = &self.identifier.column;
        let Some(spec) = self.columns.get(col) else {
            return Err(NexaError::Config(format!(
                "identifier.column '{col}' is not defined under columns:"
            )));
        };
        if spec.target.trim().is_empty() {
            return Err(NexaError::Config(format!(
                "identifier column '{col}' must declare a non-empty target"
            )));
        }
        if !spec.required {
            return Err(NexaError::Config(format!(
                "identifier column '{col}' must have required: true — a blank identifier cannot be searched"
            )));
        }
        Ok(())
    }

    pub fn target_by_column(&self) -> IndexMap<String, ColumnSpec> {
        self.columns.clone()
    }
}

/// Validate a [`MappingConfig`] against a concrete [`RecordSchema`].
///
/// Checks `header_row`, identifier invariants, every mapped column `target`, and all
/// `defaults.medicalRecordInfo` / `defaults.medicalPatientDetailInfo` keys.
pub fn validate_mapping(
    mapping: &MappingConfig,
    schema: &dyn RecordSchema,
) -> Result<(), NexaError> {
    if mapping.header_row == 0 {
        return Err(NexaError::Config(
            "header_row must be >= 1 (1-based Excel row index)".to_string(),
        ));
    }

    mapping.validate_identifier()?;

    let id_col = &mapping.identifier.column;
    let id_spec = &mapping.columns[id_col];
    let has_identifier_section = schema
        .fields()
        .iter()
        .any(|f| f.section == FieldSection::Identifier);

    let Some(id_field) = find_field(schema, &id_spec.target) else {
        return Err(NexaError::Config(format!(
            "identifier column '{id_col}' maps to unknown target '{}' for module '{}'",
            id_spec.target,
            schema.module_id()
        )));
    };
    if has_identifier_section
        && id_field.section != FieldSection::Identifier
        && id_field.api_path != "medicalIdentifierCode"
    {
        return Err(NexaError::Config(format!(
            "identifier column '{id_col}' must map to an identifier field, got '{}'",
            id_spec.target
        )));
    }

    let sample_dt = chrono::NaiveDate::from_ymd_opt(2026, 1, 15)
        .and_then(|d| d.and_hms_opt(12, 30, 0))
        .expect("valid sample datetime");

    for (col, spec) in &mapping.columns {
        if find_field(schema, &spec.target).is_none() {
            return Err(NexaError::Config(format!(
                "column '{col}' maps to unknown target '{}' for module '{}'",
                spec.target,
                schema.module_id()
            )));
        }
        if spec.col_type == ColumnType::Datetime {
            use std::fmt::Write as _;
            let mut formatted = String::new();
            if write!(&mut formatted, "{}", sample_dt.format(&spec.out_format)).is_err() {
                return Err(NexaError::Config(format!(
                    "column '{col}' has invalid datetime out_format '{}'",
                    spec.out_format
                )));
            }
        }
    }

    let rec_targets = schema.record_info_targets();
    for key in mapping.defaults.medical_record_info.keys() {
        if !rec_targets.contains(key.as_str()) {
            return Err(NexaError::Config(format!(
                "unknown defaults.medicalRecordInfo key '{key}' for module '{}'",
                schema.module_id()
            )));
        }
    }

    let det_targets = schema.patient_detail_targets();
    for key in mapping.defaults.medical_patient_detail_info.keys() {
        if !det_targets.contains(key.as_str()) {
            return Err(NexaError::Config(format!(
                "unknown defaults.medicalPatientDetailInfo key '{key}' for module '{}'",
                schema.module_id()
            )));
        }
    }

    Ok(())
}

/// Order-preserving dynamic YAML value used strictly for base+overlay merging before validation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
enum RawYaml {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(String),
    Seq(Vec<RawYaml>),
    Map(IndexMap<String, RawYaml>),
}

fn read_raw_yaml_map(path: &Path) -> Result<IndexMap<String, RawYaml>, NexaError> {
    if !path.exists() {
        return Err(NexaError::Config(format!(
            "Mapping file not found: {}",
            path.display()
        )));
    }
    let text = fs::read_to_string(path)?;
    parse_raw_yaml_map(&text, &path.display().to_string())
}

fn parse_raw_yaml_map(text: &str, label: &str) -> Result<IndexMap<String, RawYaml>, NexaError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(IndexMap::new());
    }
    let raw: Option<RawYaml> = serde_saphyr::from_str(text)
        .map_err(|exc| NexaError::Config(format!("Could not parse YAML in {label}: {exc}")))?;
    match raw {
        None | Some(RawYaml::Null) => Ok(IndexMap::new()),
        Some(RawYaml::Map(map)) => Ok(map),
        Some(_) => Err(NexaError::Config(format!(
            "Invalid mapping in {label}: expected a YAML mapping at the top level"
        ))),
    }
}

fn merge_overlay_columns(
    base_raw: &mut IndexMap<String, RawYaml>,
    overlay_raw: IndexMap<String, RawYaml>,
) {
    let Some(RawYaml::Map(overlay_cols)) = overlay_raw.get("columns") else {
        return;
    };
    let entry = base_raw
        .entry("columns".to_string())
        .or_insert_with(|| RawYaml::Map(IndexMap::new()));
    let RawYaml::Map(base_cols) = entry else {
        return;
    };
    for (col, spec) in overlay_cols {
        base_cols.entry(col.clone()).or_insert_with(|| spec.clone());
    }
}

/// Parse and structurally validate a YAML mapping string.
pub fn parse_mapping_str(text: &str, label: &str) -> Result<MappingConfig, NexaError> {
    let _ = parse_raw_yaml_map(text, label)?;
    let mapping: MappingConfig = serde_saphyr::from_str(text)
        .map_err(|exc| NexaError::Config(format!("Invalid mapping in {label}:\n{exc}")))?;
    mapping.validate_identifier()?;
    Ok(mapping)
}

/// Parse a base YAML string, optionally merge an overlay YAML string's `columns`, and validate
/// against `schema`.
pub fn parse_mapping_for_schema(
    base_yaml: &str,
    overlay_yaml: Option<&str>,
    schema: &dyn RecordSchema,
    label: &str,
) -> Result<MappingConfig, NexaError> {
    let mapping = match overlay_yaml {
        None => parse_mapping_str(base_yaml, label)?,
        Some(ov) => {
            let mut base_raw = parse_raw_yaml_map(base_yaml, label)?;
            let overlay_raw = parse_raw_yaml_map(ov, "<overlay>")?;
            merge_overlay_columns(&mut base_raw, overlay_raw);
            let merged_yaml = serde_saphyr::to_string(&RawYaml::Map(base_raw)).map_err(|exc| {
                NexaError::Config(format!(
                    "Failed to serialize merged mapping for {label}: {exc}"
                ))
            })?;
            parse_mapping_str(&merged_yaml, label)?
        }
    };
    validate_mapping(&mapping, schema)?;
    Ok(mapping)
}

/// Read and validate a mapping YAML file, optionally merging an update overlay's `columns`.
///
/// Base wins on column key collision, preserving exact `IndexMap` column order.
/// A missing `overlay_path` fails loudly with [`NexaError::Config`].
pub fn load_mapping(path: &Path, overlay_path: Option<&Path>) -> Result<MappingConfig, NexaError> {
    if !path.exists() {
        return Err(NexaError::Config(format!(
            "Mapping file not found: {}",
            path.display()
        )));
    }
    let label = path.display().to_string();
    let Some(op) = overlay_path else {
        let text = fs::read_to_string(path)?;
        return parse_mapping_str(&text, &label);
    };

    if !op.exists() {
        return Err(NexaError::Config(format!(
            "Update overlay mapping not found: {}. Restore the file or re-seed module defaults.",
            op.display()
        )));
    }

    let mut base_raw = read_raw_yaml_map(path)?;
    let overlay_raw = read_raw_yaml_map(op)?;
    merge_overlay_columns(&mut base_raw, overlay_raw);

    let merged_yaml = serde_saphyr::to_string(&RawYaml::Map(base_raw)).map_err(|exc| {
        NexaError::Config(format!(
            "Failed to serialize merged mapping for {}: {exc}",
            path.display()
        ))
    })?;
    parse_mapping_str(&merged_yaml, &label)
}

/// Read and validate a mapping YAML file (plus optional overlay) against `schema`.
pub fn load_mapping_for_schema(
    path: &Path,
    overlay_path: Option<&Path>,
    schema: &dyn RecordSchema,
) -> Result<MappingConfig, NexaError> {
    let mapping = load_mapping(path, overlay_path)?;
    validate_mapping(&mapping, schema)?;
    Ok(mapping)
}

/// Load a mapping from `path` (if provided) or fall back to `default_yaml`,
/// merging `overlay_path` / `default_overlay_yaml` when provided, then validate against `schema`.
pub fn load_mapping_or_default(
    path: Option<&Path>,
    overlay_path: Option<&Path>,
    default_yaml: &str,
    default_overlay_yaml: Option<&str>,
    schema: &dyn RecordSchema,
) -> Result<MappingConfig, NexaError> {
    let base_text = match path {
        Some(p) => {
            if !p.exists() {
                return Err(NexaError::Config(format!(
                    "Mapping file not found: {}",
                    p.display()
                )));
            }
            fs::read_to_string(p)?
        }
        None => default_yaml.to_string(),
    };
    let overlay_text = match overlay_path {
        Some(op) => {
            if !op.exists() {
                return Err(NexaError::Config(format!(
                    "Update overlay mapping not found: {}",
                    op.display()
                )));
            }
            Some(fs::read_to_string(op)?)
        }
        None => default_overlay_yaml.map(str::to_string),
    };

    let label = path
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| format!("<default:{}>", schema.module_id()));
    parse_mapping_for_schema(&base_text, overlay_text.as_deref(), schema, &label)
}

/// Write `default_yaml` to `path` only if `path` does not exist yet.
/// Returns `Ok(true)` if the file was created, `Ok(false)` if it already existed.
pub fn seed_default_mapping(path: &Path, default_yaml: &str) -> Result<bool, NexaError> {
    if path.exists() {
        return Ok(false);
    }
    write_atomic(path, default_yaml.as_bytes(), false)?;
    Ok(true)
}

/// Merge an overlay YAML string's `columns` onto an existing [`MappingConfig`].
///
/// Base wins on column key collision, preserving exact `IndexMap` column order.
pub fn merge_overlay_yaml(
    base: &MappingConfig,
    overlay_yaml: &str,
) -> Result<MappingConfig, NexaError> {
    let overlay_raw = parse_raw_yaml_map(overlay_yaml, "<overlay>")?;
    let mut merged = base.clone();
    if let Some(RawYaml::Map(overlay_cols)) = overlay_raw.get("columns") {
        let cols_yaml = serde_saphyr::to_string(&RawYaml::Map(overlay_cols.clone()))
            .map_err(|e| NexaError::Config(format!("Failed to serialize overlay columns: {e}")))?;
        let parsed_cols: IndexMap<String, ColumnSpec> = serde_saphyr::from_str(&cols_yaml)
            .map_err(|e| NexaError::Config(format!("Invalid overlay columns: {e}")))?;
        for (col, spec) in parsed_cols {
            merged.columns.entry(col).or_insert(spec);
        }
    }
    merged.validate_identifier()?;
    Ok(merged)
}

/// Validate and prepare a merged mapping for Update mode.
///
/// Ensures a `medicalRecordId` column with `required: true` is present while retaining
/// all base and overlay columns.
pub fn filter_update_mapping(mapping: &MappingConfig) -> Result<MappingConfig, NexaError> {
    mapping.validate_identifier()?;
    if !mapping
        .columns
        .values()
        .any(|spec| spec.target == "medicalRecordId" && spec.required)
    {
        return Err(NexaError::Config(
            "Update mode requires a mapping column with target: medicalRecordId, required: true — \
             normally provided by mapping.update.yaml ('Mã hồ sơ')."
                .to_string(),
        ));
    }
    Ok(mapping.clone())
}

/// Reduce a merged (base + update-overlay) mapping to Delete mode's required columns:
/// the identifier column and any `medicalRecordId` column.
pub fn filter_delete_mapping(mapping: &MappingConfig) -> Result<MappingConfig, NexaError> {
    mapping.validate_identifier()?;
    let id_col = &mapping.identifier.column;
    let kept: IndexMap<String, ColumnSpec> = mapping
        .columns
        .iter()
        .filter(|(col, spec)| col.as_str() == id_col.as_str() || spec.target == "medicalRecordId")
        .map(|(col, spec)| (col.clone(), spec.clone()))
        .collect();

    if !kept
        .values()
        .any(|spec| spec.target == "medicalRecordId" && spec.required)
    {
        return Err(NexaError::Config(
            "Delete mode requires a mapping column with target: medicalRecordId, required: true — \
             normally provided by mapping.update.yaml ('Mã hồ sơ')."
                .to_string(),
        ));
    }

    let mut filtered = mapping.clone();
    filtered.columns = kept;
    Ok(filtered)
}

fn json_to_yaml_value(val: &Value) -> YamlValue {
    match val {
        Value::Null => YamlValue::Scalar(ScalarValue::null()),
        Value::Bool(b) => YamlValue::Scalar(ScalarValue::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                YamlValue::Scalar(ScalarValue::from(i))
            } else if let Some(u) = n.as_u64() {
                YamlValue::Scalar(ScalarValue::with_style(u.to_string(), ScalarStyle::Plain))
            } else if let Some(f) = n.as_f64() {
                YamlValue::Scalar(ScalarValue::from(f))
            } else {
                YamlValue::Scalar(ScalarValue::from(n.to_string()))
            }
        }
        Value::String(s) => YamlValue::Scalar(ScalarValue::with_style(
            s.clone(),
            ScalarStyle::DoubleQuoted,
        )),
        Value::Array(items) => YamlValue::Sequence(items.iter().map(json_to_yaml_value).collect()),
        Value::Object(obj) => {
            let mut map = BTreeMap::new();
            for (k, v) in obj {
                map.insert(k.clone(), json_to_yaml_value(v));
            }
            YamlValue::Mapping(map)
        }
    }
}

fn build_updated_defaults_yaml(
    path: &Path,
    record_info: &Map<String, Value>,
) -> Result<String, NexaError> {
    if !path.exists() {
        return Err(NexaError::Config(format!(
            "Mapping file not found: {}",
            path.display()
        )));
    }

    let label = path.display().to_string();
    let original = fs::read_to_string(path)?;
    let _ = parse_raw_yaml_map(&original, &label)?;

    let doc = Document::from_str(&original)
        .map_err(|exc| NexaError::Config(format!("Could not parse YAML in {label}: {exc}")))?;

    let root = doc.as_mapping().ok_or_else(|| {
        NexaError::Config(format!(
            "Invalid mapping in {label}: expected a YAML mapping at the top level"
        ))
    })?;

    let defaults = match root.get_mapping("defaults") {
        Some(m) => m,
        None => {
            root.set("defaults", YamlValue::mapping());
            root.get_mapping("defaults").ok_or_else(|| {
                NexaError::Config("failed to create defaults mapping in YAML".to_string())
            })?
        }
    };

    let _ = defaults.remove("normal_desc_value");

    let rec = match defaults.get_mapping("medicalRecordInfo") {
        Some(m) => m,
        None => {
            defaults.set("medicalRecordInfo", YamlValue::mapping());
            defaults.get_mapping("medicalRecordInfo").ok_or_else(|| {
                NexaError::Config(
                    "failed to create defaults.medicalRecordInfo mapping in YAML".to_string(),
                )
            })?
        }
    };

    for (k, v) in record_info {
        rec.set(k.as_str(), json_to_yaml_value(v));
    }

    Ok(doc.to_string())
}

/// Losslessly update `defaults.medicalRecordInfo` keys in `path`, preserving comments,
/// flow-style column entries, and column order (while removing any legacy `normal_desc_value`).
pub fn save_record_defaults(
    path: &Path,
    record_info: &Map<String, Value>,
) -> Result<(), NexaError> {
    let label = path.display().to_string();
    let updated_text = build_updated_defaults_yaml(path, record_info)?;
    parse_mapping_str(&updated_text, &label)?;
    write_atomic(path, updated_text.as_bytes(), false)?;
    load_mapping(path, None)?;
    Ok(())
}

/// Losslessly update `defaults.medicalRecordInfo` keys in `path`, validating the edited YAML
/// against `schema` before writing atomically (while removing any legacy `normal_desc_value`).
pub fn save_record_defaults_for_schema(
    path: &Path,
    record_info: &Map<String, Value>,
    schema: &dyn RecordSchema,
) -> Result<(), NexaError> {
    let label = path.display().to_string();
    let updated_text = build_updated_defaults_yaml(path, record_info)?;
    let parsed = parse_mapping_str(&updated_text, &label)?;
    validate_mapping(&parsed, schema)?;
    write_atomic(path, updated_text.as_bytes(), false)?;
    load_mapping_for_schema(path, None, schema)?;
    Ok(())
}
