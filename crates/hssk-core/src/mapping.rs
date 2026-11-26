//! Load, validate, filter, and losslessly update `mapping.yaml` configurations.
//!
//! Mirrors `src/hssk/mapping.py`, preserving exact Excel column ordering via [`IndexMap`].

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use yaml_edit::{Document, ScalarStyle, ScalarValue, YamlValue};

use crate::config::write_atomic;
use crate::errors::HsskError;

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

fn default_normal_desc() -> String {
    "Bình thường".to_string()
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
}

/// Specification identifying the column that holds `medicalIdentifierCode`.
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
}

impl Default for SearchSpec {
    fn default() -> Self {
        Self {
            profile_status: default_profile_status(),
            page: default_page(),
            size: default_size(),
            multi_match: MultiMatchPolicy::Skip,
        }
    }
}

/// Constant default values layered onto every generated payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default = "default_normal_desc")]
    pub normal_desc_value: String,
}

impl Default for DefaultsSpec {
    fn default() -> Self {
        Self {
            medical_record_info: Map::new(),
            medical_patient_detail_info: Map::new(),
            normal_desc_value: default_normal_desc(),
        }
    }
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
    /// Enforce the identifier invariants matching `src/hssk/mapping.py:_check_identifier`.
    pub fn validate_identifier(&self) -> Result<(), HsskError> {
        let col = &self.identifier.column;
        let Some(spec) = self.columns.get(col) else {
            return Err(HsskError::Config(format!(
                "identifier.column '{col}' is not defined under columns:"
            )));
        };
        if spec.target != "medicalIdentifierCode" {
            return Err(HsskError::Config(format!(
                "identifier column '{col}' must map to target 'medicalIdentifierCode', got '{}'",
                spec.target
            )));
        }
        if !spec.required {
            return Err(HsskError::Config(format!(
                "identifier column '{col}' must have required: true — a blank identifier cannot be searched"
            )));
        }
        Ok(())
    }

    pub fn target_by_column(&self) -> IndexMap<String, ColumnSpec> {
        self.columns.clone()
    }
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

fn read_raw_yaml_map(path: &Path) -> Result<IndexMap<String, RawYaml>, HsskError> {
    if !path.exists() {
        return Err(HsskError::Config(format!(
            "Mapping file not found: {}",
            path.display()
        )));
    }
    let text = fs::read_to_string(path)?;
    parse_raw_yaml_map(&text, path)
}

fn parse_raw_yaml_map(text: &str, path: &Path) -> Result<IndexMap<String, RawYaml>, HsskError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(IndexMap::new());
    }
    let raw: Option<RawYaml> = serde_saphyr::from_str(text).map_err(|exc| {
        HsskError::Config(format!("Could not parse YAML in {}: {exc}", path.display()))
    })?;
    match raw {
        None | Some(RawYaml::Null) => Ok(IndexMap::new()),
        Some(RawYaml::Map(map)) => Ok(map),
        Some(_) => Err(HsskError::Config(format!(
            "Invalid mapping in {}: expected a YAML mapping at the top level",
            path.display()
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

fn parse_mapping_str(text: &str, label: &Path) -> Result<MappingConfig, HsskError> {
    // Reject non-mapping YAML documents explicitly (matches Python _read_yaml).
    let raw_map = parse_raw_yaml_map(text, label)?;
    let _ = raw_map;

    let mapping: MappingConfig = serde_saphyr::from_str(text).map_err(|exc| {
        HsskError::Config(format!("Invalid mapping in {}:\n{exc}", label.display()))
    })?;
    mapping.validate_identifier()?;
    Ok(mapping)
}

/// Read and validate a mapping YAML file, optionally merging an update overlay's `columns`.
///
/// Base wins on column key collision, preserving exact `IndexMap` column order.
/// A missing `overlay_path` fails loudly with [`HsskError::Config`].
pub fn load_mapping(path: &Path, overlay_path: Option<&Path>) -> Result<MappingConfig, HsskError> {
    if !path.exists() {
        return Err(HsskError::Config(format!(
            "Mapping file not found: {}",
            path.display()
        )));
    }
    let Some(op) = overlay_path else {
        let text = fs::read_to_string(path)?;
        return parse_mapping_str(&text, path);
    };

    if !op.exists() {
        return Err(HsskError::Config(format!(
            "Update overlay mapping not found: {}. It is normally created from the bundled \
             config/mapping.update.example.yaml on first use of update mode — restore the file \
             or reinstall the app.",
            op.display()
        )));
    }

    let mut base_raw = read_raw_yaml_map(path)?;
    let overlay_raw = read_raw_yaml_map(op)?;
    merge_overlay_columns(&mut base_raw, overlay_raw);

    let merged_yaml = serde_saphyr::to_string(&RawYaml::Map(base_raw)).map_err(|exc| {
        HsskError::Config(format!(
            "Failed to serialize merged mapping for {}: {exc}",
            path.display()
        ))
    })?;
    parse_mapping_str(&merged_yaml, path)
}

/// Reduce a merged (base + update-overlay) mapping to delete mode's required columns:
/// the identifier column and any `medicalRecordId` column.
pub fn filter_for_delete(mapping: &MappingConfig) -> Result<MappingConfig, HsskError> {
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
        return Err(HsskError::Config(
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

/// Losslessly update `defaults.normal_desc_value` and `defaults.medicalRecordInfo` keys
/// in `path`, preserving comments, flow-style column entries, and column order.
///
/// Validates the edited YAML before atomically replacing `path`, then re-validates on disk.
pub fn save_record_defaults(
    path: &Path,
    record_info: &Map<String, Value>,
    normal_desc_value: &str,
) -> Result<(), HsskError> {
    if !path.exists() {
        return Err(HsskError::Config(format!(
            "Mapping file not found: {}",
            path.display()
        )));
    }

    let original = fs::read_to_string(path)?;
    // Ensure input is valid YAML before editing.
    let _ = parse_raw_yaml_map(&original, path)?;

    let doc = Document::from_str(&original).map_err(|exc| {
        HsskError::Config(format!("Could not parse YAML in {}: {exc}", path.display()))
    })?;

    let root = doc.as_mapping().ok_or_else(|| {
        HsskError::Config(format!(
            "Invalid mapping in {}: expected a YAML mapping at the top level",
            path.display()
        ))
    })?;

    let defaults = match root.get_mapping("defaults") {
        Some(m) => m,
        None => {
            root.set("defaults", YamlValue::mapping());
            root.get_mapping("defaults").ok_or_else(|| {
                HsskError::Config("failed to create defaults mapping in YAML".to_string())
            })?
        }
    };

    defaults.set(
        "normal_desc_value",
        ScalarValue::with_style(normal_desc_value.to_string(), ScalarStyle::DoubleQuoted),
    );

    let rec = match defaults.get_mapping("medicalRecordInfo") {
        Some(m) => m,
        None => {
            defaults.set("medicalRecordInfo", YamlValue::mapping());
            defaults.get_mapping("medicalRecordInfo").ok_or_else(|| {
                HsskError::Config(
                    "failed to create defaults.medicalRecordInfo mapping in YAML".to_string(),
                )
            })?
        }
    };

    for (k, v) in record_info {
        rec.set(k.as_str(), json_to_yaml_value(v));
    }

    let updated_text = doc.to_string();

    // Validate before writing so an invalid edit cannot truncate or corrupt mapping.yaml.
    parse_mapping_str(&updated_text, path)?;

    write_atomic(path, updated_text.as_bytes(), false)?;

    // Re-validate from disk so callers get a ConfigError on any round-trip discrepancy.
    load_mapping(path, None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EXAMPLE_MAPPING_YAML, EXAMPLE_UPDATE_MAPPING_YAML};
    use tempfile::tempdir;

    #[test]
    fn load_example_mapping_and_overlay_preserves_order() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("mapping.yaml");
        let overlay = dir.path().join("mapping.update.yaml");
        fs::write(&base, EXAMPLE_MAPPING_YAML).unwrap();
        fs::write(&overlay, EXAMPLE_UPDATE_MAPPING_YAML).unwrap();

        let cfg = load_mapping(&base, None).unwrap();
        let keys: Vec<&str> = cfg.columns.keys().map(String::as_str).collect();
        assert_eq!(keys.first().copied(), Some("Mã định danh"));
        assert_eq!(keys.get(1).copied(), Some("Ngày khám"));
        assert_eq!(keys.last().copied(), Some("Mắt phải (không kính)"));
        assert_eq!(cfg.defaults.normal_desc_value, "Bình thường");
        assert_eq!(
            cfg.defaults.medical_record_info.get("treatmentDayNumber"),
            Some(&Value::String("1".to_string()))
        );
        assert_eq!(
            cfg.defaults.medical_record_info.get("typeOfExamination"),
            Some(&Value::Number(100.into()))
        );

        let merged = load_mapping(&base, Some(&overlay)).unwrap();
        assert_eq!(merged.columns.len(), cfg.columns.len() + 1);
        assert_eq!(
            merged.columns.keys().last().map(String::as_str),
            Some("Mã hồ sơ")
        );

        let del = filter_for_delete(&merged).unwrap();
        let del_keys: Vec<&str> = del.columns.keys().map(String::as_str).collect();
        assert_eq!(del_keys, vec!["Mã định danh", "Mã hồ sơ"]);
    }

    #[test]
    fn save_record_defaults_preserves_comments_and_flow_mappings() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("mapping.yaml");
        fs::write(&path, EXAMPLE_MAPPING_YAML).unwrap();

        let orig = load_mapping(&path, None).unwrap();
        let mut rec = orig.defaults.medical_record_info.clone();
        rec.insert("doctorName".into(), Value::String("Bác sĩ Test".into()));
        rec.insert("healthfacilitiesId".into(), Value::String("99999".into()));

        save_record_defaults(&path, &rec, "Không đánh giá").unwrap();

        let new_text = fs::read_to_string(&path).unwrap();
        // Comments & flow-style column entries outside defaults must survive intact!
        let orig_before_defaults = EXAMPLE_MAPPING_YAML.split("defaults:").next().unwrap();
        let new_before_defaults = new_text.split("defaults:").next().unwrap();
        assert_eq!(
            new_before_defaults, orig_before_defaults,
            "everything before defaults: must be byte-identical"
        );
        assert!(new_text.contains("# the Excel column holding medicalIdentifierCode"));
        assert!(new_text.contains("{ target: medicalIdentifierCode, type: str, required: true }"));

        let reloaded = load_mapping(&path, None).unwrap();
        assert_eq!(reloaded.defaults.normal_desc_value, "Không đánh giá");
        assert_eq!(
            reloaded.defaults.medical_record_info.get("doctorName"),
            Some(&Value::String("Bác sĩ Test".into()))
        );
        assert_eq!(
            reloaded
                .defaults
                .medical_record_info
                .get("healthfacilitiesId"),
            Some(&Value::String("99999".into()))
        );
        assert_eq!(
            reloaded.columns.keys().collect::<Vec<_>>(),
            orig.columns.keys().collect::<Vec<_>>()
        );
    }
}
