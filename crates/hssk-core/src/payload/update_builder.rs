//! Build the update payload by reusing the create builder and stamping `medicalRecordId`
//! and update-only fields (`concludesDisease`, `deletedServiceIds`, `deletedDrugIds`).
//!
//! Mirrors `src/hssk/payload/update_builder.py` plus optional existing-record facility fallback.

use serde_json::Value;

use crate::auth::ProfileData;
use crate::errors::HsskError;
use crate::excel::coerce::RowResult;
use crate::mapping::MappingConfig;
use crate::payload::builder;

fn is_facility_populated(val: Option<&Value>) -> bool {
    match val {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Number(_)) => true,
        _ => false,
    }
}

/// Assemble the health-examination update payload for one patient.
#[allow(clippy::too_many_arguments)]
pub fn build_update(
    row: &RowResult,
    mapping: &MappingConfig,
    patient_id: Value,
    medical_record_id: Value,
    medical_identifier_code: Option<&str>,
    profile: Option<&ProfileData>,
    existing_facility_id: Option<&Value>,
    base_override: Option<&Value>,
) -> Result<Value, HsskError> {
    let owned_base;
    let base = match base_override {
        Some(b) => b,
        None => {
            owned_base = builder::prepare_base(mapping);
            &owned_base
        }
    };

    let mut payload = builder::build(row, base, patient_id, medical_identifier_code, profile)?;

    if let Some(rec) = payload
        .get_mut("medicalRecordInfo")
        .and_then(Value::as_object_mut)
    {
        if !is_facility_populated(rec.get("healthfacilitiesId"))
            && let Some(efid) = existing_facility_id
            && is_facility_populated(Some(efid))
        {
            rec.insert("healthfacilitiesId".to_string(), efid.clone());
        }
        rec.insert("medicalRecordId".to_string(), medical_record_id);
        rec.entry("concludesDisease".to_string())
            .or_insert(Value::Null);
    }

    if let Some(root) = payload.as_object_mut() {
        root.insert("deletedServiceIds".to_string(), Value::Array(Vec::new()));
        root.insert("deletedDrugIds".to_string(), Value::Array(Vec::new()));
    }

    Ok(payload)
}
