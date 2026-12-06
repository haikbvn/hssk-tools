//! HSSK `health-checkup` API endpoints, lazy run-scoped `CatalogCache`, and multipart submit.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use nexa_platform::api::transport::DynTransport;
use nexa_platform::errors::NexaError;
use nexa_platform::events::{MessageCode, Msg};
use nexa_tabular::schema::payload_invalid_error;

use crate::api::adapters::{extract_record_id, find_patient_list};

pub use crate::patient::{ResolvedPatient, SEARCH_PATH, resolve_patient};

pub const CREATE_PATH: &str = "/api/v1/medical-record/synchronized-create-medical-record-ex/create";
pub const DELETE_4210_PATH: &str =
    "/api/v1/medical-record/medical-record/medical-record-4210/delete-medical-record";
pub const PATIENT_DETAIL_PATH: &str = "/api/v1/patient/patients/get-detail-new";
pub const PATIENT_INSURANCE_PATH: &str = "/api/v1/patient/patient-healthinsurances/get-all";
pub const TYPE_EXAM_PATH: &str = "/api/v1/resource/cats-type-examination/get-all";
pub const EXAM_OBJECT_PATH: &str = "/api/v1/resource/cats-examination-object/get-all";
pub const HEALTHCHECK_DETAILS_PATH: &str = "/api/v1/resource/cats-healthcheck-details/get-all";
pub const ICD10_PATH: &str = "/api/v1/resource/cats-icd10/get-all";
pub const PROVINCES_NEW_PATH: &str = "/api/v1/resource/provinces-new/get-all";
pub const WARDS_NEW_PATH: &str = "/api/v1/resource/wards-new/get-all";
pub const JOBS_PATH: &str = "/api/v1/resource/jobs/get-all";

const FALLBACK_EXAM_TYPE_IDS: [i64; 3] = [100, 15, 16];

/// Static fallback catalog for `H01`–`H39` when `cats-healthcheck-details/get-all` returns empty.
pub const STATIC_HEALTHCHECK_DETAILS: &[(i64, &str, &str, i64, Option<&str>)] = &[
    // serviceId = 1: CBCS (Công thức máu)
    (1, "H01", "Hồng cầu (RBC)", 1, Some("10^12/L")),
    (1, "H02", "Bạch cầu (WBC)", 2, Some("10^9/L")),
    (1, "H03", "Tiểu cầu (PLT)", 3, Some("10^9/L")),
    (1, "H04", "Huyết sắc tố (Hb)", 4, Some("g/L")),
    (1, "H05", "Hematocrit (Hct)", 5, Some("%")),
    // serviceId = 2: bloodChemistrys (Sinh hóa máu)
    (2, "H06", "Đường máu (Glucose)", 6, Some("mmol/L")),
    (2, "H07", "Ure", 7, Some("mmol/L")),
    (2, "H08", "Creatinin", 8, Some("µmol/L")),
    (2, "H09", "AST (GOT)", 9, Some("U/L")),
    (2, "H10", "ALT (GPT)", 10, Some("U/L")),
    (2, "H11", "Acid Uric", 11, Some("µmol/L")),
    (2, "H12", "Cholesterol toàn phần", 12, Some("mmol/L")),
    (2, "H13", "Triglyceride", 13, Some("mmol/L")),
    (2, "H14", "HDL-Cholesterol", 14, Some("mmol/L")),
    (2, "H15", "LDL-Cholesterol", 15, Some("mmol/L")),
    (2, "H16", "GGT", 16, Some("U/L")),
    (2, "H17", "HbA1c", 17, Some("%")),
    // serviceId = 3: immunitys (Miễn dịch / Huyết thanh)
    (3, "H18", "HBsAg", 18, None),
    (3, "H19", "Anti-HBs", 19, Some("mIU/mL")),
    (3, "H20", "Anti-HCV", 20, None),
    (3, "H21", "HIV", 21, None),
    (3, "H22", "RPR (Giang mai)", 22, None),
    // serviceId = 4: urines (Nước tiểu)
    (4, "H23", "Tỷ trọng (SG)", 23, None),
    (4, "H24", "pH nước tiểu", 24, None),
    (4, "H25", "Bạch cầu niệu (LEU)", 25, None),
    (4, "H26", "Nitrit (NIT)", 26, None),
    (4, "H27", "Protein niệu (PRO)", 27, None),
    (4, "H28", "Đường niệu (GLU)", 28, None),
    (4, "H29", "Ketone (KET)", 29, None),
    (4, "H30", "Urobilinogen (UBG)", 30, None),
    (4, "H31", "Hồng cầu niệu (BLD)", 31, None),
    // serviceId = 3: optional extra tests
    (3, "H32", "Bilirubin toàn phần", 32, Some("µmol/L")),
    (3, "H33", "Protein toàn phần", 33, Some("g/L")),
    (3, "H34", "Albumin", 34, Some("g/L")),
    (3, "H35", "CRP", 35, Some("mg/L")),
    (3, "H36", "TSH", 36, Some("µIU/mL")),
    // serviceId = 6: serviceImages (Chẩn đoán hình ảnh & Thăm dò chức năng)
    (6, "H37", "X-quang tim phổi thẳng", 37, None),
    (6, "H38", "Siêu âm ổ bụng tổng quát", 38, None),
    (6, "H39", "Điện tâm đồ (ECG)", 39, None),
];

#[derive(Debug, Clone, PartialEq)]
pub struct ExamTypeItem {
    pub id: i64,
    pub group_type: Option<i64>,
    pub code: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExamObjectItem {
    pub object_id: Value,
    pub code_vi: Option<String>,
    pub name_vi: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HealthcheckDetailItem {
    pub service_id: i64,
    pub service_code: String,
    pub index_name: String,
    pub order_number: i64,
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Icd10Item {
    pub icd10_id: Value,
    pub code_vi: String,
    pub name_vi: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdminUnitItem {
    pub id: Value,
    pub code: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone)]
struct CachedExamType {
    item: ExamTypeItem,
    name_norm: String,
}

#[derive(Debug, Clone)]
struct CachedExamObject {
    item: ExamObjectItem,
    id_str: String,
    name_norm: String,
    stripped_norm: String,
}

#[derive(Debug, Clone)]
struct CachedAdminUnit {
    item: AdminUnitItem,
    id_str: String,
    name_norm: String,
    stripped_norm: String,
    split_name_norm: Option<String>,
}

impl CachedAdminUnit {
    fn new(item: AdminUnitItem, prefixes: &[&str]) -> Self {
        let id_str = value_as_id_str(&item.id);
        let name_norm = normalize_vi(&item.name);
        let stripped_norm = if prefixes.is_empty() {
            String::new()
        } else {
            strip_admin_prefix(&name_norm, prefixes).to_string()
        };
        Self {
            item,
            id_str,
            name_norm,
            stripped_norm,
            split_name_norm: None,
        }
    }

    fn new_job(item: AdminUnitItem) -> Self {
        let id_str = value_as_id_str(&item.id);
        let name_norm = normalize_vi(&item.name);
        let split_name_norm = match crate::catalogs::split_job_code_and_name(&item.name) {
            (Some(_), split_name) => Some(normalize_vi(split_name)),
            (None, _) => None,
        };
        Self {
            item,
            id_str,
            name_norm,
            stripped_norm: String::new(),
            split_name_norm,
        }
    }
}

fn value_as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_u64().map(|u| u as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn value_as_trimmed_str(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub(crate) fn value_as_id_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn first_str(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| map.get(*k).and_then(value_as_trimmed_str))
}

fn first_val(map: &Map<String, Value>, keys: &[&str]) -> Option<Value> {
    keys.iter()
        .find_map(|k| map.get(*k).filter(|v| !v.is_null()).cloned())
}

/// Normalize Vietnamese text to lowercase ASCII with collapsed whitespace (`đ`/`Đ` -> `d`).
pub fn normalize_vi(input: &str) -> String {
    let composed = nexa_tabular::excel::reader::normalize_header_key(input);
    let mut out = String::with_capacity(composed.len());
    let mut prev_space = true;
    for ch in composed.chars() {
        let mapped = match ch {
            'à' | 'á' | 'ả' | 'ã' | 'ạ' | 'ă' | 'ằ' | 'ắ' | 'ẳ' | 'ẵ' | 'ặ' | 'â' | 'ầ' | 'ấ'
            | 'ẩ' | 'ẫ' | 'ậ' | 'À' | 'Á' | 'Ả' | 'Ã' | 'Ạ' | 'Ă' | 'Ằ' | 'Ắ' | 'Ẳ' | 'Ẵ' | 'Ặ'
            | 'Â' | 'Ầ' | 'Ấ' | 'Ẩ' | 'Ẫ' | 'Ậ' => 'a',
            'đ' | 'Đ' => 'd',
            'è' | 'é' | 'ẻ' | 'ẽ' | 'ẹ' | 'ê' | 'ề' | 'ế' | 'ể' | 'ễ' | 'ệ' | 'È' | 'É' | 'Ẻ'
            | 'Ẽ' | 'Ẹ' | 'Ê' | 'Ề' | 'Ế' | 'Ể' | 'Ễ' | 'Ệ' => 'e',
            'ì' | 'í' | 'ỉ' | 'ĩ' | 'ị' | 'Ì' | 'Í' | 'Ỉ' | 'Ĩ' | 'Ị' => 'i',
            'ò' | 'ó' | 'ỏ' | 'õ' | 'ọ' | 'ô' | 'ồ' | 'ố' | 'ổ' | 'ỗ' | 'ộ' | 'ơ' | 'ờ' | 'ớ'
            | 'ở' | 'ỡ' | 'ợ' | 'Ò' | 'Ó' | 'Ỏ' | 'Õ' | 'Ọ' | 'Ô' | 'Ồ' | 'Ố' | 'Ổ' | 'Ỗ' | 'Ộ'
            | 'Ơ' | 'Ờ' | 'Ớ' | 'Ở' | 'Ỡ' | 'Ợ' => 'o',
            'ù' | 'ú' | 'ủ' | 'ũ' | 'ụ' | 'ư' | 'ừ' | 'ứ' | 'ử' | 'ữ' | 'ự' | 'Ù' | 'Ú' | 'Ủ'
            | 'Ũ' | 'Ụ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ử' | 'Ữ' | 'Ự' => 'u',
            'ỳ' | 'ý' | 'ỷ' | 'ỹ' | 'ỵ' | 'Ỳ' | 'Ý' | 'Ỷ' | 'Ỹ' | 'Ỵ' => 'y',
            c if c.is_ascii_alphanumeric() => c.to_ascii_lowercase(),
            _ => ' ',
        };
        if mapped == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(mapped);
            prev_space = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn strip_admin_prefix<'a>(norm: &'a str, prefixes: &[&str]) -> &'a str {
    for &p in prefixes {
        if let Some(rest) = norm.strip_prefix(p) {
            return rest.trim();
        }
    }
    norm
}

const PROVINCE_PREFIXES: &[&str] = &["thanh pho ", "tinh ", "tp "];
const WARD_PREFIXES: &[&str] = &["phuong ", "xa ", "thi tran ", "dac khu "];

fn find_unique<'a, T>(
    mut iter: impl Iterator<Item = &'a T>,
    field_label: &str,
) -> Result<Option<&'a T>, NexaError> {
    let first = iter.next();
    if first.is_some() && iter.next().is_some() {
        return Err(payload_invalid_error(format!(
            "patientInfo.{field_label}: ambiguous catalog match"
        )));
    }
    Ok(first)
}

fn match_admin_unit(
    items: &[CachedAdminUnit],
    query: &str,
    prefixes: &[&str],
    field_label: &str,
) -> Result<Value, NexaError> {
    let q_trim = query.trim();
    if let Some(found) = items.iter().find(|item| {
        item.id_str.eq_ignore_ascii_case(q_trim)
            || item
                .item
                .code
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(q_trim))
    }) {
        return Ok(found.item.id.clone());
    }

    let q_norm = normalize_vi(q_trim);
    if let Some(found) = find_unique(
        items.iter().filter(|item| item.name_norm == q_norm),
        field_label,
    )? {
        return Ok(found.item.id.clone());
    }

    if !prefixes.is_empty() {
        let q_stripped = strip_admin_prefix(&q_norm, prefixes);
        if !q_stripped.is_empty()
            && let Some(found) = find_unique(
                items.iter().filter(|item| item.stripped_norm == q_stripped),
                field_label,
            )?
        {
            return Ok(found.item.id.clone());
        }
    }

    Err(payload_invalid_error(format!(
        "patientInfo.{field_label}: value not found in catalog"
    )))
}

/// Unwrap `{ "data": { ... } }` or root object from single-record responses like `get-detail-new`.
pub fn unwrap_detail_object(data: &Value) -> Map<String, Value> {
    if let Some(map) = data.as_object() {
        if let Some(Value::Object(inner)) = map.get("data") {
            return inner.clone();
        }
        return map.clone();
    }
    Map::new()
}

fn is_deleted(map: &Map<String, Value>) -> bool {
    map.get("isDelete").and_then(Value::as_bool) == Some(true)
}

/// GET `/api/v1/patient/patients/get-detail-new?patientId=<id>&healthFacilityId=0000`.
pub async fn fetch_patient_detail(
    transport: DynTransport<'_>,
    patient_id: &Value,
) -> Result<Map<String, Value>, NexaError> {
    let query = [
        ("patientId", value_as_id_str(patient_id)),
        ("healthFacilityId", "0000".to_string()),
    ];
    let resp = transport.get_json(PATIENT_DETAIL_PATH, &query).await?;
    check_code_10000(&resp, "HSSK patient detail API returned error code 10000")?;
    Ok(unwrap_detail_object(&resp))
}

/// GET `/api/v1/patient/patient-healthinsurances/get-all?patientId=<id>&healthFacilityId=0000`.
pub async fn fetch_patient_insurance(
    transport: DynTransport<'_>,
    patient_id: &Value,
) -> Result<Vec<Map<String, Value>>, NexaError> {
    let query = [
        ("patientId", value_as_id_str(patient_id)),
        ("healthFacilityId", "0000".to_string()),
    ];
    let resp = transport.get_json(PATIENT_INSURANCE_PATH, &query).await?;
    check_code_10000(
        &resp,
        "HSSK patient insurance API returned error code 10000",
    )?;
    Ok(find_patient_list(&resp, None))
}

fn truncated_resp_body(resp: &Value) -> String {
    resp.to_string().chars().take(1000).collect()
}

fn check_code_10000(resp: &Value, default_msg: &str) -> Result<(), NexaError> {
    let is_error_code = match resp.get("code") {
        Some(Value::Number(n)) => n.as_i64() == Some(10000) || n.as_u64() == Some(10000),
        Some(Value::String(s)) => s.trim() == "10000",
        _ => false,
    };
    if is_error_code {
        let msg = resp
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_msg);
        return Err(NexaError::ApiError {
            message: format!("API error 10000: {msg}"),
            status: Some(200),
            body: Some(truncated_resp_body(resp)),
        });
    }
    Ok(())
}

fn extract_obj_message(obj: &Map<String, Value>) -> Option<&str> {
    obj.get("message")
        .or_else(|| obj.get("msg"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn ensure_json_object_success(resp: &Value, context: &str) -> Result<(), NexaError> {
    check_code_10000(resp, &format!("{context} returned error code 10000"))?;

    let Some(obj) = resp.as_object() else {
        let detail = format!("{context} returned non-JSON object response on HTTP 200");
        return Err(NexaError::UncertainOutcome {
            message: detail.clone(),
            msg: Some(Msg::new(MessageCode::RowUncertainOutcome).with_detail(detail)),
        });
    };

    if obj.get("success").and_then(Value::as_bool) == Some(false) {
        let detail = extract_obj_message(obj).unwrap_or("success=false");
        return Err(NexaError::ApiError {
            message: format!("{context} error: {detail}"),
            status: Some(200),
            body: Some(truncated_resp_body(resp)),
        });
    }

    if obj.get("error").and_then(Value::as_bool) == Some(true) {
        let detail = extract_obj_message(obj).unwrap_or("error=true");
        return Err(NexaError::ApiError {
            message: format!("{context} error: {detail}"),
            status: Some(200),
            body: Some(truncated_resp_body(resp)),
        });
    }

    match obj.get("code") {
        Some(Value::Number(n)) => {
            let ok = matches!(n.as_i64(), Some(0 | 200)) || matches!(n.as_u64(), Some(0 | 200));
            if !ok {
                let detail = extract_obj_message(obj).unwrap_or("non-success status code");
                return Err(NexaError::ApiError {
                    message: format!("{context} returned error code {n}: {detail}"),
                    status: Some(200),
                    body: Some(truncated_resp_body(resp)),
                });
            }
        }
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if !matches!(trimmed, "0" | "200") {
                let detail = extract_obj_message(obj).unwrap_or("non-success status code");
                return Err(NexaError::ApiError {
                    message: format!("{context} returned error code '{trimmed}': {detail}"),
                    status: Some(200),
                    body: Some(truncated_resp_body(resp)),
                });
            }
        }
        _ => {}
    }

    Ok(())
}

/// POST multipart `dto` JSON string to `/api/v1/medical-record/synchronized-create-medical-record-ex/create`.
///
/// Uses a non-idempotent single-attempt POST (no retry after bytes may have hit the server) and
/// rejects non-JSON/HTML HTTP 200 payloads (`UncertainOutcome`) as well as error JSON envelopes
/// (`code == 10000`, `success == false`, `error == true`, or non-`0`/`200` `code`) so failed or
/// ambiguous sends are never marked `done` in the SQLite ledger.
pub async fn sync_create_checkup(
    transport: DynTransport<'_>,
    payload: &Value,
) -> Result<(Option<Value>, Value), NexaError> {
    let dto_json = serde_json::to_string(payload)?;
    let resp = transport
        .post_multipart_text_once(CREATE_PATH, &[("dto", dto_json)])
        .await?;

    ensure_json_object_success(&resp, "HSSK API")?;

    Ok((extract_record_id(&resp), resp))
}

/// POST JSON `{"medicalRecordId": <id>}` to
/// `/api/v1/medical-record/medical-record/medical-record-4210/delete-medical-record`.
///
/// Record-only delete (never deletes the underlying patient). Fails loudly on non-JSON/HTML
/// responses or error JSON envelopes (`code == 10000`, `success == false`, `error == true`, or
/// non-`0`/`200` `code`) so failed deletes never report `Deleted`.
pub async fn delete_checkup_record(
    transport: DynTransport<'_>,
    medical_record_id: &Value,
) -> Result<(Value, Value), NexaError> {
    let body = serde_json::json!({ "medicalRecordId": medical_record_id });
    let resp = transport.post_json(DELETE_4210_PATH, &body).await?;
    ensure_json_object_success(&resp, "HSSK delete API").map_err(|err| match err {
        NexaError::UncertainOutcome { message, .. } => NexaError::ApiError {
            message,
            status: Some(200),
            body: Some(truncated_resp_body(&resp)),
        },
        other => other,
    })?;
    Ok((medical_record_id.clone(), resp))
}

/// Run-scoped lazy catalog cache fetching each needed HSSK catalog at most once per run.
#[derive(Debug, Default)]
pub struct CatalogCache {
    exam_types: Option<Vec<CachedExamType>>,
    exam_objects: Option<Vec<CachedExamObject>>,
    healthcheck_details: Option<Vec<HealthcheckDetailItem>>,
    icd10: HashMap<String, Option<Icd10Item>>,
    provinces: Option<Vec<CachedAdminUnit>>,
    wards: HashMap<String, Vec<CachedAdminUnit>>,
    jobs: Option<Vec<CachedAdminUnit>>,
}

impl CatalogCache {
    pub fn new() -> Self {
        Self::default()
    }

    async fn get_exam_types(
        &mut self,
        transport: DynTransport<'_>,
    ) -> Result<&[CachedExamType], NexaError> {
        if self.exam_types.is_none() {
            let resp = transport.get_json(TYPE_EXAM_PATH, &[]).await?;
            check_code_10000(&resp, "HSSK exam types API returned error code 10000")?;
            let items = find_patient_list(&resp, None)
                .into_iter()
                .filter(|m| !is_deleted(m))
                .filter_map(|m| {
                    let id = first_val(&m, &["typeOfExaminationId", "id", "typeId"])
                        .and_then(|v| value_as_i64(&v))?;
                    let group_type = m.get("groupType").and_then(value_as_i64);
                    let code = first_str(&m, &["code", "codeVi"]);
                    let name = first_str(&m, &["nameVi", "name", "typeName"]).unwrap_or_default();
                    let name_norm = normalize_vi(&name);
                    Some(CachedExamType {
                        item: ExamTypeItem {
                            id,
                            group_type,
                            code,
                            name,
                        },
                        name_norm,
                    })
                })
                .collect();
            self.exam_types = Some(items);
        }
        Ok(self.exam_types.as_deref().unwrap_or(&[]))
    }

    /// Resolve `typeOfExamination` (`groupType == 3` preferred, fallback `{100, 15, 16}` when numeric).
    pub async fn resolve_exam_type(
        &mut self,
        transport: DynTransport<'_>,
        raw: &Value,
    ) -> Result<i64, NexaError> {
        let types = self.get_exam_types(transport).await?;
        let has_g3 = types.iter().any(|t| t.item.group_type == Some(3));

        if let Some(num) = value_as_i64(raw) {
            if has_g3
                && let Some(found) = types
                    .iter()
                    .find(|t| t.item.group_type == Some(3) && t.item.id == num)
            {
                return Ok(found.item.id);
            }
            if let Some(found) = types.iter().find(|t| t.item.id == num) {
                return Ok(found.item.id);
            }
            if FALLBACK_EXAM_TYPE_IDS.contains(&num) {
                return Ok(num);
            }
            if types.is_empty() {
                return Err(payload_invalid_error(
                    "medicalRecords.typeOfExamination: unsupported exam type code",
                ));
            }
            return Err(payload_invalid_error(
                "medicalRecords.typeOfExamination: exam type code not found in catalog",
            ));
        }

        let Some(text) = value_as_trimmed_str(raw) else {
            return Err(payload_invalid_error(
                "medicalRecords.typeOfExamination: Field required",
            ));
        };
        let norm = normalize_vi(&text);
        let matches_text = |t: &&CachedExamType| {
            t.item
                .code
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(&text))
                || t.name_norm == norm
        };
        if has_g3
            && let Some(found) = types
                .iter()
                .filter(|t| t.item.group_type == Some(3))
                .find(matches_text)
        {
            return Ok(found.item.id);
        }
        if let Some(found) = types.iter().find(matches_text) {
            return Ok(found.item.id);
        }
        static BUILTIN_EXAM_TYPES_NORM: OnceLock<Vec<(i64, String, String)>> = OnceLock::new();
        let builtins = BUILTIN_EXAM_TYPES_NORM.get_or_init(|| {
            crate::catalogs::BUILTIN_EXAM_TYPES
                .iter()
                .map(|&(id, _, name)| (id, id.to_string(), normalize_vi(name)))
                .collect()
        });
        if let Some((id, _, _)) = builtins.iter().find(|(_, id_str, name_norm)| {
            id_str == &text || (!norm.is_empty() && name_norm == &norm)
        }) {
            return Ok(*id);
        }

        Err(payload_invalid_error(
            "medicalRecords.typeOfExamination: exam type not found in catalog",
        ))
    }

    async fn get_exam_objects(
        &mut self,
        transport: DynTransport<'_>,
    ) -> Result<&[CachedExamObject], NexaError> {
        if self.exam_objects.is_none() {
            let resp = transport.get_json(EXAM_OBJECT_PATH, &[]).await?;
            check_code_10000(&resp, "HSSK exam objects API returned error code 10000")?;
            let items = find_patient_list(&resp, None)
                .into_iter()
                .filter(|m| !is_deleted(m))
                .filter_map(|m| {
                    let object_id = first_val(&m, &["objectId", "id"])?;
                    let code_vi = first_str(&m, &["codeVi", "code"]);
                    let name_vi =
                        first_str(&m, &["nameVi", "name", "objectName"]).unwrap_or_default();
                    let id_str = value_as_id_str(&object_id);
                    let name_norm = normalize_vi(&name_vi);
                    let stripped_norm = name_norm
                        .strip_prefix("ksk ")
                        .unwrap_or(&name_norm)
                        .trim()
                        .to_string();
                    Some(CachedExamObject {
                        item: ExamObjectItem {
                            object_id,
                            code_vi,
                            name_vi,
                        },
                        id_str,
                        name_norm,
                        stripped_norm,
                    })
                })
                .collect();
            self.exam_objects = Some(items);
        }
        Ok(self.exam_objects.as_deref().unwrap_or(&[]))
    }

    /// Resolve `reasonCode` via `cats-examination-object/get-all` (`objectId` / `codeVi` / normalized `nameVi`),
    /// stripping optional `"KSK:"` prefixes and falling back to built-in exam object codes.
    pub async fn resolve_exam_object(
        &mut self,
        transport: DynTransport<'_>,
        raw: &Value,
    ) -> Result<Value, NexaError> {
        let objects = self.get_exam_objects(transport).await?;
        let Some(text) = value_as_trimmed_str(raw) else {
            return Ok(Value::Null);
        };
        let norm = normalize_vi(&text);
        let norm_stripped = norm.strip_prefix("ksk ").unwrap_or(&norm).trim();

        if let Some(found) = objects.iter().find(|o| {
            o.id_str.eq_ignore_ascii_case(&text)
                || o.item
                    .code_vi
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case(&text))
                || (!norm.is_empty() && o.name_norm == norm)
                || (!norm_stripped.is_empty() && o.stripped_norm == norm_stripped)
        }) {
            return Ok(found.item.object_id.clone());
        }

        if let Some(builtin_code) = crate::catalogs::lookup_builtin_exam_object_code(&text) {
            if let Some(found) = objects.iter().find(|o| {
                o.id_str.eq_ignore_ascii_case(builtin_code)
                    || o.item
                        .code_vi
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(builtin_code))
            }) {
                return Ok(found.item.object_id.clone());
            }
            if let Ok(num) = builtin_code.parse::<i64>() {
                return Ok(Value::Number(num.into()));
            }
            return Ok(Value::String(builtin_code.to_string()));
        }

        if let Some(num) = value_as_i64(raw)
            && objects.is_empty()
        {
            return Ok(Value::Number(num.into()));
        }

        Err(payload_invalid_error(
            "medicalRecords.reasonCode: exam object not found in catalog",
        ))
    }

    /// Fetch non-deleted `cats-healthcheck-details/get-all`, sorted by `orderNumber`, falling back
    /// to [`STATIC_HEALTHCHECK_DETAILS`] (`H01`–`H39`) if the server returns an empty catalog.
    pub async fn get_healthcheck_details(
        &mut self,
        transport: DynTransport<'_>,
    ) -> Result<&[HealthcheckDetailItem], NexaError> {
        if self.healthcheck_details.is_none() {
            let resp = transport.get_json(HEALTHCHECK_DETAILS_PATH, &[]).await?;
            check_code_10000(
                &resp,
                "HSSK healthcheck details API returned error code 10000",
            )?;
            let mut items: Vec<HealthcheckDetailItem> = find_patient_list(&resp, None)
                .into_iter()
                .filter(|m| !is_deleted(m))
                .filter_map(|m| {
                    let service_id = m.get("serviceId").and_then(value_as_i64)?;
                    let service_code = first_str(&m, &["serviceCode", "code", "codeVi"])?;
                    let index_name =
                        first_str(&m, &["indexName", "nameVi", "name"]).unwrap_or_default();
                    let order_number = m.get("orderNumber").and_then(value_as_i64).unwrap_or(0);
                    let unit = first_str(&m, &["unit"]);
                    Some(HealthcheckDetailItem {
                        service_id,
                        service_code,
                        index_name,
                        order_number,
                        unit,
                    })
                })
                .collect();

            if items.is_empty() {
                items = STATIC_HEALTHCHECK_DETAILS
                    .iter()
                    .map(
                        |&(service_id, service_code, index_name, order_number, unit)| {
                            HealthcheckDetailItem {
                                service_id,
                                service_code: service_code.to_string(),
                                index_name: index_name.to_string(),
                                order_number,
                                unit: unit.map(str::to_string),
                            }
                        },
                    )
                    .collect();
            } else {
                items.sort_by(|a, b| {
                    a.order_number
                        .cmp(&b.order_number)
                        .then_with(|| a.service_code.cmp(&b.service_code))
                });
            }
            self.healthcheck_details = Some(items);
        }
        Ok(self.healthcheck_details.as_deref().unwrap_or(&[]))
    }

    /// Resolve a single ICD-10 code case-insensitively on `codeVi`, caching lookups across rows.
    pub async fn resolve_icd10(
        &mut self,
        transport: DynTransport<'_>,
        code: &str,
    ) -> Result<Icd10Item, NexaError> {
        let trimmed = code.trim();
        let key = trimmed.to_ascii_uppercase();
        if let Some(cached) = self.icd10.get(&key) {
            return cached.clone().ok_or_else(|| {
                payload_invalid_error("diseases: ICD-10 code not found in catalog")
            });
        }

        let query = [
            ("page", "1".to_string()),
            ("size", "50".to_string()),
            ("nameVi", trimmed.to_string()),
            ("getAll", "false".to_string()),
        ];
        let resp = transport.get_json(ICD10_PATH, &query).await?;
        check_code_10000(&resp, "HSSK ICD-10 API returned error code 10000")?;
        let found = find_patient_list(&resp, None)
            .into_iter()
            .filter(|m| !is_deleted(m))
            .find_map(|m| {
                let code_vi = first_str(&m, &["codeVi", "code"])?;
                if !code_vi.eq_ignore_ascii_case(trimmed) {
                    return None;
                }
                let icd10_id = first_val(&m, &["icd10Id", "id"])?;
                let name_vi = first_str(&m, &["nameVi", "name"]).unwrap_or_default();
                Some(Icd10Item {
                    icd10_id,
                    code_vi,
                    name_vi,
                })
            });

        self.icd10.insert(key, found.clone());
        found.ok_or_else(|| payload_invalid_error("diseases: ICD-10 code not found in catalog"))
    }

    async fn get_provinces(
        &mut self,
        transport: DynTransport<'_>,
    ) -> Result<&[CachedAdminUnit], NexaError> {
        if self.provinces.is_none() {
            let query = [("page", "1".to_string()), ("size", "500".to_string())];
            let resp = transport.get_json(PROVINCES_NEW_PATH, &query).await?;
            check_code_10000(&resp, "HSSK provinces API returned error code 10000")?;
            let items = find_patient_list(&resp, None)
                .into_iter()
                .filter(|m| !is_deleted(m))
                .filter_map(|m| {
                    let id = first_val(&m, &["provinceId", "id", "newProvinceId"])?;
                    let code = first_str(&m, &["code", "provinceCode", "codeVi"]);
                    let name =
                        first_str(&m, &["nameVi", "name", "provinceName"]).unwrap_or_default();
                    Some(CachedAdminUnit::new(
                        AdminUnitItem { id, code, name },
                        PROVINCE_PREFIXES,
                    ))
                })
                .collect();
            self.provinces = Some(items);
        }
        Ok(self.provinces.as_deref().unwrap_or(&[]))
    }

    /// Resolve a 2025 province name or ID via `provinces-new/get-all`.
    pub async fn resolve_province(
        &mut self,
        transport: DynTransport<'_>,
        query: &str,
        field_label: &str,
    ) -> Result<Value, NexaError> {
        let items = self.get_provinces(transport).await?;
        match_admin_unit(items, query, PROVINCE_PREFIXES, field_label)
    }

    async fn get_wards(
        &mut self,
        transport: DynTransport<'_>,
        province_id: &Value,
    ) -> Result<&[CachedAdminUnit], NexaError> {
        let pid_str = value_as_id_str(province_id);
        if !self.wards.contains_key(&pid_str) {
            let query = [
                ("page", "1".to_string()),
                ("size", "500".to_string()),
                ("provinceId", pid_str.clone()),
            ];
            let resp = transport.get_json(WARDS_NEW_PATH, &query).await?;
            check_code_10000(&resp, "HSSK wards API returned error code 10000")?;
            let items = find_patient_list(&resp, None)
                .into_iter()
                .filter(|m| !is_deleted(m))
                .filter_map(|m| {
                    let id = first_val(&m, &["wardId", "id", "newWardId"])?;
                    let code = first_str(&m, &["code", "wardCode", "codeVi"]);
                    let name = first_str(&m, &["nameVi", "name", "wardName"]).unwrap_or_default();
                    Some(CachedAdminUnit::new(
                        AdminUnitItem { id, code, name },
                        WARD_PREFIXES,
                    ))
                })
                .collect();
            self.wards.insert(pid_str.clone(), items);
        }
        Ok(self.wards.get(&pid_str).map(Vec::as_slice).unwrap_or(&[]))
    }

    /// Resolve a 2025 ward name or ID via `wards-new/get-all?provinceId=<id>`.
    pub async fn resolve_ward(
        &mut self,
        transport: DynTransport<'_>,
        province_id: &Value,
        query: &str,
        field_label: &str,
    ) -> Result<Value, NexaError> {
        let items = self.get_wards(transport, province_id).await?;
        match_admin_unit(items, query, WARD_PREFIXES, field_label)
    }

    async fn get_jobs(
        &mut self,
        transport: DynTransport<'_>,
    ) -> Result<&[CachedAdminUnit], NexaError> {
        if self.jobs.is_none() {
            let query = [("page", "1".to_string()), ("size", "500".to_string())];
            let resp = transport.get_json(JOBS_PATH, &query).await?;
            check_code_10000(&resp, "HSSK jobs API returned error code 10000")?;
            let items = find_patient_list(&resp, None)
                .into_iter()
                .filter(|m| !is_deleted(m))
                .filter_map(|m| {
                    let id = first_val(&m, &["jobId", "id"])?;
                    let code = first_str(&m, &["code", "jobCode", "codeVi"]);
                    let name = first_str(&m, &["nameVi", "name", "jobName"]).unwrap_or_default();
                    Some(CachedAdminUnit::new_job(AdminUnitItem { id, code, name }))
                })
                .collect();
            self.jobs = Some(items);
        }
        Ok(self.jobs.as_deref().unwrap_or(&[]))
    }

    /// Resolve a job name or ID via `jobs/get-all`, supporting `"04 - Công nhân"` composite labels.
    pub async fn resolve_job(
        &mut self,
        transport: DynTransport<'_>,
        query: &str,
    ) -> Result<Value, NexaError> {
        let items = self.get_jobs(transport).await?;
        let (code_opt, name_part) = crate::catalogs::split_job_code_and_name(query);

        if let Ok(matched) = match_admin_unit(items, query, &[], "jobId") {
            return Ok(matched);
        }

        if let Some(code) = code_opt
            && let Some(found) = find_unique(
                items.iter().filter(|item| {
                    item.item
                        .code
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(code))
                        || item.id_str.eq_ignore_ascii_case(code)
                }),
                "jobId",
            )?
        {
            return Ok(found.item.id.clone());
        }

        let name_norm = normalize_vi(name_part);
        if !name_norm.is_empty()
            && let Some(found) = find_unique(
                items.iter().filter(|item| {
                    item.name_norm == name_norm
                        || item
                            .split_name_norm
                            .as_deref()
                            .is_some_and(|s| s == name_norm)
                }),
                "jobId",
            )?
        {
            return Ok(found.item.id.clone());
        }

        Err(payload_invalid_error(
            "patientInfo.jobId: value not found in catalog",
        ))
    }
}
