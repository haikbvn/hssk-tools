//! Zero-PII payload schema validation gate mirroring `src/hssk/payload/models.py`.
//!
//! Validates payload keys (forbidding unknown or missing fields) and permissive value shapes
//! without ever mutating the payload or echoing potentially sensitive cell values in error messages.

use serde_json::{Map, Value};

use crate::errors::HsskError;
use crate::events::{MessageCode, Msg};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    /// `str | null`
    Text,
    /// `str | int | null`
    IdCode,
    /// `str | int | float | null`
    Numeric,
    /// `list[str]`
    StringList,
}

const RECORD_INFO_SCHEMA: [(&str, FieldKind); 60] = [
    // identifiers / examination framing (11)
    ("medicalRecordId", FieldKind::IdCode),
    ("patientId", FieldKind::IdCode),
    ("medicalIdentifierCode", FieldKind::IdCode),
    ("examinationDate", FieldKind::Text),
    ("finishExaminationDate", FieldKind::Text),
    ("treatmentDayNumber", FieldKind::IdCode),
    ("typeOfExamination", FieldKind::IdCode),
    ("reasonCode", FieldKind::IdCode),
    ("healthfacilitiesArriveId", FieldKind::IdCode),
    ("reasonsMedicalexamination", FieldKind::Text),
    ("symptoms", FieldKind::Text),
    // organ/system descriptions (20 DESC_FIELDS)
    ("bodySkinDesc", FieldKind::Text),
    ("bodyOtherDesc", FieldKind::Text),
    ("heartDesc", FieldKind::Text),
    ("respiratoryDesc", FieldKind::Text),
    ("digestDesc", FieldKind::Text),
    ("urologyDesc", FieldKind::Text),
    ("nerveDesc", FieldKind::Text),
    ("osteoarthritisDesc", FieldKind::Text),
    ("endocrineDesc", FieldKind::Text),
    ("bloodDesc", FieldKind::Text),
    ("surgeryDesc", FieldKind::Text),
    ("maternityDesc", FieldKind::Text),
    ("earNoseThroatDesc", FieldKind::Text),
    ("toothDesc", FieldKind::Text),
    ("eyeDesc", FieldKind::Text),
    ("dermatologyDesc", FieldKind::Text),
    ("nutritionDesc", FieldKind::Text),
    ("motionDesc", FieldKind::Text),
    ("physicalDesc", FieldKind::Text),
    ("organsOtherDesc", FieldKind::Text),
    // diagnosis / treatment / facility (8)
    ("diagnosesDischarge", FieldKind::Text),
    ("diagnosesDischargeList", FieldKind::StringList),
    ("noteDisease", FieldKind::Text),
    ("treatmentDirection", FieldKind::Text),
    ("treatmentResultId", FieldKind::IdCode),
    ("dischargeStatusId", FieldKind::IdCode),
    ("healthfacilitiesId", FieldKind::IdCode),
    ("doctorName", FieldKind::Text),
    // cost fields (21 MONEY_FIELDS)
    ("testMoney", FieldKind::Numeric),
    ("radiologyMoney", FieldKind::Numeric),
    ("funcExplorationMoney", FieldKind::Numeric),
    ("drugMoney", FieldKind::Numeric),
    ("bloodMoney", FieldKind::Numeric),
    ("bloodProductMoney", FieldKind::Numeric),
    ("surgeryMoney", FieldKind::Numeric),
    ("tricksMoney", FieldKind::Numeric),
    ("materialMoney", FieldKind::Numeric),
    ("transferMoney", FieldKind::Numeric),
    ("examinalMoney", FieldKind::Numeric),
    ("bedOutMoney", FieldKind::Numeric),
    ("bedInMoney", FieldKind::Numeric),
    ("bedTemporaryMoney", FieldKind::Numeric),
    ("externalCapacityMoney", FieldKind::Numeric),
    ("otherSoucesMoney", FieldKind::Numeric),
    ("totalMoney", FieldKind::Numeric),
    ("totalMoneyInsurance", FieldKind::Numeric),
    ("insuranceMoney", FieldKind::Numeric),
    ("patientMoney", FieldKind::Numeric),
    ("patientPayTogetherMoney", FieldKind::Numeric),
];

const PATIENT_DETAIL_SCHEMA: [(&str, FieldKind); 15] = [
    ("patientDetailId", FieldKind::IdCode),
    ("pulse", FieldKind::Numeric),
    ("temperature", FieldKind::Numeric),
    ("bloodPressureMax", FieldKind::Numeric),
    ("bloodPressureMin", FieldKind::Numeric),
    ("breath", FieldKind::Numeric),
    ("weight", FieldKind::Numeric),
    ("height", FieldKind::Numeric),
    ("bmi", FieldKind::Numeric),
    ("waistCircumference", FieldKind::Numeric),
    ("chestCircumference", FieldKind::Numeric),
    ("leftEyeGlasses", FieldKind::Numeric),
    ("leftEyeNoGlasses", FieldKind::Numeric),
    ("rightEyeGlasses", FieldKind::Numeric),
    ("rightEyeNoGlasses", FieldKind::Numeric),
];

const TOP_LEVEL_KEYS: [&str; 4] = [
    "medicalRecordInfo",
    "medicalPatientDetailInfo",
    "serviceList",
    "drugList",
];

fn check_field_value(kind: FieldKind, val: &Value) -> Option<&'static str> {
    match kind {
        FieldKind::Text => match val {
            Value::Null | Value::String(_) => None,
            _ => Some("Input should be a valid string or null"),
        },
        FieldKind::IdCode => match val {
            Value::Null | Value::String(_) => None,
            Value::Number(n) if n.is_i64() || n.is_u64() => None,
            _ => Some("Input should be a valid string, integer, or null"),
        },
        FieldKind::Numeric => match val {
            Value::Null | Value::String(_) | Value::Number(_) => None,
            _ => Some("Input should be a valid string, number, or null"),
        },
        FieldKind::StringList => match val {
            Value::Array(items) if items.iter().all(Value::is_string) => None,
            Value::Array(_) => Some("List items should be valid strings"),
            _ => Some("Input should be a valid list of strings"),
        },
    }
}

fn validate_object_schema(
    prefix: &str,
    obj: &Map<String, Value>,
    schema: &[(&str, FieldKind)],
    errors: &mut Vec<String>,
) {
    // Reject unknown keys (extra="forbid") — never echo values!
    for key in obj.keys() {
        if !schema.iter().any(|(name, _)| *name == key.as_str()) {
            errors.push(format!("{prefix}.{key}: Extra inputs are not permitted"));
        }
    }
    // Check required keys and value shapes.
    for &(name, kind) in schema {
        match obj.get(name) {
            None => errors.push(format!("{prefix}.{name}: Field required")),
            Some(val) => {
                if let Some(reason) = check_field_value(kind, val) {
                    errors.push(format!("{prefix}.{name}: {reason}"));
                }
            }
        }
    }
}

fn format_errors(errors: &[String]) -> String {
    let mut parts: Vec<String> = errors.iter().take(5).cloned().collect();
    if errors.len() > 5 {
        parts.push(format!("(+{} more)", errors.len() - 5));
    }
    parts.join("; ")
}

/// Validate a create payload against the canonical schema without mutating it.
///
/// Error details include JSON field paths and failure reasons only — offending values
/// are never echoed so patient PII cannot leak into logs or reports.
pub fn validate_payload(payload: &Value) -> Result<(), HsskError> {
    let mut errors: Vec<String> = Vec::new();

    let Some(root) = payload.as_object() else {
        let detail = "(root): Input should be a valid dictionary".to_string();
        return Err(HsskError::PayloadInvalid {
            message: format!("payload failed validation: {detail}"),
            msg: Msg::new(MessageCode::RowPayloadInvalid).with_detail(detail),
        });
    };

    // Reject unknown top-level keys.
    for key in root.keys() {
        if !TOP_LEVEL_KEYS.contains(&key.as_str()) {
            errors.push(format!("{key}: Extra inputs are not permitted"));
        }
    }

    // Validate medicalRecordInfo
    match root.get("medicalRecordInfo") {
        None => errors.push("medicalRecordInfo: Field required".to_string()),
        Some(Value::Object(rec)) => {
            validate_object_schema("medicalRecordInfo", rec, &RECORD_INFO_SCHEMA, &mut errors);
        }
        Some(_) => errors.push("medicalRecordInfo: Input should be a valid dictionary".to_string()),
    }

    // Validate medicalPatientDetailInfo
    match root.get("medicalPatientDetailInfo") {
        None => errors.push("medicalPatientDetailInfo: Field required".to_string()),
        Some(Value::Object(det)) => {
            validate_object_schema(
                "medicalPatientDetailInfo",
                det,
                &PATIENT_DETAIL_SCHEMA,
                &mut errors,
            );
        }
        Some(_) => {
            errors.push("medicalPatientDetailInfo: Input should be a valid dictionary".to_string())
        }
    }

    // Validate serviceList & drugList
    for list_key in ["serviceList", "drugList"] {
        match root.get(list_key) {
            None => errors.push(format!("{list_key}: Field required")),
            Some(Value::Array(_)) => {}
            Some(_) => errors.push(format!("{list_key}: Input should be a valid list")),
        }
    }

    if !errors.is_empty() {
        let detail = format_errors(&errors);
        return Err(HsskError::PayloadInvalid {
            message: format!("payload failed validation: {detail}"),
            msg: Msg::new(MessageCode::RowPayloadInvalid).with_detail(detail),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::payload::templates::{
        NORMAL, PATIENT_DETAIL_TARGETS, RECORD_INFO_TARGETS, default_payload,
        patient_detail_template, record_info_template,
    };

    #[test]
    fn record_schema_matches_template_keys_and_targets() {
        let schema_keys: BTreeSet<&str> = RECORD_INFO_SCHEMA.iter().map(|(k, _)| *k).collect();
        let target_keys: BTreeSet<&str> = RECORD_INFO_TARGETS.iter().copied().collect();
        let tpl = record_info_template(NORMAL);
        let tpl_keys: BTreeSet<&str> = tpl.keys().map(String::as_str).collect();

        assert_eq!(schema_keys.len(), 60);
        assert_eq!(schema_keys, target_keys);
        assert_eq!(schema_keys, tpl_keys);
    }

    #[test]
    fn patient_detail_schema_matches_template_keys_and_targets() {
        let schema_keys: BTreeSet<&str> = PATIENT_DETAIL_SCHEMA.iter().map(|(k, _)| *k).collect();
        let target_keys: BTreeSet<&str> = PATIENT_DETAIL_TARGETS.iter().copied().collect();
        let tpl = patient_detail_template();
        let tpl_keys: BTreeSet<&str> = tpl.keys().map(String::as_str).collect();

        assert_eq!(schema_keys.len(), 15);
        assert_eq!(schema_keys, target_keys);
        assert_eq!(schema_keys, tpl_keys);
    }

    #[test]
    fn validate_payload_accepts_default_and_never_leaks_pii() {
        let mut payload = default_payload(NORMAL);
        validate_payload(&payload).unwrap();

        payload["medicalRecordInfo"]["secret_patient_note"] =
            Value::String("Nguyễn Văn A — HIV+".to_string());
        let err = validate_payload(&payload).unwrap_err();
        let msg = err.msg().expect("PayloadInvalid carries Msg");
        assert_eq!(msg.code, MessageCode::RowPayloadInvalid);
        let detail = msg.detail.as_deref().unwrap_or("");
        assert!(detail.contains("secret_patient_note"));
        assert!(!detail.contains("HIV"));
        assert!(!detail.contains("Nguyễn"));
    }
}
