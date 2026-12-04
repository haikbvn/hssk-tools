//! Built-in 2025 Vietnamese administrative/clinical catalogs and live API sync helpers
//! for the `health-checkup` module and Excel template generation.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use hssk_platform::api::adapters::find_patient_list;
use hssk_platform::api::transport::DynTransport;
use hssk_platform::errors::HsskError;
use hssk_schema::excel::template::{
    ExamObjectCatalogRow, JobCatalogRow, ProvinceCatalogRow, TemplateCatalogData, WardCatalogRow,
};

use crate::health_checkup::api::{
    EXAM_OBJECT_PATH, JOBS_PATH, PROVINCES_NEW_PATH, TYPE_EXAM_PATH, normalize_vi,
};

pub const CATALOG_KEY_EXAM_OBJECTS: &str = "exam_objects";
pub const CATALOG_KEY_EXAM_TYPES: &str = "exam_types";
pub const CATALOG_KEY_PROVINCES_NEW: &str = "provinces_new";
pub const CATALOG_KEY_WARDS_NEW: &str = "wards_new";
pub const CATALOG_KEY_JOBS: &str = "jobs";

pub const HEALTH_CHECKUP_CATALOG_KEYS: &[&str] = &[
    CATALOG_KEY_EXAM_OBJECTS,
    CATALOG_KEY_PROVINCES_NEW,
    CATALOG_KEY_WARDS_NEW,
    CATALOG_KEY_JOBS,
];

const VN_ADMIN_2025_TSV: &str = include_str!("data/vn_admin_2025.tsv");

/// Built-in seed DTO for a health-checkup examination type (`cats-type-examination/get-all`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExamTypeOption {
    pub id: i64,
    pub group_type: Option<i64>,
    pub code: Option<String>,
    pub name: String,
}

/// Built-in offline seed for `cats-type-examination/get-all` (`groupType == 3`).
pub const BUILTIN_EXAM_TYPES: &[(i64, Option<i64>, &str)] = &[
    (100, Some(3), "Khám sức khỏe"),
    (15, Some(3), "Khám sức khỏe định kỳ"),
    (16, Some(3), "Khám sàng lọc"),
];

/// Return the built-in examination types (`groupType == 3`) as [`ExamTypeOption`] entries.
pub fn builtin_exam_types() -> Vec<ExamTypeOption> {
    BUILTIN_EXAM_TYPES
        .iter()
        .map(|&(id, group_type, name)| ExamTypeOption {
            id,
            group_type,
            code: None,
            name: name.to_string(),
        })
        .collect()
}

/// Built-in seed DTO for a health-checkup examination object (`DM Mã đối tượng KSK`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedExamObject {
    pub code: String,
    pub description: String,
    pub note: String,
}

/// Built-in seed DTO for a 2025 province/city (`DM Địa chỉ`, cols A-B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedProvince {
    pub name: String,
    pub code: String,
}

/// Built-in seed DTO for a 2025 ward/commune (`DM Địa chỉ`, cols C-F).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedWard {
    pub province_name: String,
    pub ward_name: String,
    pub province_code: String,
    pub ward_code: String,
}

/// Built-in seed DTO for an occupation (`DM Nghề nghiệp`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeedJob {
    pub name: String,
    pub code: String,
}

/// All 24 official examination objects from `DM Mã đối tượng KSK` (rows 2-25): `(code, description, note)`.
pub const BUILTIN_EXAM_OBJECTS: &[(&str, &str, &str)] = &[
    ("58", "KSK: Khám sức khỏe cho đối tượng chính sách", ""),
    ("59", "KSK: Khám sức khỏe an toàn thực phẩm", ""),
    ("60", "KSK: Khám sức khỏe khi đi làm việc ở nước ngoài", ""),
    (
        "61",
        "KSK: Khám giám định y khoa, khám giám định pháp y, khám giám định pháp y tâm thần",
        "",
    ),
    ("62", "KSK: Khám để cấp giấy chứng thương", ""),
    (
        "63",
        "KSK: Khám sức khỏe cho người có công với cách mạng",
        "",
    ),
    (
        "64",
        "KSK: Khám sức khỏe định kỳ nhân viên hàng không",
        "Khám sức khỏe theo Thông tư số 18/2012/TTLT-BYT-BGTVT",
    ),
    (
        "65",
        "KSK: Khám sức khỏe người điều khiển phương tiện giao thông đường sắt",
        "Khám sức khỏe theo Thông tư số 42/2025/TT-BYT",
    ),
    (
        "66",
        "KSK: Khám sức khỏe định kỳ cho cán bộ",
        "Khám sức khỏe cán bộ theo Quyết định số 1266/QĐ-BYT",
    ),
    ("91", "KSK: Khám sức khỏe tiền hôn nhân", ""),
    ("92", "KSK: Khám sức khỏe người cao tuổi (trên 60 tuổi)", ""),
    ("93", "KSK: Khám sức khỏe định kỳ trẻ em (dưới 06 tuổi)", ""),
    ("94", "KSK: Khám sức khỏe bà mẹ", ""),
    (
        "95",
        "KSK: Khám sức khỏe định kỳ cho thuyền viên",
        "Khám sức khỏe theo thông tư số 22/2017/TT-BYT",
    ),
    (
        "96",
        "KSK: Khám sức khỏe định kỳ cho lái xe",
        "Khám sức khỏe theo Thông tư số 36/2024/TT-BYT",
    ),
    (
        "97",
        "KSK: Khám sức khỏe nghĩa vụ quân sự, nghĩa vụ công an",
        "Khám sức khỏe NVQS theo thông tư 106/2025/TT-BQP của Bộ Quốc phòng",
    ),
    (
        "98",
        "KSK: Khám sức khỏe học sinh, sinh viên",
        "Khám sức khỏe theo Thông tư số 13/2016/TTLT-BYT-BGDĐT",
    ),
    (
        "99",
        "KSK: Khám sức khỏe định kỳ miễn phí (người từ 18 tuổi trở lên)",
        "Khám sức khỏe theo thông tư số 32/2023/TT-BYT",
    ),
    (
        "100",
        "KSK: Khám sức khỏe để phân loại sức khỏe để đi học, đi làm việc",
        "",
    ),
    ("101", "KSK: Khám sàng lọc bệnh không lây nhiễm", ""),
    (
        "102",
        "KSK: Khám sức khỏe theo yêu cầu nghề nghiệp, công việc đặc thù",
        "",
    ),
    ("103", "KSK: Khám phát hiện bệnh nghề nghiệp", ""),
    ("104", "KSK: Khám sức khỏe theo yêu cầu", ""),
    ("105", "KSK: Hình thức khám sức khỏe khác", ""),
];

/// All 14 official occupations from `DM Nghề nghiệp` (rows 2-15): `(name, code)`.
pub const BUILTIN_JOBS: &[(&str, &str)] = &[
    ("04 - Công nhân", "04"),
    ("10 - Dịch vụ", "10"),
    ("08 - Hành chính, sự nghiệp", "08"),
    ("03 - Hưu trí và >60 tuổi", "03"),
    ("99 - Khác", "99"),
    ("06 - Lực lượng vũ trang", "06"),
    ("00 - Nghề nghiệp khác", "00"),
    ("12 - Ngoại kiều", "12"),
    ("05 - Nông dân", "05"),
    ("02 - Sinh viên, học sinh", "02"),
    (
        "01 - Trẻ <6 tuổi đi học và trẻ < 15 tuổi không đi học",
        "01",
    ),
    ("07 - Trí thức", "07"),
    ("11 - Việt kiều", "11"),
    ("09 - Y tế", "09"),
];

/// Return the built-in examination objects as [`SeedExamObject`] entries.
pub fn builtin_exam_objects() -> Vec<SeedExamObject> {
    BUILTIN_EXAM_OBJECTS
        .iter()
        .map(|&(code, description, note)| SeedExamObject {
            code: code.to_string(),
            description: description.to_string(),
            note: note.to_string(),
        })
        .collect()
}

/// Return the built-in occupations as [`SeedJob`] entries.
pub fn builtin_jobs() -> Vec<SeedJob> {
    BUILTIN_JOBS
        .iter()
        .map(|&(name, code)| SeedJob {
            name: name.to_string(),
            code: code.to_string(),
        })
        .collect()
}

/// Parse the embedded 2025 Vietnamese administrative units TSV into `(provinces, wards)`.
///
/// Preserves the province ordering of `DM Địa chỉ` (34 official provinces) and keeps each
/// province's wards strictly contiguous (3,321 wards total).
pub fn builtin_provinces_and_wards() -> (Vec<SeedProvince>, Vec<SeedWard>) {
    let mut provinces: Vec<SeedProvince> = Vec::new();
    let mut seen_provinces: HashSet<String> = HashSet::new();
    let mut wards: Vec<SeedWard> = Vec::new();

    for raw_line in VN_ADMIN_2025_TSV.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let mut cols = line.split('\t');
        let (Some(p_code), Some(p_name), Some(w_code), Some(w_name), None) = (
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
            cols.next(),
        ) else {
            continue;
        };

        if seen_provinces.insert(p_name.to_string()) {
            provinces.push(SeedProvince {
                name: p_name.to_string(),
                code: p_code.to_string(),
            });
        }
        wards.push(SeedWard {
            province_name: p_name.to_string(),
            ward_name: w_name.to_string(),
            province_code: p_code.to_string(),
            ward_code: w_code.to_string(),
        });
    }

    (provinces, wards)
}

/// Match a built-in exam object code by exact code, exact normalized description, or
/// normalized description with a leading `"KSK:"` prefix stripped.
pub fn lookup_builtin_exam_object_code(query: &str) -> Option<&'static str> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Some(&(code, _, _)) = BUILTIN_EXAM_OBJECTS
        .iter()
        .find(|&&(code, _, _)| code.eq_ignore_ascii_case(trimmed))
    {
        return Some(code);
    }

    let q_norm = normalize_vi(trimmed);
    if q_norm.is_empty() {
        return None;
    }
    let q_stripped = q_norm.strip_prefix("ksk ").unwrap_or(&q_norm);
    if q_stripped.is_empty() {
        return None;
    }

    for &(code, desc, _) in BUILTIN_EXAM_OBJECTS {
        let d_norm = normalize_vi(desc);
        let d_stripped = d_norm.strip_prefix("ksk ").unwrap_or(&d_norm);
        if q_norm == d_norm || q_stripped == d_stripped {
            return Some(code);
        }
    }

    None
}

/// Split `"04 - Công nhân"` into `(Some("04"), "Công nhân")`; if no `" - "` separator is
/// present, returns `(None, query.trim())`.
pub fn split_job_code_and_name(query: &str) -> (Option<&str>, &str) {
    let trimmed = query.trim();
    if let Some((code, name)) = trimmed.split_once(" - ") {
        let code = code.trim();
        let name = name.trim();
        if !code.is_empty() && !name.is_empty() {
            return (Some(code), name);
        }
    }
    (None, trimmed)
}

/// Fetch a single live catalog from the HSSK API and serialize its extracted item objects
/// as a canonical JSON array string.
///
/// Returns `Ok(None)` for `wards_new` (never issues 34 per-province ward requests during
/// template generation, preserving the rate-limit invariant).
pub async fn fetch_live_catalog_json(
    transport: DynTransport<'_>,
    catalog_key: &str,
) -> Result<Option<String>, HsskError> {
    let paged_query = [("page", "1".to_string()), ("size", "500".to_string())];
    let (path, query): (&str, &[(&str, String)]) = match catalog_key {
        CATALOG_KEY_EXAM_OBJECTS => (EXAM_OBJECT_PATH, &[]),
        CATALOG_KEY_EXAM_TYPES => (TYPE_EXAM_PATH, &[]),
        CATALOG_KEY_PROVINCES_NEW => (PROVINCES_NEW_PATH, &paged_query),
        CATALOG_KEY_JOBS => (JOBS_PATH, &paged_query),
        CATALOG_KEY_WARDS_NEW => return Ok(None),
        _ => return Ok(None),
    };

    let resp = transport.get_json(path, query).await?;
    let items: Vec<Value> = find_patient_list(&resp, None)
        .into_iter()
        .map(Value::Object)
        .collect();
    let json = serde_json::to_string(&items)?;
    Ok(Some(json))
}

fn clean_catalog_text(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn value_as_clean_string(val: &Value) -> Option<String> {
    match val {
        Value::Null => None,
        Value::String(s) => {
            let cleaned = clean_catalog_text(s);
            (!cleaned.is_empty()).then_some(cleaned)
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn first_str(map: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|k| map.get(*k).and_then(value_as_clean_string))
}

fn value_as_i64(val: &Value) -> Option<i64> {
    match val {
        Value::Number(n) => n.as_i64().or_else(|| n.as_u64().map(|u| u as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn is_deleted(map: &Map<String, Value>) -> bool {
    map.get("isDelete").and_then(Value::as_bool) == Some(true)
}

fn is_test_entry(text: &str) -> bool {
    text.to_ascii_lowercase().contains("test")
}

fn parse_catalog_items(raw_json: &str) -> Vec<Map<String, Value>> {
    let Ok(parsed) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    find_patient_list(&parsed, None)
}

/// Parse raw `cats-type-examination/get-all` JSON into deduplicated [`ExamTypeOption`] items,
/// skipping `isDelete == true` records.
pub fn parse_exam_types_json(raw_json: &str) -> Vec<ExamTypeOption> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for m in parse_catalog_items(raw_json) {
        if is_deleted(&m) {
            continue;
        }
        let Some(id) = ["typeOfExaminationId", "id", "typeId"]
            .iter()
            .find_map(|k| m.get(*k).and_then(value_as_i64))
        else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let group_type = m.get("groupType").and_then(value_as_i64);
        let code = first_str(&m, &["code", "codeVi"]);
        let name = first_str(&m, &["nameVi", "name", "typeName"]).unwrap_or_default();
        out.push(ExamTypeOption {
            id,
            group_type,
            code,
            name,
        });
    }
    out
}

/// Filter examination types strictly to `groupType == 3`, falling back to built-in seed if empty.
pub fn filter_exam_types_group3(items: &[ExamTypeOption]) -> Vec<ExamTypeOption> {
    let g3: Vec<ExamTypeOption> = items
        .iter()
        .filter(|t| t.group_type == Some(3))
        .cloned()
        .collect();
    if g3.is_empty() {
        builtin_exam_types()
    } else {
        g3
    }
}

fn parse_exam_objects(raw_cached: &HashMap<String, String>) -> Vec<ExamObjectCatalogRow> {
    let mut rows = Vec::new();
    let mut seen_codes = HashSet::new();

    if let Some(raw) = raw_cached.get(CATALOG_KEY_EXAM_OBJECTS) {
        for m in parse_catalog_items(raw) {
            if is_deleted(&m) {
                continue;
            }
            let Some(code) = first_str(
                &m,
                &["codeVi", "code", "ma", "objectCode", "objectId", "id"],
            ) else {
                continue;
            };
            let Some(raw_desc) = first_str(
                &m,
                &[
                    "nameVi",
                    "description",
                    "name",
                    "objectName",
                    "ten",
                    "dienGiai",
                ],
            ) else {
                continue;
            };
            if is_test_entry(&code) || is_test_entry(&raw_desc) {
                continue;
            }

            let description = raw_desc;
            let note = first_str(&m, &["note", "ghiChu", "descriptionNote"]).unwrap_or_else(|| {
                BUILTIN_EXAM_OBJECTS
                    .iter()
                    .find(|&&(b_code, _, _)| b_code == code)
                    .map(|&(_, _, b_note)| b_note.to_string())
                    .unwrap_or_default()
            });

            if seen_codes.insert(code.clone()) {
                rows.push(ExamObjectCatalogRow {
                    code,
                    description,
                    note,
                });
            }
        }
    }

    if rows.is_empty() {
        return BUILTIN_EXAM_OBJECTS
            .iter()
            .map(|&(code, description, note)| ExamObjectCatalogRow {
                code: code.to_string(),
                description: description.to_string(),
                note: note.to_string(),
            })
            .collect();
    }

    rows
}

fn parse_provinces(
    raw_cached: &HashMap<String, String>,
    builtin_provinces: &[SeedProvince],
) -> Vec<ProvinceCatalogRow> {
    let mut rows = Vec::new();
    let mut seen_names = HashSet::new();

    if let Some(raw) = raw_cached.get(CATALOG_KEY_PROVINCES_NEW) {
        for m in parse_catalog_items(raw) {
            if is_deleted(&m) {
                continue;
            }
            let Some(name) = first_str(&m, &["nameVi", "provinceName", "name", "ten"]) else {
                continue;
            };
            let Some(code) = first_str(
                &m,
                &[
                    "code",
                    "provinceCode",
                    "codeVi",
                    "ma",
                    "provinceId",
                    "newProvinceId",
                    "id",
                ],
            ) else {
                continue;
            };
            if is_test_entry(&name) || is_test_entry(&code) {
                continue;
            }
            if seen_names.insert(name.clone()) {
                rows.push(ProvinceCatalogRow { name, code });
            }
        }
    }

    if rows.is_empty() {
        return builtin_provinces
            .iter()
            .map(|p| ProvinceCatalogRow {
                name: p.name.clone(),
                code: p.code.clone(),
            })
            .collect();
    }

    rows
}

fn parse_wards(
    raw_cached: &HashMap<String, String>,
    provinces: &[ProvinceCatalogRow],
    builtin_wards: &[SeedWard],
) -> Vec<WardCatalogRow> {
    let code_to_name: HashMap<&str, &str> = provinces
        .iter()
        .map(|p| (p.code.as_str(), p.name.as_str()))
        .collect();

    if let Some(raw) = raw_cached.get(CATALOG_KEY_WARDS_NEW) {
        let name_to_code: HashMap<&str, &str> = provinces
            .iter()
            .map(|p| (p.name.as_str(), p.code.as_str()))
            .collect();

        let mut grouped: IndexMap<String, Vec<WardCatalogRow>> = IndexMap::new();
        for p in provinces {
            grouped.insert(p.name.clone(), Vec::new());
        }

        for m in parse_catalog_items(raw) {
            if is_deleted(&m) {
                continue;
            }
            let Some(ward_name) = first_str(
                &m,
                &["wardName", "ward_name", "nameVi", "name", "tenXa", "ten"],
            ) else {
                continue;
            };
            let ward_code = first_str(
                &m,
                &[
                    "wardCode",
                    "ward_code",
                    "code",
                    "codeVi",
                    "maXa",
                    "ma",
                    "wardId",
                    "newWardId",
                    "id",
                ],
            )
            .unwrap_or_default();

            let mut province_code = first_str(
                &m,
                &[
                    "provinceCode",
                    "province_code",
                    "maTinh",
                    "provinceId",
                    "newProvinceId",
                ],
            )
            .unwrap_or_default();
            let mut province_name = first_str(
                &m,
                &["provinceName", "province_name", "tenTinh", "province"],
            )
            .unwrap_or_default();

            if province_name.is_empty()
                && !province_code.is_empty()
                && let Some(&resolved_name) = code_to_name.get(province_code.as_str())
            {
                province_name = resolved_name.to_string();
            }
            if province_code.is_empty()
                && !province_name.is_empty()
                && let Some(&resolved_code) = name_to_code.get(province_name.as_str())
            {
                province_code = resolved_code.to_string();
            }

            if province_name.is_empty()
                || is_test_entry(&province_name)
                || is_test_entry(&ward_name)
                || is_test_entry(&province_code)
                || is_test_entry(&ward_code)
            {
                continue;
            }

            grouped
                .entry(province_name.clone())
                .or_default()
                .push(WardCatalogRow {
                    province_name,
                    ward_name,
                    province_code,
                    ward_code,
                });
        }

        let mut rows = Vec::new();
        for mut list in grouped.into_values() {
            if list.is_empty() {
                continue;
            }
            list.sort_by(|a, b| {
                a.ward_code
                    .cmp(&b.ward_code)
                    .then_with(|| a.ward_name.cmp(&b.ward_name))
            });
            rows.extend(list);
        }

        if !rows.is_empty() {
            return rows;
        }
    }

    let mut grouped: IndexMap<&str, Vec<WardCatalogRow>> = IndexMap::new();
    for p in provinces {
        grouped.entry(p.code.as_str()).or_default();
    }
    for w in builtin_wards {
        let province_name = code_to_name
            .get(w.province_code.as_str())
            .copied()
            .unwrap_or(w.province_name.as_str())
            .to_string();
        grouped
            .entry(w.province_code.as_str())
            .or_default()
            .push(WardCatalogRow {
                province_name,
                ward_name: w.ward_name.clone(),
                province_code: w.province_code.clone(),
                ward_code: w.ward_code.clone(),
            });
    }
    grouped.into_values().flatten().collect()
}

fn parse_jobs(raw_cached: &HashMap<String, String>) -> Vec<JobCatalogRow> {
    let mut rows = Vec::new();
    let mut seen_names = HashSet::new();

    if let Some(raw) = raw_cached.get(CATALOG_KEY_JOBS) {
        for m in parse_catalog_items(raw) {
            if is_deleted(&m) {
                continue;
            }
            let Some(raw_name) = first_str(&m, &["nameVi", "jobName", "name", "ten"]) else {
                continue;
            };
            if is_test_entry(&raw_name) {
                continue;
            }

            let explicit_code = first_str(&m, &["code", "jobCode", "codeVi", "ma"]);
            let fallback_id = first_str(&m, &["jobId", "id"]);

            let (name, code) = match split_job_code_and_name(&raw_name) {
                (Some(parsed_code), _) => {
                    let code = explicit_code.unwrap_or_else(|| parsed_code.to_string());
                    (raw_name, code)
                }
                (None, _) => {
                    if let Some(c) = explicit_code {
                        if is_test_entry(&c) {
                            continue;
                        }
                        (format!("{c} - {raw_name}"), c)
                    } else {
                        (raw_name, fallback_id.unwrap_or_default())
                    }
                }
            };

            if is_test_entry(&code) {
                continue;
            }

            if seen_names.insert(name.clone()) {
                rows.push(JobCatalogRow { name, code });
            }
        }
    }

    if rows.is_empty() {
        return BUILTIN_JOBS
            .iter()
            .map(|&(name, code)| JobCatalogRow {
                name: name.to_string(),
                code: code.to_string(),
            })
            .collect();
    }

    rows
}

/// Build [`TemplateCatalogData`] from cached/live JSON catalogs, falling back cleanly
/// to the built-in 2025 seeds whenever any catalog is missing or empty.
pub fn build_template_catalogs(
    raw_cached: &HashMap<String, String>,
    synced_at_display: Option<String>,
) -> TemplateCatalogData {
    let (builtin_provinces, builtin_wards) = builtin_provinces_and_wards();

    let exam_objects = parse_exam_objects(raw_cached);
    let provinces = parse_provinces(raw_cached, &builtin_provinces);
    let wards = parse_wards(raw_cached, &provinces, &builtin_wards);
    let jobs = parse_jobs(raw_cached);

    TemplateCatalogData {
        exam_objects,
        provinces,
        wards,
        jobs,
        synced_at_display,
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    use serde_json::json;

    use hssk_platform::api::transport::ApiTransport;

    use super::*;

    fn block_on_ready<F: Future>(fut: F) -> F::Output {
        fn noop(_: *const ()) {}
        fn clone_waker(ptr: *const ()) -> RawWaker {
            RawWaker::new(ptr, &VTABLE)
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone_waker, noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut pinned = Box::pin(fut);
        match Pin::as_mut(&mut pinned).poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("unexpected Poll::Pending in synchronous mock test"),
        }
    }

    struct StubTransport {
        responses: HashMap<String, Value>,
        calls: Vec<String>,
    }

    #[async_trait::async_trait]
    impl ApiTransport for StubTransport {
        async fn get_json(
            &mut self,
            path: &str,
            _query: &[(&str, String)],
        ) -> Result<Value, HsskError> {
            self.calls.push(path.to_string());
            Ok(self
                .responses
                .get(path)
                .cloned()
                .unwrap_or_else(|| json!({ "data": [] })))
        }

        async fn post_json(&mut self, _path: &str, _body: &Value) -> Result<Value, HsskError> {
            unreachable!()
        }

        async fn put_json(&mut self, _path: &str, _body: &Value) -> Result<Value, HsskError> {
            unreachable!()
        }

        async fn delete_json(&mut self, _path: &str) -> Result<Value, HsskError> {
            unreachable!()
        }

        fn is_cancelled(&self) -> bool {
            false
        }
    }

    #[test]
    fn builtin_seeds_have_exact_counts_and_no_test_entries() {
        assert_eq!(BUILTIN_EXAM_OBJECTS.len(), 24);
        assert_eq!(BUILTIN_JOBS.len(), 14);

        let (provinces, wards) = builtin_provinces_and_wards();
        assert_eq!(provinces.len(), 34);
        assert_eq!(wards.len(), 3321);

        // Verify wards are strictly contiguous per province_name for Excel OFFSET/MATCH/COUNTIF.
        let mut blocks: Vec<&str> = Vec::new();
        for w in &wards {
            assert!(!w.province_code.is_empty());
            assert!(!w.province_name.is_empty());
            assert!(!w.ward_code.is_empty());
            assert!(!w.ward_name.is_empty());
            assert!(!is_test_entry(&w.province_name));
            assert!(!is_test_entry(&w.ward_name));
            if blocks.last().copied() != Some(w.province_name.as_str()) {
                blocks.push(w.province_name.as_str());
            }
        }
        assert_eq!(blocks.len(), 34);
    }

    #[test]
    fn lookup_and_split_helpers_work() {
        assert_eq!(lookup_builtin_exam_object_code("58"), Some("58"));
        assert_eq!(
            lookup_builtin_exam_object_code("KSK: Khám sức khỏe học sinh, sinh viên"),
            Some("98")
        );
        assert_eq!(
            lookup_builtin_exam_object_code("Khám sức khỏe khi đi làm việc ở nước ngoài"),
            Some("60")
        );
        assert_eq!(lookup_builtin_exam_object_code("unknown"), None);

        assert_eq!(
            split_job_code_and_name("04 - Công nhân"),
            (Some("04"), "Công nhân")
        );
        assert_eq!(split_job_code_and_name("  Công nhân "), (None, "Công nhân"));
    }

    #[test]
    fn fetch_live_catalog_skips_wards_and_normalizes_array() {
        let mut transport = StubTransport {
            responses: HashMap::from([(
                EXAM_OBJECT_PATH.to_string(),
                json!({ "data": [{ "codeVi": "58", "nameVi": "Khám chính sách" }] }),
            )]),
            calls: Vec::new(),
        };

        let wards = block_on_ready(fetch_live_catalog_json(
            &mut transport,
            CATALOG_KEY_WARDS_NEW,
        ))
        .unwrap();
        assert_eq!(wards, None);
        assert!(transport.calls.is_empty());

        let objs = block_on_ready(fetch_live_catalog_json(
            &mut transport,
            CATALOG_KEY_EXAM_OBJECTS,
        ))
        .unwrap()
        .unwrap();
        assert_eq!(objs, "[{\"codeVi\":\"58\",\"nameVi\":\"Khám chính sách\"}]");
    }

    #[test]
    fn build_template_catalogs_filters_test_formats_and_falls_back() {
        let cached = HashMap::from([
            (
                CATALOG_KEY_EXAM_OBJECTS.to_string(),
                json!({
                    "items": [
                        {
                            "codeVi": "10",
                            "nameVi": "KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT"
                        },
                        { "codeVi": "58", "nameVi": "Khám đối tượng chính sách" },
                        { "codeVi": "59", "nameVi": "KSK: Khám sức khỏe an toàn thực phẩm" },
                        { "codeVi": "999", "nameVi": "Test object" }
                    ]
                })
                .to_string(),
            ),
            (
                CATALOG_KEY_JOBS.to_string(),
                json!([
                    { "code": "04", "nameVi": "Công nhân" },
                    { "code": "05", "nameVi": "05 - Nông dân" }
                ])
                .to_string(),
            ),
            (CATALOG_KEY_PROVINCES_NEW.to_string(), "[]".to_string()),
        ]);

        let data = build_template_catalogs(&cached, Some("2026-12-03 12:00".to_string()));
        assert_eq!(data.exam_objects.len(), 3);
        assert_eq!(
            data.exam_objects[0].description,
            "KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT"
        );
        assert_eq!(
            data.exam_objects[1].description,
            "Khám đối tượng chính sách"
        );
        assert_eq!(
            data.exam_objects[2].description,
            "KSK: Khám sức khỏe an toàn thực phẩm"
        );
        assert_eq!(data.jobs.len(), 2);
        assert_eq!(data.jobs[0].name, "04 - Công nhân");
        assert_eq!(data.jobs[1].name, "05 - Nông dân");
        assert_eq!(data.provinces.len(), 34);
        assert_eq!(data.wards.len(), 3321);
        assert_eq!(data.synced_at_display.as_deref(), Some("2026-12-03 12:00"));
    }

    #[test]
    fn builtin_exam_objects_and_jobs_have_clean_whitespace() {
        for &(code, desc, note) in BUILTIN_EXAM_OBJECTS {
            assert_eq!(code, clean_catalog_text(code), "dirty exam code: {code:?}");
            assert_eq!(desc, clean_catalog_text(desc), "dirty exam desc: {desc:?}");
            assert_eq!(note, clean_catalog_text(note), "dirty exam note: {note:?}");
        }
        for &(name, code) in BUILTIN_JOBS {
            assert_eq!(name, clean_catalog_text(name), "dirty job name: {name:?}");
            assert_eq!(code, clean_catalog_text(code), "dirty job code: {code:?}");
        }
    }

    #[test]
    fn build_template_catalogs_collapses_tabs_newlines_nbsp_and_spaces() {
        let cached = HashMap::from([
            (
                CATALOG_KEY_EXAM_OBJECTS.to_string(),
                json!({
                    "items": [
                        {
                            "codeVi": " \t60\u{00A0} ",
                            "nameVi": "  KSK:\t\tKhám\r\nsức khỏe\u{00A0}\u{00A0}nước   ngoài  ",
                            "note": "\tGhi\u{00A0}chú\r\n  nhiều   khoảng trắng\t"
                        }
                    ]
                })
                .to_string(),
            ),
            (
                CATALOG_KEY_PROVINCES_NEW.to_string(),
                json!([
                    {
                        "code": "\u{00A0}01\r\n",
                        "nameVi": "\tThành\t\tphố\u{00A0}Hà\r\n   Nội  "
                    }
                ])
                .to_string(),
            ),
            (
                CATALOG_KEY_WARDS_NEW.to_string(),
                json!([
                    {
                        "provinceCode": "01",
                        "wardCode": " \t00001\u{00A0}",
                        "wardName": "  Phường\t\tPhúc\r\nXá\u{00A0}\u{00A0}Mới   "
                    }
                ])
                .to_string(),
            ),
            (
                CATALOG_KEY_JOBS.to_string(),
                json!([
                    {
                        "code": " 04\t",
                        "nameVi": "\tCông\t\tnhân\r\nkỹ\u{00A0}\u{00A0}thuật   "
                    }
                ])
                .to_string(),
            ),
        ]);

        let data = build_template_catalogs(&cached, None);

        assert_eq!(data.exam_objects.len(), 1);
        assert_eq!(data.exam_objects[0].code, "60");
        assert_eq!(
            data.exam_objects[0].description,
            "KSK: Khám sức khỏe nước ngoài"
        );
        assert_eq!(data.exam_objects[0].note, "Ghi chú nhiều khoảng trắng");

        assert_eq!(data.provinces.len(), 1);
        assert_eq!(data.provinces[0].code, "01");
        assert_eq!(data.provinces[0].name, "Thành phố Hà Nội");

        assert_eq!(data.wards.len(), 1);
        assert_eq!(data.wards[0].province_code, "01");
        assert_eq!(data.wards[0].province_name, "Thành phố Hà Nội");
        assert_eq!(data.wards[0].ward_code, "00001");
        assert_eq!(data.wards[0].ward_name, "Phường Phúc Xá Mới");

        assert_eq!(data.jobs.len(), 1);
        assert_eq!(data.jobs[0].code, "04");
        assert_eq!(data.jobs[0].name, "04 - Công nhân kỹ thuật");
    }

    #[test]
    fn exam_types_builtin_parse_and_filter_group3_work() {
        let builtin = builtin_exam_types();
        assert_eq!(builtin.len(), 3);
        assert_eq!(builtin[0].id, 100);
        assert_eq!(builtin[0].group_type, Some(3));
        assert_eq!(builtin[0].name, "Khám sức khỏe");
        assert_eq!(builtin[1].id, 15);
        assert_eq!(builtin[2].id, 16);

        let raw = json!({
            "data": [
                { "typeOfExaminationId": 100, "groupType": 3, "code": "KSK", "nameVi": "Khám sức khỏe" },
                { "id": 100, "groupType": 3, "nameVi": "Duplicate ID" },
                { "id": 15, "groupType": 3, "codeVi": "KSKDK", "name": "Khám sức khỏe định kỳ" },
                { "typeId": "16", "groupType": "3", "typeName": "Khám sàng lọc" },
                { "id": 200, "groupType": 1, "nameVi": "Khám ngoại trú" },
                { "id": 300, "groupType": 3, "nameVi": "Đã xoá", "isDelete": true },
                { "groupType": 3, "nameVi": "Missing ID" }
            ]
        })
        .to_string();

        let parsed = parse_exam_types_json(&raw);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].id, 100);
        assert_eq!(parsed[0].code.as_deref(), Some("KSK"));
        assert_eq!(parsed[0].name, "Khám sức khỏe");
        assert_eq!(parsed[1].id, 15);
        assert_eq!(parsed[1].code.as_deref(), Some("KSKDK"));
        assert_eq!(parsed[2].id, 16);
        assert_eq!(parsed[2].group_type, Some(3));
        assert_eq!(parsed[3].id, 200);
        assert_eq!(parsed[3].group_type, Some(1));

        let g3 = filter_exam_types_group3(&parsed);
        assert_eq!(g3.len(), 3);
        assert!(g3.iter().all(|item| item.group_type == Some(3)));
        assert_eq!(
            g3.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![100, 15, 16]
        );

        let non_g3 = vec![ExamTypeOption {
            id: 99,
            group_type: Some(2),
            code: None,
            name: "Other".to_string(),
        }];
        assert_eq!(filter_exam_types_group3(&non_g3), builtin);
        assert_eq!(filter_exam_types_group3(&[]), builtin);
    }

    #[test]
    fn parse_wards_fallback_remaps_live_province_names_and_groups_contiguously_in_province_order() {
        let provinces = vec![
            ProvinceCatalogRow {
                name: "TP Hà Nội (Live)".to_string(),
                code: "01".to_string(),
            },
            ProvinceCatalogRow {
                name: "Tỉnh Bắc Ninh (Live)".to_string(),
                code: "24".to_string(),
            },
        ];
        // Intentionally interleaved and using different seed province names
        let builtin_wards = vec![
            SeedWard {
                province_name: "Thành phố Bắc Ninh".to_string(),
                ward_name: "Xã Liên Bão".to_string(),
                province_code: "24".to_string(),
                ward_code: "08001".to_string(),
            },
            SeedWard {
                province_name: "Thành phố Hà Nội".to_string(),
                ward_name: "Phường Hoàn Kiếm".to_string(),
                province_code: "01".to_string(),
                ward_code: "00001".to_string(),
            },
            SeedWard {
                province_name: "Tỉnh Khác".to_string(),
                ward_name: "Xã Ngoài Live".to_string(),
                province_code: "99".to_string(),
                ward_code: "99001".to_string(),
            },
            SeedWard {
                province_name: "Thành phố Bắc Ninh".to_string(),
                ward_name: "Phường Bắc Giang".to_string(),
                province_code: "24".to_string(),
                ward_code: "07210".to_string(),
            },
            SeedWard {
                province_name: "Thành phố Hà Nội".to_string(),
                ward_name: "Phường Ba Đình".to_string(),
                province_code: "01".to_string(),
                ward_code: "00004".to_string(),
            },
        ];

        let wards = parse_wards(&HashMap::new(), &provinces, &builtin_wards);
        let summary: Vec<(&str, &str, &str)> = wards
            .iter()
            .map(|w| {
                (
                    w.province_code.as_str(),
                    w.province_name.as_str(),
                    w.ward_name.as_str(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("01", "TP Hà Nội (Live)", "Phường Hoàn Kiếm"),
                ("01", "TP Hà Nội (Live)", "Phường Ba Đình"),
                ("24", "Tỉnh Bắc Ninh (Live)", "Xã Liên Bão"),
                ("24", "Tỉnh Bắc Ninh (Live)", "Phường Bắc Giang"),
                ("99", "Tỉnh Khác", "Xã Ngoài Live"),
            ]
        );
    }
}
