//! Create a health-examination record (`src/hssk/api/exams.py`).

use serde_json::Value;

use crate::api::adapters::extract_record_id;
use crate::api::client::ApiClient;
use crate::errors::HsskError;

pub const CREATE_PATH: &str = "/api/v1/medical-record/medical-record/health-examination/create";

/// POST the create payload. Returns `(record_id_or_none, raw_response)`.
pub async fn create(
    client: &mut ApiClient,
    payload: &Value,
) -> Result<(Option<Value>, Value), HsskError> {
    let data = client.post(CREATE_PATH, Some(payload)).await?;
    Ok((extract_record_id(&data), data))
}
