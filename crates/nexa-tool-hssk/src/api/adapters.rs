//! Tolerant adapters for the site's undocumented response shapes — the one home for JSON probing.
//!
//! `on_drift` fires **only** when a non-empty response object shares no known container/list/ref
//! key (locate failure). A located-but-empty result is never drift.

use serde_json::{Map, Value};

pub use nexa_platform::api::adapters::DriftTracker;

const LIST_KEYS: &[&str] = &["items", "content", "records", "rows", "list", "data"];
const ENVELOPE_KEYS: &[&str] = &["data", "result", "response", "body"];
const REF_CONTAINER_KEYS: &[&str] = &["medicalRecordInfo", "medicalRecords"];

fn extract_objects(arr: &[Value]) -> Vec<Map<String, Value>> {
    arr.iter().filter_map(|v| v.as_object().cloned()).collect()
}

fn find_patient_list_inner(data: &Value) -> Vec<Map<String, Value>> {
    match data {
        Value::Array(arr) => extract_objects(arr),
        Value::Object(map) => {
            for &key in LIST_KEYS {
                if let Some(Value::Array(arr)) = map.get(key)
                    && arr.iter().any(Value::is_object)
                {
                    return extract_objects(arr);
                }
            }
            for &key in ENVELOPE_KEYS {
                if let Some(inner) = map.get(key) {
                    let found = find_patient_list_inner(inner);
                    if !found.is_empty() {
                        return found;
                    }
                }
            }
            for val in map.values() {
                if let Value::Array(arr) = val
                    && arr
                        .iter()
                        .any(|x| x.as_object().is_some_and(|o| o.contains_key("patientId")))
                {
                    return extract_objects(arr);
                }
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn search_shape_unrecognised(data: &Value) -> bool {
    let Some(map) = data.as_object() else {
        return false;
    };
    if map.is_empty() {
        return false;
    }
    !map.keys()
        .any(|k| LIST_KEYS.contains(&k.as_str()) || ENVELOPE_KEYS.contains(&k.as_str()))
}

/// Extract patient record objects from a search response; signal drift only on unrecognised shapes.
pub fn find_patient_list(
    data: &Value,
    on_drift: Option<&mut dyn FnMut(&str)>,
) -> Vec<Map<String, Value>> {
    let result = find_patient_list_inner(data);
    if result.is_empty()
        && let Some(cb) = on_drift
        && search_shape_unrecognised(data)
        && let Some(map) = data.as_object()
    {
        let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys.truncate(8);
        cb(&format!(
            "patient search: unexpected top-level keys {keys:?}"
        ));
    }
    result
}

fn non_null_value(val: Option<&Value>) -> Option<Value> {
    val.filter(|v| !v.is_null()).cloned()
}

fn string_or_scalar(val: Option<&Value>) -> Option<String> {
    match val {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(other) => Some(other.to_string()),
    }
}

fn extract_patient_ref_inner(detail: &Value) -> (Option<Value>, Option<String>) {
    let Some(mut map) = detail.as_object() else {
        return (None, None);
    };

    if let Some(Value::Object(inner)) = map.get("data") {
        map = inner;
    }

    for &container_key in REF_CONTAINER_KEYS {
        if let Some(Value::Object(container)) = map.get(container_key) {
            let pid = non_null_value(container.get("patientId"));
            let mic = string_or_scalar(container.get("medicalIdentifierCode"));
            if pid.is_some() {
                return (pid, mic);
            }
        }
    }

    let pid = non_null_value(map.get("patientId"));
    let mic = string_or_scalar(map.get("medicalIdentifierCode"));
    (pid, mic)
}

fn detail_shape_unrecognised(detail: &Value) -> bool {
    let Some(map) = detail.as_object() else {
        return false;
    };
    if map.is_empty() {
        return false;
    }
    let unwrapped = map.get("data").and_then(Value::as_object).unwrap_or(map);
    !unwrapped
        .keys()
        .any(|k| REF_CONTAINER_KEYS.contains(&k.as_str()))
        && !unwrapped.contains_key("patientId")
}

/// Extract `(patientId, medicalIdentifierCode)` from a `get-detail` response.
///
/// Signals drift only when the response has neither a recognised container nor a top-level
/// `patientId` key.
pub fn extract_patient_ref(
    detail: &Value,
    on_drift: Option<&mut dyn FnMut(&str)>,
) -> (Option<Value>, Option<String>) {
    let (pid, mic) = extract_patient_ref_inner(detail);
    if pid.is_none()
        && let Some(cb) = on_drift
        && detail_shape_unrecognised(detail)
        && let Some(map) = detail.as_object()
    {
        let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys.truncate(8);
        cb(&format!("record detail: unexpected keys {keys:?}"));
    }
    (pid, mic)
}

/// Pull the record id out of a create/update response without emitting drift.
pub fn extract_record_id(data: &Value) -> Option<Value> {
    let map = data.as_object()?;
    for key in ["medicalRecordId", "id", "recordId"] {
        if let Some(v) = map.get(key)
            && !v.is_null()
        {
            return Some(v.clone());
        }
    }
    if let Some(inner) = map.get("data") {
        if inner.is_object() {
            return extract_record_id(inner);
        }
        if !inner.is_null() && !inner.is_array() {
            return Some(inner.clone());
        }
    }
    None
}
