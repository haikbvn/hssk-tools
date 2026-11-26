//! Fetch, update, and delete existing health-examination records (`src/hssk/api/records.py`).

use serde_json::{Map, Value};

pub use crate::api::adapters::{extract_patient_ref, extract_record_id};
use crate::api::client::ApiClient;
use crate::errors::HsskError;

pub const DETAIL_PATH: &str = "/api/v1/medical-record/medical-record/health-examination/get-detail";
pub const UPDATE_PATH: &str = "/api/v1/medical-record/medical-record/health-examination/update";
pub const DELETE_PATH: &str =
    "/api/v1/medical-record/medical-record/medical-record-object-information/delete";

fn record_id_segment(id: &Value) -> String {
    match id {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// GET the full record structure for an existing medical record.
pub async fn fetch_detail(
    client: &mut ApiClient,
    medical_record_id: &Value,
) -> Result<Value, HsskError> {
    let path = format!("{DETAIL_PATH}/{}", record_id_segment(medical_record_id));
    let data = client.get(&path, None).await?;
    if let Value::Object(ref map) = data {
        if let Some(Value::Object(inner)) = map.get("data") {
            return Ok(Value::Object(inner.clone()));
        }
        return Ok(data);
    }
    Ok(Value::Object(Map::new()))
}

/// POST the update payload. Returns `(record_id_or_none, raw_response)`.
pub async fn update(
    client: &mut ApiClient,
    payload: &Value,
) -> Result<(Option<Value>, Value), HsskError> {
    let data = client.post(UPDATE_PATH, Some(payload)).await?;
    Ok((extract_record_id(&data), data))
}

/// POST an empty-body (`Content-Length: 0`) delete for `medical_record_id`.
///
/// Returns `(medical_record_id, raw_response)` so the results table stays populated and the
/// runner never emits `LOG_NO_RECORD_ID`.
pub async fn delete(
    client: &mut ApiClient,
    medical_record_id: &Value,
) -> Result<(Value, Value), HsskError> {
    let path = format!("{DELETE_PATH}/{}", record_id_segment(medical_record_id));
    let data = client.post(&path, None).await?;
    Ok((medical_record_id.clone(), data))
}
