//! Assemble the `medical-history` create payload from a coerced row, mapping defaults, and resolved `patientId`.

use serde_json::Value;

use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{MessageCode, Msg, render_en};
use hssk_schema::excel::coerce::{RowResult, check_row_facility_mismatch};
use hssk_schema::mapping::MappingConfig;

use crate::medical_history::{schema, templates};

/// Return any mapped `target` names in `mapping.columns` that are not valid API fields.
pub fn validate_targets(mapping: &MappingConfig) -> Vec<String> {
    mapping
        .columns
        .values()
        .filter(|spec| !templates::is_valid_target(&spec.target))
        .map(|spec| spec.target.clone())
        .collect()
}

/// Re-export of the zero-PII schema gate.
pub fn validate_payload(payload: &Value) -> Result<(), HsskError> {
    schema::validate_payload(payload)
}

/// Build the merged payload base once per run (canonical template + `mapping.defaults`).
pub fn prepare_base(mapping: &MappingConfig) -> Value {
    let mut base = templates::default_payload(templates::NORMAL);
    if let Some(root) = base.as_object_mut() {
        if let Some(Value::Object(rec)) = root.get("medicalRecordInfo") {
            let merged = templates::deep_merge(rec, &mapping.defaults.medical_record_info);
            root.insert("medicalRecordInfo".to_string(), Value::Object(merged));
        }
        if let Some(Value::Object(det)) = root.get("medicalPatientDetailInfo") {
            let merged = templates::deep_merge(det, &mapping.defaults.medical_patient_detail_info);
            root.insert(
                "medicalPatientDetailInfo".to_string(),
                Value::Object(merged),
            );
        }
    }
    base
}

/// Assemble the full health-examination create payload for one patient and validate it.
pub fn build(
    row: &RowResult,
    base: &Value,
    patient_id: Value,
    medical_identifier_code: Option<&str>,
    profile: Option<&ProfileData>,
) -> Result<Value, HsskError> {
    if let Some(mismatch_msg) =
        check_row_facility_mismatch(row, profile.and_then(|p| p.healthfacilities_id.as_deref()))
    {
        return Err(HsskError::PayloadInvalid {
            message: render_en(&mismatch_msg),
            msg: mismatch_msg,
        });
    }

    let mut payload = base.clone();
    if !payload.is_object() {
        return Err(HsskError::Config(
            "payload base must be a JSON object".to_string(),
        ));
    }

    if let Some(detail) = payload
        .get_mut("medicalPatientDetailInfo")
        .and_then(Value::as_object_mut)
    {
        for (target, value) in &row.values {
            if templates::is_patient_detail_target(target) {
                detail.insert(target.clone(), value.clone());
            }
        }
    }

    if let Some(record) = payload
        .get_mut("medicalRecordInfo")
        .and_then(Value::as_object_mut)
    {
        for (target, value) in &row.values {
            if templates::is_record_info_target(target) {
                record.insert(target.clone(), value.clone());
            }
        }

        record.insert("patientId".to_string(), patient_id);
        if let Some(mic) = medical_identifier_code {
            record.insert(
                "medicalIdentifierCode".to_string(),
                Value::String(mic.to_string()),
            );
        }

        // Mirror diagnosesDischarge into diagnosesDischargeList when list wasn't explicitly provided.
        if row.values.contains_key("diagnosesDischarge")
            && !row.values.contains_key("diagnosesDischargeList")
            && let Some(diag) = record.get("diagnosesDischarge").cloned()
        {
            record.insert(
                "diagnosesDischargeList".to_string(),
                Value::Array(vec![diag]),
            );
        }

        // healthfacilitiesId is stamped from profile when non-empty.
        // doctorName uses profile.display_name as last-resort fallback only.
        if let Some(prof) = profile {
            if let Some(fid) = prof.healthfacilities_id.as_deref()
                && !fid.is_empty()
            {
                record.insert(
                    "healthfacilitiesId".to_string(),
                    Value::String(fid.to_string()),
                );
            }
            let doctor_empty = match record.get("doctorName") {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) => s.is_empty(),
                _ => false,
            };
            if doctor_empty && !prof.display_name.is_empty() {
                record.insert(
                    "doctorName".to_string(),
                    Value::String(prof.display_name.clone()),
                );
            }
        }
    }

    validate_payload(&payload)?;
    Ok(payload)
}

/// Pre-send guard for live and dry-run batch runners: ensures `medicalRecordInfo.healthfacilitiesId`
/// has been resolved via profile, `mapping.defaults`, or existing-record fallback before sending.
pub fn ensure_facility_resolved(payload: &Value) -> Result<(), HsskError> {
    let resolved = payload
        .get("medicalRecordInfo")
        .and_then(|r| r.get("healthfacilitiesId"))
        .is_some_and(|v| match v {
            Value::String(s) => !s.trim().is_empty(),
            Value::Number(_) => true,
            _ => false,
        });

    if !resolved {
        let detail = "medicalRecordInfo.healthfacilitiesId: missing facility ID — reload account profile or configure defaults.medicalRecordInfo.healthfacilitiesId";
        return Err(HsskError::PayloadInvalid {
            message: format!("payload failed validation: {detail}"),
            msg: Msg::new(MessageCode::RowPayloadInvalid).with_detail(detail),
        });
    }

    Ok(())
}
