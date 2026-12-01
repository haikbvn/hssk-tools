//! HSSK `medical-history` API calls over `DynTransport<'_>`: patient search/resolve,
//! record detail fetch, create, update, and delete.

use serde_json::{Map, Value};

use hssk_platform::api::adapters::find_patient_list;
pub use hssk_platform::api::adapters::{extract_patient_ref, extract_record_id};
use hssk_platform::api::transport::DynTransport;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{MessageCode, Msg, format_py_repr_str};
use hssk_schema::mapping::{MultiMatchPolicy, SearchSpec};

pub const SEARCH_PATH: &str = "/api/v1/report/patient/search";
pub const CREATE_PATH: &str = "/api/v1/medical-record/medical-record/health-examination/create";
pub const DETAIL_PATH: &str = "/api/v1/medical-record/medical-record/health-examination/get-detail";
pub const UPDATE_PATH: &str = "/api/v1/medical-record/medical-record/health-examination/update";
pub const DELETE_PATH: &str =
    "/api/v1/medical-record/medical-record/medical-record-object-information/delete";

pub const SEARCH_FIELDS: &[&str] = &[
    "fullname",
    "medicalIdentifierCode",
    "identification",
    "homePhoneNumber",
    "personalPhoneNumber",
    "healthInsuranceNumber",
];

const ECHOED_ID_FIELDS: &[&str] = &[
    "medicalIdentifierCode",
    "identification",
    "citizenIdentification",
    "healthInsuranceNumber",
    "personalPhoneNumber",
    "householdCode",
];

/// Single resolved patient candidate returned by [`resolve_patient`].
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPatient {
    pub patient_id: Value,
    pub medical_identifier_code: Option<String>,
    pub fullname: Option<String>,
    pub record: Map<String, Value>,
}

/// Thin drift-free wrapper over [`find_patient_list`].
pub fn find_patient_list_bare(data: &Value) -> Vec<Map<String, Value>> {
    find_patient_list(data, None)
}

/// POST `/api/v1/report/patient/search` broadcasting `query` across all 6 website search fields.
pub async fn search_patients(
    transport: DynTransport<'_>,
    query: &str,
    search_spec: &SearchSpec,
    on_raw: Option<&mut (dyn FnMut(&Value) + Send)>,
    on_drift: Option<&mut (dyn FnMut(&str) + Send)>,
) -> Result<Vec<Map<String, Value>>, HsskError> {
    let mut body = Map::new();
    for &field in SEARCH_FIELDS {
        body.insert(field.to_string(), Value::String(query.to_string()));
    }
    body.insert(
        "profileStatus".to_string(),
        Value::String(search_spec.profile_status.clone()),
    );
    body.insert("page".to_string(), Value::Number(search_spec.page.into()));
    body.insert("size".to_string(), Value::Number(search_spec.size.into()));

    let data = transport
        .post_json(SEARCH_PATH, &Value::Object(body))
        .await?;
    if let Some(cb) = on_raw {
        cb(&data);
    }
    let drift_cb: Option<&mut dyn FnMut(&str)> = on_drift.map(|cb| cb as &mut dyn FnMut(&str));
    Ok(find_patient_list(&data, drift_cb))
}

fn value_matches_trimmed(val: &Value, q: &str) -> bool {
    match val {
        Value::Null => false,
        Value::String(s) => s.trim() == q,
        Value::Number(n) => n.to_string().trim() == q,
        Value::Bool(b) => (if *b { "True" } else { "False" }) == q,
        other => other.to_string().trim() == q,
    }
}

fn echoed_exact(record: &Map<String, Value>, query: &str) -> bool {
    let q = query.trim();
    ECHOED_ID_FIELDS
        .iter()
        .any(|f| record.get(*f).is_some_and(|v| value_matches_trimmed(v, q)))
}

fn opt_string_field(record: &Map<String, Value>, key: &str) -> Option<String> {
    match record.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(other) => Some(other.to_string()),
    }
}

/// Resolve the single patient record for `query`, or return `PatientNotFound` / `MultiMatch`.
///
/// Refuses ambiguous multi-matches unless `search_spec.multi_match == MultiMatchPolicy::First`.
pub async fn resolve_patient(
    transport: DynTransport<'_>,
    query: &str,
    search_spec: &SearchSpec,
    on_raw: Option<&mut (dyn FnMut(&Value) + Send)>,
    on_drift: Option<&mut (dyn FnMut(&str) + Send)>,
) -> Result<ResolvedPatient, HsskError> {
    let candidates = search_patients(transport, query, search_spec, on_raw, on_drift).await?;
    let repr_q = format_py_repr_str(query);
    if candidates.is_empty() {
        return Err(HsskError::PatientNotFound {
            message: format!("no patient found for {repr_q}"),
            msg: Some(Msg::new(MessageCode::RowNoPatient).with("query", repr_q)),
        });
    }

    let exact: Vec<Map<String, Value>> = candidates
        .iter()
        .filter(|c| echoed_exact(c, query))
        .cloned()
        .collect();
    let mut pool = if exact.is_empty() { candidates } else { exact };

    let chosen = if pool.len() > 1 {
        match search_spec.multi_match {
            MultiMatchPolicy::First => pool.swap_remove(0),
            MultiMatchPolicy::Error => {
                let count = pool.len();
                return Err(HsskError::MultiMatch {
                    message: format!("{count} patients match {repr_q}"),
                    candidates: pool.into_iter().map(Value::Object).collect(),
                    msg: Some(
                        Msg::new(MessageCode::RowMultiMatch)
                            .with("count", count as u64)
                            .with("query", repr_q),
                    ),
                });
            }
            MultiMatchPolicy::Skip => {
                let count = pool.len();
                return Err(HsskError::MultiMatch {
                    message: format!("{count} patients match {repr_q}; skipping"),
                    candidates: pool.into_iter().map(Value::Object).collect(),
                    msg: Some(
                        Msg::new(MessageCode::RowMultiMatch)
                            .with("count", count as u64)
                            .with("query", repr_q)
                            .with("skipping", true),
                    ),
                });
            }
        }
    } else {
        pool.swap_remove(0)
    };

    let pid = chosen
        .get("patientId")
        .filter(|v| !v.is_null())
        .or_else(|| chosen.get("id").filter(|v| !v.is_null()))
        .cloned()
        .ok_or_else(|| HsskError::PatientNotFound {
            message: format!("match for {repr_q} has no patientId field"),
            msg: Some(Msg::new(MessageCode::RowMatchNoPatientId).with("query", repr_q)),
        })?;

    let medical_identifier_code = opt_string_field(&chosen, "medicalIdentifierCode");
    let fullname = opt_string_field(&chosen, "fullname")
        .filter(|s| !s.is_empty())
        .or_else(|| opt_string_field(&chosen, "fullName").filter(|s| !s.is_empty()));

    Ok(ResolvedPatient {
        patient_id: pid,
        medical_identifier_code,
        fullname,
        record: chosen,
    })
}

/// POST the create payload. Returns `(record_id_or_none, raw_response)`.
pub async fn create_exam(
    transport: DynTransport<'_>,
    payload: &Value,
) -> Result<(Option<Value>, Value), HsskError> {
    let data = transport.post_json(CREATE_PATH, payload).await?;
    Ok((extract_record_id(&data), data))
}

fn record_id_segment(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// GET the full record structure for an existing medical record.
pub async fn fetch_record_detail(
    transport: DynTransport<'_>,
    medical_record_id: &Value,
) -> Result<Value, HsskError> {
    let path = format!("{DETAIL_PATH}/{}", record_id_segment(medical_record_id));
    let data = transport.get_json(&path, &[]).await?;
    if let Value::Object(ref map) = data {
        if let Some(Value::Object(inner)) = map.get("data") {
            return Ok(Value::Object(inner.clone()));
        }
        return Ok(data);
    }
    Ok(Value::Object(Map::new()))
}

/// POST the update payload. Returns `(record_id_or_none, raw_response)`.
pub async fn update_record(
    transport: DynTransport<'_>,
    payload: &Value,
) -> Result<(Option<Value>, Value), HsskError> {
    let data = transport.post_json(UPDATE_PATH, payload).await?;
    Ok((extract_record_id(&data), data))
}

/// POST an empty-body (`Content-Length: 0`) delete for `medical_record_id`.
///
/// Returns `(medical_record_id, raw_response)` so the results table stays populated and the
/// runner never emits `LogNoRecordId`.
pub async fn delete_record(
    transport: DynTransport<'_>,
    medical_record_id: &Value,
) -> Result<(Value, Value), HsskError> {
    let path = format!("{DELETE_PATH}/{}", record_id_segment(medical_record_id));
    let data = transport.post_empty(&path).await?;
    Ok((medical_record_id.clone(), data))
}
