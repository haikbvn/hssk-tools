//! Assemble the exact 9-key `health-checkup` DTO JSON payload (`Qa.setBodyRequest()`).

use serde_json::{Map, Number, Value, json};

use hssk_platform::api::transport::DynTransport;
use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_schema::excel::coerce::RowResult;
use hssk_schema::mapping::MappingConfig;
use hssk_schema::schema::payload_invalid_error;

use crate::health_checkup::api::{CatalogCache, HealthcheckDetailItem, ResolvedPatient};
use crate::health_checkup::schema;
use crate::medical_history::builder::ensure_facility_resolved;

#[derive(Clone, Copy)]
struct BodyPartSpec {
    body_part_name: &'static str,
    index_name: &'static str,
    desc_target: &'static str,
    doctor_target: &'static str,
    default_normal: bool,
    is_internal_medicine: bool,
}

const BODY_PART_SPECS: [BodyPartSpec; 17] = [
    BodyPartSpec {
        body_part_name: "khamcoQuan.tuanHoan",
        index_name: "Tuần hoàn",
        desc_target: "heartDesc",
        doctor_target: "heartDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.hoHap",
        index_name: "Hô hấp",
        desc_target: "respiratoryDesc",
        doctor_target: "respiratoryDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.tieuHoa",
        index_name: "Tiêu hóa",
        desc_target: "digestDesc",
        doctor_target: "digestDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.tietNieu",
        index_name: "Thận - Tiết niệu - Sinh dục",
        desc_target: "urologyDesc",
        doctor_target: "urologyDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.coXuongKhop",
        index_name: "Cơ xương khớp",
        desc_target: "osteoarthritisDesc",
        doctor_target: "osteoarthritisDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.thanKinh",
        index_name: "Thần kinh",
        desc_target: "nerveDesc",
        doctor_target: "nerveDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.tamThan",
        index_name: "Tâm thần",
        desc_target: "mentalDesc",
        doctor_target: "mentalDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.noiTiet",
        index_name: "Nội tiết - Chuyển hóa - Miễn dịch",
        desc_target: "endocrineDesc",
        doctor_target: "endocrineDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.mau",
        index_name: "Máu",
        desc_target: "bloodDesc",
        doctor_target: "bloodDoctor",
        default_normal: true,
        is_internal_medicine: true,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.ngoaiKhoa",
        index_name: "Ngoại khoa",
        desc_target: "surgeryDesc",
        doctor_target: "surgeryDoctor",
        default_normal: true,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.sanPhuKhoa",
        index_name: "Sản phụ khoa",
        desc_target: "maternityDesc",
        doctor_target: "maternityDoctor",
        default_normal: true,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.Mat",
        index_name: "Mắt",
        desc_target: "eyeDesc",
        doctor_target: "eyeDoctor",
        default_normal: true,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.taiMuiHong",
        index_name: "Tai mũi họng",
        desc_target: "earNoseThroatDesc",
        doctor_target: "earNoseThroatDoctor",
        default_normal: true,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.rangHamMat",
        index_name: "Răng hàm mặt",
        desc_target: "toothDesc",
        doctor_target: "toothDoctor",
        default_normal: true,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.hamTren",
        index_name: "Hàm trên",
        desc_target: "upperJawDesc",
        doctor_target: "toothDoctor",
        default_normal: false,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.hamDuoi",
        index_name: "Hàm dưới",
        desc_target: "lowerJawDesc",
        doctor_target: "toothDoctor",
        default_normal: false,
        is_internal_medicine: false,
    },
    BodyPartSpec {
        body_part_name: "khamcoQuan.daLieu",
        index_name: "Da liễu",
        desc_target: "dermatologyDesc",
        doctor_target: "dermatologyDoctor",
        default_normal: true,
        is_internal_medicine: false,
    },
];

const ORGAN_TYPE_KEYS: [&str; 15] = [
    "heartType",
    "respiratoryType",
    "digestType",
    "urologyType",
    "osteoarthritisType",
    "nerveType",
    "mentalType",
    "endocrineType",
    "bloodType",
    "surgeryType",
    "maternityType",
    "eyeType",
    "earNoseThroatType",
    "toothType",
    "dermatologyType",
];

const LEGACY_ADDRESS_KEYS: [&str; 6] = [
    "currentProvinceId",
    "currentDistrictId",
    "currentWardId",
    "residentProvinceId",
    "residentDistrictId",
    "residentWardId",
];

fn is_blank_json(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn effective_val(row: &RowResult, mapping: &MappingConfig, target: &str) -> Option<Value> {
    if let Some(v) = row.values.get(target)
        && !is_blank_json(v)
    {
        return Some(v.clone());
    }
    if let Some(v) = mapping.defaults.medical_record_info.get(target)
        && !is_blank_json(v)
    {
        return Some(v.clone());
    }
    if let Some(v) = mapping.defaults.medical_patient_detail_info.get(target)
        && !is_blank_json(v)
    {
        return Some(v.clone());
    }
    None
}

fn effective_str(row: &RowResult, mapping: &MappingConfig, target: &str) -> Option<String> {
    effective_val(row, mapping, target).and_then(|v| match v {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn effective_json_or_null(row: &RowResult, mapping: &MappingConfig, target: &str) -> Value {
    effective_val(row, mapping, target).unwrap_or(Value::Null)
}

fn value_as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|f| f.is_finite()),
        Value::String(s) => s.trim().replace(',', ".").parse::<f64>().ok(),
        _ => None,
    }
}

fn f64_to_json(n: f64) -> Value {
    if n.fract() == 0.0 && n >= (i64::MIN as f64) && n <= (i64::MAX as f64) {
        Value::Number((n as i64).into())
    } else {
        Number::from_f64(n)
            .map(Value::Number)
            .unwrap_or(Value::Null)
    }
}

/// Parse classification grade (`1..=5`, `"I".."V"`, `"Loại 1".."Loại 5"`, `"Loại I".."Loại V"`).
pub fn parse_grade(val: Option<&Value>, field_path: &str) -> Result<Value, HsskError> {
    let Some(v) = val else {
        return Ok(Value::Null);
    };
    match v {
        Value::Null => Ok(Value::Null),
        Value::Number(n) => {
            if let Some(i) = n.as_i64()
                && (1..=5).contains(&i)
            {
                return Ok(Value::Number(i.into()));
            }
            if let Some(f) = n.as_f64()
                && f.fract() == 0.0
                && (1.0..=5.0).contains(&f)
            {
                return Ok(Value::Number((f as i64).into()));
            }
            Err(payload_invalid_error(format!(
                "{field_path}: invalid grade (expected 1..5)"
            )))
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Value::Null);
            }
            let lower = trimmed.to_lowercase();
            let stripped = lower
                .strip_prefix("loại")
                .or_else(|| lower.strip_prefix("loai"))
                .unwrap_or(&lower)
                .trim();
            let grade = match stripped {
                "1" | "i" => 1,
                "2" | "ii" => 2,
                "3" | "iii" => 3,
                "4" | "iv" => 4,
                "5" | "v" => 5,
                _ => {
                    return Err(payload_invalid_error(format!(
                        "{field_path}: invalid grade (expected 1..5 or I..V)"
                    )));
                }
            };
            Ok(Value::Number(grade.into()))
        }
        _ => Err(payload_invalid_error(format!(
            "{field_path}: invalid grade type"
        ))),
    }
}

/// Parse ABO blood group (`"A"/"1" -> "1"`, `"B"/"2" -> "2"`, `"O"/"3" -> "3"`, `"AB"/"4" -> "4"`).
pub fn parse_blood_abo(val: Option<&Value>) -> Result<Value, HsskError> {
    let Some(v) = val else {
        return Ok(Value::Null);
    };
    match v {
        Value::Null => Ok(Value::Null),
        Value::Number(n) => match n.as_i64() {
            Some(1..=4) => Ok(Value::String(n.to_string())),
            _ => Err(payload_invalid_error(
                "medicalRecords.bloodAbo: invalid ABO blood group",
            )),
        },
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Value::Null);
            }
            let code = match trimmed.to_ascii_uppercase().as_str() {
                "A" | "1" => "1",
                "B" | "2" => "2",
                "O" | "3" => "3",
                "AB" | "4" => "4",
                _ => {
                    return Err(payload_invalid_error(
                        "medicalRecords.bloodAbo: invalid ABO blood group",
                    ));
                }
            };
            Ok(Value::String(code.to_string()))
        }
        _ => Err(payload_invalid_error(
            "medicalRecords.bloodAbo: invalid ABO blood group",
        )),
    }
}

/// Parse Rh blood group (`"Rh+"/"+"/"Dương"/"1" -> 1`, `"Rh-"/"-"/"Âm"/"2" -> 2`).
pub fn parse_blood_rh(val: Option<&Value>) -> Result<Value, HsskError> {
    let Some(v) = val else {
        return Ok(Value::Null);
    };
    match v {
        Value::Null => Ok(Value::Null),
        Value::Number(n) => match n.as_i64() {
            Some(1) => Ok(Value::Number(1.into())),
            Some(2) => Ok(Value::Number(2.into())),
            _ => Err(payload_invalid_error(
                "medicalRecords.bloodRh: invalid Rh factor",
            )),
        },
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Value::Null);
            }
            let code = match trimmed.to_lowercase().as_str() {
                "rh+" | "+" | "dương" | "duong" | "rh dương" | "rh duong" | "1" => 1,
                "rh-" | "-" | "âm" | "am" | "rh âm" | "rh am" | "2" => 2,
                _ => {
                    return Err(payload_invalid_error(
                        "medicalRecords.bloodRh: invalid Rh factor",
                    ));
                }
            };
            Ok(Value::Number(code.into()))
        }
        _ => Err(payload_invalid_error(
            "medicalRecords.bloodRh: invalid Rh factor",
        )),
    }
}

/// Parse gender (`"1"/"Nam"/"male" -> "male"`, `"2"/"Nữ"/"female" -> "female"`).
pub fn parse_gender_id(val: Option<&Value>) -> Result<Value, HsskError> {
    let Some(v) = val else {
        return Ok(Value::Null);
    };
    match v {
        Value::Null => Ok(Value::Null),
        Value::Number(n) => match n.as_i64() {
            Some(1) => Ok(Value::String("male".to_string())),
            Some(2) => Ok(Value::String("female".to_string())),
            _ => Err(payload_invalid_error(
                "patientInfo.genderId: invalid gender code",
            )),
        },
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Value::Null);
            }
            let norm = match trimmed.to_lowercase().as_str() {
                "1" | "nam" | "male" | "m" => "male",
                "2" | "nữ" | "nu" | "female" | "f" => "female",
                _ => {
                    return Err(payload_invalid_error(
                        "patientInfo.genderId: invalid gender value",
                    ));
                }
            };
            Ok(Value::String(norm.to_string()))
        }
        _ => Err(payload_invalid_error(
            "patientInfo.genderId: invalid gender type",
        )),
    }
}

fn is_leap_year(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

struct ParsedDateTime {
    year: u32,
    month: u32,
    day: u32,
    time: Option<(u32, u32, u32)>,
}

fn parse_ymd_hms(raw: &str) -> Option<ParsedDateTime> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (date_part, time_part) = if let Some((d, t)) = trimmed.split_once([' ', 'T']) {
        (d, Some(t.trim_end_matches('Z')))
    } else {
        (trimmed, None)
    };

    let (day, month, year) = if date_part.contains('/') {
        let mut p = date_part.split('/');
        let a: u32 = p.next()?.parse().ok()?;
        let b: u32 = p.next()?.parse().ok()?;
        let c: u32 = p.next()?.parse().ok()?;
        if a > 31 { (c, b, a) } else { (a, b, c) }
    } else if date_part.contains('-') {
        let mut p = date_part.split('-');
        let a: u32 = p.next()?.parse().ok()?;
        let b: u32 = p.next()?.parse().ok()?;
        let c: u32 = p.next()?.parse().ok()?;
        if a > 31 { (c, b, a) } else { (a, b, c) }
    } else {
        return None;
    };

    if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }

    let time = time_part.and_then(|t| {
        let core = t.split('.').next().unwrap_or(t);
        let mut parts = core.split(':');
        let hh: u32 = parts.next()?.parse().ok()?;
        let mm: u32 = parts.next()?.parse().ok()?;
        let ss: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        if hh < 24 && mm < 60 && ss < 60 {
            Some((hh, mm, ss))
        } else {
            None
        }
    });

    Some(ParsedDateTime {
        year,
        month,
        day,
        time,
    })
}

fn normalize_hour_hms(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut parts = trimmed.split(':');
    let hh: u32 = parts.next()?.parse().ok()?;
    let mm: u32 = parts.next()?.parse().ok()?;
    let ss: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    if hh < 24 && mm < 60 && ss < 60 && parts.next().is_none() {
        Some(format!("{hh:02}:{mm:02}:{ss:02}"))
    } else {
        None
    }
}

fn format_examination_date(
    raw_date: &str,
    exam_hour: Option<&str>,
) -> Result<(String, Value), HsskError> {
    let Some(ParsedDateTime {
        year,
        month,
        day,
        time: inline_time,
    }) = parse_ymd_hms(raw_date)
    else {
        return Err(payload_invalid_error(
            "medicalRecords.examinationDate: invalid date format",
        ));
    };

    if let Some(hour_raw) = exam_hour.map(str::trim).filter(|s| !s.is_empty()) {
        let hms = normalize_hour_hms(hour_raw).ok_or_else(|| {
            payload_invalid_error("medicalRecords.examinationHour: invalid HH:mm format")
        })?;
        let formatted = format!("{day:02}/{month:02}/{year:04} {hms}");
        Ok((formatted, Value::String(hour_raw.to_string())))
    } else if let Some((hh, mm, ss)) = inline_time
        && (hh, mm, ss) != (0, 0, 0)
    {
        let hms = format!("{hh:02}:{mm:02}:{ss:02}");
        let formatted = format!("{day:02}/{month:02}/{year:04} {hms}");
        Ok((formatted, Value::String(format!("{hh:02}:{mm:02}"))))
    } else {
        let formatted = format!("{day:02}-{month:02}-{year:04}");
        Ok((formatted, Value::Null))
    }
}

fn format_finish_examination_date(raw_date: &str) -> Result<String, HsskError> {
    let Some(ParsedDateTime {
        year,
        month,
        day,
        time,
    }) = parse_ymd_hms(raw_date)
    else {
        return Err(payload_invalid_error(
            "medicalRecords.finishExaminationDate: invalid date format",
        ));
    };
    let (hh, mm, ss) = time.unwrap_or((17, 0, 0));
    Ok(format!(
        "{day:02}/{month:02}/{year:04} {hh:02}:{mm:02}:{ss:02}"
    ))
}

/// Convert a Vietnam local midnight date (`dd/MM/yyyy` or `yyyy-MM-dd`) to UTC ISO-8601
/// (`YYYY-MM-DDT17:00:00.000Z` of the previous UTC calendar day).
pub fn vn_date_to_utc_iso(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.ends_with('Z') && trimmed.contains('T') {
        return Some(trimmed.to_string());
    }
    let ParsedDateTime {
        year, month, day, ..
    } = parse_ymd_hms(trimmed)?;
    let (prev_y, prev_m, prev_d) = if day > 1 {
        (year, month, day - 1)
    } else if month > 1 {
        let pm = month - 1;
        (year, pm, days_in_month(year, pm))
    } else {
        (year - 1, 12, 31)
    };
    Some(format!("{prev_y:04}-{prev_m:02}-{prev_d:02}T17:00:00.000Z"))
}

fn build_body_parts(row: &RowResult, mapping: &MappingConfig) -> Vec<Value> {
    let normal_desc = mapping.defaults.normal_desc_value.trim();
    let internal_med_doc = effective_str(row, mapping, "internalMedicineDoctor");
    let mut parts = Vec::new();
    for spec in BODY_PART_SPECS {
        let desc = effective_str(row, mapping, spec.desc_target).or_else(|| {
            (spec.default_normal && !normal_desc.is_empty()).then(|| normal_desc.to_string())
        });
        let recording_user = effective_str(row, mapping, spec.doctor_target).or_else(|| {
            if spec.is_internal_medicine {
                internal_med_doc.clone()
            } else {
                None
            }
        });

        if desc.is_none() && recording_user.is_none() {
            continue;
        }
        parts.push(json!({
            "id": Value::Null,
            "bodyPartName": spec.body_part_name,
            "indexCode": Value::Null,
            "indexName": spec.index_name,
            "description": desc,
            "recordingUser": recording_user,
        }));
    }
    parts
}

fn build_form_kham_can_lam_sang(
    row: &RowResult,
    mapping: &MappingConfig,
    catalog_items: &[HealthcheckDetailItem],
    blood_abo: &Value,
    blood_rh: &Value,
) -> Value {
    let mut cbcs = Vec::new();
    let mut blood_chemistrys = Vec::new();
    let mut immunitys = Vec::new();
    let mut urines = Vec::new();
    let mut service_images = Vec::new();

    for item in catalog_items {
        let target = format!("lab{}", item.service_code);
        let value = effective_val(row, mapping, &target).unwrap_or(Value::Null);
        if item.service_id == 6 {
            service_images.push(json!({
                "indexName": item.index_name,
                "orderNumber": item.order_number,
                "value": value,
                "unit": item.unit,
                "disable": true,
                "serviceCode": item.service_code,
                "file": [],
            }));
        } else {
            let entry = json!({
                "indexName": item.index_name,
                "orderNumber": item.order_number,
                "value": value,
                "unit": item.unit,
                "disable": true,
                "serviceCode": item.service_code,
            });
            match item.service_id {
                1 => cbcs.push(entry),
                2 => blood_chemistrys.push(entry),
                3 => immunitys.push(entry),
                4 => urines.push(entry),
                _ => {}
            }
        }
    }

    let mut other_tests = Vec::new();
    for (target, index_name, unit) in [
        ("otherLabAfp", "AFP", "ng/ml"),
        ("otherLabCea", "CEA", "ng/ml"),
        ("otherLabPsa", "PSA total", "ng/ml"),
    ] {
        if let Some(val) = effective_str(row, mapping, target) {
            let order = (other_tests.len() as i64) + 1;
            other_tests.push(json!({
                "indexName": index_name,
                "orderNumber": order,
                "value": val,
                "unit": unit,
                "disable": Value::Null,
            }));
        }
    }

    let other_test_name = effective_str(row, mapping, "otherTestName");
    let other_test_val = effective_str(row, mapping, "otherTestValue");
    if other_test_name.is_some() || other_test_val.is_some() {
        let order = (other_tests.len() as i64) + 1;
        let index_name = other_test_name.unwrap_or_else(|| "Các xét nghiệm khác".to_string());
        other_tests.push(json!({
            "indexName": index_name,
            "orderNumber": order,
            "value": other_test_val,
            "unit": Value::Null,
            "disable": Value::Null,
        }));
    }

    let other_img_name = effective_str(row, mapping, "otherImageName");
    let other_img_val = effective_str(row, mapping, "otherImageValue");
    if other_img_name.is_some() || other_img_val.is_some() {
        let next_order = (service_images.len() as i64) + 1;
        let index_name =
            other_img_name.unwrap_or_else(|| "Các chẩn đoán hình ảnh khác".to_string());
        service_images.push(json!({
            "indexName": index_name,
            "orderNumber": next_order,
            "value": other_img_val,
            "unit": Value::Null,
            "disable": false,
            "file": [],
        }));
    }

    json!({
        "bloodAbo": blood_abo,
        "bloodRh": blood_rh,
        "CBCS": cbcs,
        "bloodChemistrys": blood_chemistrys,
        "immunitys": immunitys,
        "urines": urines,
        "otherTests": other_tests,
        "serviceImages": service_images,
    })
}

async fn resolve_diseases(
    row: &RowResult,
    mapping: &MappingConfig,
    catalogs: &mut CatalogCache,
    transport: DynTransport<'_>,
) -> Result<Vec<Value>, HsskError> {
    let raw = effective_val(row, mapping, "diseases")
        .ok_or_else(|| payload_invalid_error("diseases: Field required"))?;

    let codes: Vec<String> = match raw {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect(),
        Value::String(s) => s
            .split([';', '\n'])
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    };

    if codes.is_empty() {
        return Err(payload_invalid_error("diseases: Field required"));
    }

    let mut out = Vec::with_capacity(codes.len());
    for code in codes {
        let item = catalogs.resolve_icd10(transport, &code).await?;
        out.push(json!({
            "icd10Id": item.icd10_id,
            "codeVi": item.code_vi,
            "nameVi": item.name_vi,
        }));
    }
    Ok(out)
}

fn detail_non_null(detail: &Map<String, Value>, keys: &[&str]) -> Option<Value> {
    keys.iter()
        .find_map(|k| detail.get(*k).filter(|v| !is_blank_json(v)).cloned())
}

fn excel_date_to_iso(row: &RowResult, mapping: &MappingConfig, target: &str) -> Value {
    effective_str(row, mapping, target)
        .and_then(|s| vn_date_to_utc_iso(&s))
        .map(Value::String)
        .unwrap_or(Value::Null)
}

fn detail_date_to_iso(detail: &Map<String, Value>, keys: &[&str]) -> Option<Value> {
    detail_non_null(detail, keys).and_then(|v| match v {
        Value::String(s) => vn_date_to_utc_iso(&s).map(Value::String),
        other => Some(other),
    })
}

#[allow(clippy::too_many_arguments)]
async fn build_patient_info(
    row: &RowResult,
    mapping: &MappingConfig,
    existing_patient: Option<&Map<String, Value>>,
    resolved_patient: Option<&ResolvedPatient>,
    blood_abo: &Value,
    blood_rh: &Value,
    catalogs: &mut CatalogCache,
    transport: DynTransport<'_>,
) -> Result<(Value, Option<Value>, String), HsskError> {
    let mut info = Map::new();

    let (patient_id, who) = if let Some(detail) = existing_patient {
        let pid = detail_non_null(detail, &["patientId", "id"])
            .or_else(|| resolved_patient.map(|r| r.patient_id.clone()))
            .unwrap_or(Value::Null);
        let mic = detail_non_null(detail, &["medicalIdentifierCode"]).or_else(|| {
            resolved_patient
                .and_then(|r| r.medical_identifier_code.as_deref())
                .map(|s| Value::String(s.to_string()))
        });
        let fullname_val = detail_non_null(detail, &["fullname", "fullName"])
            .or_else(|| effective_val(row, mapping, "fullname"))
            .unwrap_or(Value::Null);
        let who_name = fullname_val
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| resolved_patient.and_then(|r| r.fullname.as_deref()))
            .unwrap_or("")
            .to_string();

        let birthday = detail_date_to_iso(detail, &["birthday"])
            .unwrap_or_else(|| excel_date_to_iso(row, mapping, "birthday"));
        let gender_id = match detail_non_null(detail, &["genderId"]) {
            Some(v) => parse_gender_id(Some(&v)).unwrap_or(v),
            None => parse_gender_id(effective_val(row, mapping, "genderId").as_ref())?,
        };
        let citizen_id = detail_non_null(detail, &["identification", "citizenIdentification"])
            .or_else(|| effective_val(row, mapping, "citizenIdentification"))
            .unwrap_or(Value::Null);
        let citizen_id_date =
            detail_date_to_iso(detail, &["identificationDate", "citizenIdentificationDate"])
                .unwrap_or_else(|| excel_date_to_iso(row, mapping, "citizenIdentificationDate"));
        let citizen_id_place = detail_non_null(
            detail,
            &["identificationPlace", "citizenIdentificationPlace"],
        )
        .or_else(|| effective_val(row, mapping, "citizenIdentificationPlace"))
        .unwrap_or(Value::Null);

        let cur_prov = match detail_non_null(detail, &["newCurrentProvinceId"]) {
            Some(v) => v,
            None => match effective_str(row, mapping, "newCurrentProvinceId") {
                Some(q) => {
                    catalogs
                        .resolve_province(transport, &q, "newCurrentProvinceId")
                        .await?
                }
                None => Value::Null,
            },
        };
        let cur_ward = match detail_non_null(detail, &["newCurrentWardId"]) {
            Some(v) => v,
            None => match effective_str(row, mapping, "newCurrentWardId") {
                Some(q) if !cur_prov.is_null() => {
                    catalogs
                        .resolve_ward(transport, &cur_prov, &q, "newCurrentWardId")
                        .await?
                }
                Some(_) => {
                    return Err(payload_invalid_error(
                        "patientInfo.newCurrentWardId: newCurrentProvinceId is required to resolve ward",
                    ));
                }
                None => Value::Null,
            },
        };
        let res_prov = match detail_non_null(detail, &["newProvinceId", "newResidentProvinceId"]) {
            Some(v) => v,
            None => match effective_str(row, mapping, "newResidentProvinceId") {
                Some(q) => {
                    catalogs
                        .resolve_province(transport, &q, "newResidentProvinceId")
                        .await?
                }
                None => Value::Null,
            },
        };
        let res_ward = match detail_non_null(detail, &["newWardId", "newResidentWardId"]) {
            Some(v) => v,
            None => match effective_str(row, mapping, "newResidentWardId") {
                Some(q) if !res_prov.is_null() => {
                    catalogs
                        .resolve_ward(transport, &res_prov, &q, "newResidentWardId")
                        .await?
                }
                Some(_) => {
                    return Err(payload_invalid_error(
                        "patientInfo.newResidentWardId: newResidentProvinceId is required to resolve ward",
                    ));
                }
                None => Value::Null,
            },
        };
        let job_id = match detail_non_null(detail, &["jobId"]) {
            Some(v) => v,
            None => match effective_str(row, mapping, "jobId") {
                Some(q) => catalogs.resolve_job(transport, &q).await?,
                None => Value::Null,
            },
        };

        let abo = if !blood_abo.is_null() {
            blood_abo.clone()
        } else {
            detail_non_null(detail, &["bloodAbo"]).unwrap_or(Value::Null)
        };
        let rh = if !blood_rh.is_null() {
            blood_rh.clone()
        } else {
            detail_non_null(detail, &["bloodRh"]).unwrap_or(Value::Null)
        };

        info.insert("patientId".to_string(), pid.clone());
        info.insert(
            "medicalIdentifierCode".to_string(),
            mic.unwrap_or(Value::Null),
        );
        info.insert("fullname".to_string(), fullname_val);
        info.insert("birthday".to_string(), birthday);
        info.insert("genderId".to_string(), gender_id);
        info.insert(
            "nationId".to_string(),
            detail_non_null(detail, &["nationId"]).unwrap_or(Value::Null),
        );
        info.insert(
            "ethnicityId".to_string(),
            detail_non_null(detail, &["ethnicityId"]).unwrap_or(Value::Null),
        );
        info.insert(
            "religionId".to_string(),
            detail_non_null(detail, &["religionId"]).unwrap_or(Value::Null),
        );
        info.insert("jobId".to_string(), job_id);
        info.insert("citizenIdentification".to_string(), citizen_id);
        info.insert("citizenIdentificationDate".to_string(), citizen_id_date);
        info.insert("citizenIdentificationPlace".to_string(), citizen_id_place);
        info.insert(
            "personalPhoneNumber".to_string(),
            detail_non_null(detail, &["personalPhoneNumber"])
                .or_else(|| effective_val(row, mapping, "personalPhoneNumber"))
                .unwrap_or(Value::Null),
        );
        info.insert(
            "currentAddress".to_string(),
            detail_non_null(detail, &["currentAddress"])
                .or_else(|| effective_val(row, mapping, "currentAddress"))
                .unwrap_or(Value::Null),
        );
        info.insert("newCurrentProvinceId".to_string(), cur_prov);
        info.insert("newCurrentWardId".to_string(), cur_ward);
        info.insert(
            "currentVillageId".to_string(),
            detail_non_null(detail, &["currentVillageId"]).unwrap_or(Value::Null),
        );
        info.insert(
            "residentAddress".to_string(),
            detail_non_null(detail, &["residentAddress"])
                .or_else(|| effective_val(row, mapping, "residentAddress"))
                .unwrap_or(Value::Null),
        );
        info.insert("newResidentProvinceId".to_string(), res_prov);
        info.insert("newResidentWardId".to_string(), res_ward);
        info.insert(
            "residentVillageId".to_string(),
            detail_non_null(detail, &["residentVillageId"]).unwrap_or(Value::Null),
        );

        let mut copied_caregiver = false;
        for (k, v) in detail {
            if k.starts_with("caregiver")
                || k.starts_with("father")
                || k.starts_with("mother")
                || k.starts_with("guardian")
            {
                info.insert(k.clone(), v.clone());
                copied_caregiver = true;
            }
        }
        if !copied_caregiver {
            info.insert("caregiverName".to_string(), Value::Null);
            info.insert("caregiverPhone".to_string(), Value::Null);
            info.insert("caregiverRelation".to_string(), Value::Null);
        }

        info.insert("bloodAbo".to_string(), abo);
        info.insert("bloodRh".to_string(), rh);
        (Some(pid), who_name)
    } else {
        // New citizen creation path (`allow_create_patient == true`)
        let fullname_val = effective_val(row, mapping, "fullname").unwrap_or(Value::Null);
        let who_name = fullname_val
            .as_str()
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        let birthday = excel_date_to_iso(row, mapping, "birthday");
        let gender_id = parse_gender_id(effective_val(row, mapping, "genderId").as_ref())?;
        let cur_addr = effective_val(row, mapping, "currentAddress").unwrap_or(Value::Null);
        let res_addr = effective_val(row, mapping, "residentAddress").unwrap_or_else(|| {
            if !cur_addr.is_null() {
                cur_addr.clone()
            } else {
                Value::Null
            }
        });

        let cur_prov = match effective_str(row, mapping, "newCurrentProvinceId") {
            Some(q) => {
                catalogs
                    .resolve_province(transport, &q, "newCurrentProvinceId")
                    .await?
            }
            None => Value::Null,
        };
        let cur_ward = match effective_str(row, mapping, "newCurrentWardId") {
            Some(q) if !cur_prov.is_null() => {
                catalogs
                    .resolve_ward(transport, &cur_prov, &q, "newCurrentWardId")
                    .await?
            }
            Some(_) => {
                return Err(payload_invalid_error(
                    "patientInfo.newCurrentWardId: newCurrentProvinceId is required to resolve ward",
                ));
            }
            None => Value::Null,
        };

        let explicit_res_prov = effective_str(row, mapping, "newResidentProvinceId");
        let (res_prov, res_prov_overridden) = match explicit_res_prov {
            Some(q) => (
                catalogs
                    .resolve_province(transport, &q, "newResidentProvinceId")
                    .await?,
                true,
            ),
            None => (cur_prov.clone(), false),
        };
        let res_ward = match effective_str(row, mapping, "newResidentWardId") {
            Some(q) if !res_prov.is_null() => {
                catalogs
                    .resolve_ward(transport, &res_prov, &q, "newResidentWardId")
                    .await?
            }
            Some(_) => {
                return Err(payload_invalid_error(
                    "patientInfo.newResidentWardId: newResidentProvinceId is required to resolve ward",
                ));
            }
            None if !res_prov_overridden => cur_ward.clone(),
            None => Value::Null,
        };

        let job_id = match effective_str(row, mapping, "jobId") {
            Some(q) => catalogs.resolve_job(transport, &q).await?,
            None => Value::Null,
        };

        info.insert("patientId".to_string(), Value::Null);
        info.insert("medicalIdentifierCode".to_string(), Value::Null);
        info.insert("fullname".to_string(), fullname_val);
        info.insert("birthday".to_string(), birthday);
        info.insert("genderId".to_string(), gender_id);
        info.insert("nationId".to_string(), Value::Null);
        info.insert("ethnicityId".to_string(), Value::Null);
        info.insert("religionId".to_string(), Value::Null);
        info.insert("jobId".to_string(), job_id);
        info.insert(
            "citizenIdentification".to_string(),
            effective_json_or_null(row, mapping, "citizenIdentification"),
        );
        info.insert(
            "citizenIdentificationDate".to_string(),
            excel_date_to_iso(row, mapping, "citizenIdentificationDate"),
        );
        info.insert(
            "citizenIdentificationPlace".to_string(),
            effective_json_or_null(row, mapping, "citizenIdentificationPlace"),
        );
        info.insert(
            "personalPhoneNumber".to_string(),
            effective_json_or_null(row, mapping, "personalPhoneNumber"),
        );
        info.insert("currentAddress".to_string(), cur_addr);
        info.insert("newCurrentProvinceId".to_string(), cur_prov);
        info.insert("newCurrentWardId".to_string(), cur_ward);
        info.insert("currentVillageId".to_string(), Value::Null);
        info.insert("residentAddress".to_string(), res_addr);
        info.insert("newResidentProvinceId".to_string(), res_prov);
        info.insert("newResidentWardId".to_string(), res_ward);
        info.insert("residentVillageId".to_string(), Value::Null);
        info.insert("caregiverName".to_string(), Value::Null);
        info.insert("caregiverPhone".to_string(), Value::Null);
        info.insert("caregiverRelation".to_string(), Value::Null);
        info.insert("bloodAbo".to_string(), blood_abo.clone());
        info.insert("bloodRh".to_string(), blood_rh.clone());
        (None, who_name)
    };

    info.insert("isActive".to_string(), Value::Bool(true));
    info.insert("createdProfile".to_string(), Value::Number(0.into()));
    for legacy_key in LEGACY_ADDRESS_KEYS {
        info.insert(legacy_key.to_string(), Value::Null);
    }

    Ok((Value::Object(info), patient_id, who))
}

fn build_patient_insurance_info(
    row: &RowResult,
    mapping: &MappingConfig,
    patient_id: Option<&Value>,
    existing_insurances: &[Map<String, Value>],
) -> Value {
    let excel_bhyt = effective_val(row, mapping, "healthInsuranceNumber");

    if let Some(active) = existing_insurances
        .iter()
        .find(|m| m.get("isActive").and_then(Value::as_bool) == Some(true))
        .or_else(|| {
            existing_insurances
                .iter()
                .find(|m| m.get("isActive").and_then(Value::as_bool) != Some(false))
        })
    {
        let mut out = active.clone();
        if out.get("patientId").is_none_or(Value::is_null)
            && let Some(pid) = patient_id
        {
            out.insert("patientId".to_string(), pid.clone());
        }
        if out.get("healthInsuranceNumber").is_none_or(is_blank_json)
            && let Some(bhyt) = excel_bhyt
        {
            out.insert("healthInsuranceNumber".to_string(), bhyt);
        }
        return Value::Object(out);
    }

    json!({
        "patientId": patient_id.cloned().unwrap_or(Value::Null),
        "healthInsuranceNumber": excel_bhyt.unwrap_or(Value::Null),
        "fromDate": Value::Null,
        "toDate": Value::Null,
        "healthfacilitiesId": Value::Null,
        "fiveYearsDate": Value::Null,
    })
}

/// Output of [`build`] containing the validated 9-key DTO payload and display metadata.
#[derive(Debug, Clone)]
pub struct BuiltCheckup {
    pub payload: Value,
    pub patient_id: Option<Value>,
    pub who: String,
}

/// Assemble and validate the full 9-key `health-checkup` create DTO payload for one row.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    row: &RowResult,
    mapping: &MappingConfig,
    existing_patient: Option<&Map<String, Value>>,
    existing_insurances: &[Map<String, Value>],
    resolved_patient: Option<&ResolvedPatient>,
    profile: Option<&ProfileData>,
    catalogs: &mut CatalogCache,
    transport: DynTransport<'_>,
) -> Result<BuiltCheckup, HsskError> {
    // 1. Weight / height / BMI (<= 0.0 -> null)
    let weight_val = effective_val(row, mapping, "weight")
        .and_then(|v| value_as_f64(&v))
        .filter(|&w| w > 0.0)
        .map(f64_to_json)
        .unwrap_or(Value::Null);
    let height_val = effective_val(row, mapping, "height")
        .and_then(|v| value_as_f64(&v))
        .filter(|&h| h > 0.0)
        .map(f64_to_json)
        .unwrap_or(Value::Null);
    let bmi_val = if weight_val.is_null() || height_val.is_null() {
        Value::Null
    } else {
        match effective_val(row, mapping, "bmi") {
            Some(v) if value_as_f64(&v).is_some_and(|b| b > 0.0) => v,
            _ => Value::Null,
        }
    };

    // 2. Grades & blood groups
    let physical_type = parse_grade(
        effective_val(row, mapping, "physicalType").as_ref(),
        "medicalRecords.physicalType",
    )?;
    let health_type = parse_grade(
        effective_val(row, mapping, "healthType").as_ref(),
        "medicalRecords.healthType",
    )?;
    let blood_abo = parse_blood_abo(effective_val(row, mapping, "bloodAbo").as_ref())?;
    let blood_rh = parse_blood_rh(effective_val(row, mapping, "bloodRh").as_ref())?;

    // 3. Dates & catalog-backed medicalRecords fields
    let raw_exam_date = effective_str(row, mapping, "examinationDate")
        .ok_or_else(|| payload_invalid_error("medicalRecords.examinationDate: Field required"))?;
    let exam_hour_raw = effective_str(row, mapping, "examinationHour");
    let (exam_date_str, exam_hour_val) =
        format_examination_date(&raw_exam_date, exam_hour_raw.as_deref())?;

    let raw_finish_date =
        effective_str(row, mapping, "finishExaminationDate").ok_or_else(|| {
            payload_invalid_error("medicalRecords.finishExaminationDate: Field required")
        })?;
    let finish_date_str = format_finish_examination_date(&raw_finish_date)?;

    let raw_type_exam = effective_val(row, mapping, "typeOfExamination")
        .unwrap_or_else(|| Value::Number(100.into()));
    let type_of_exam = catalogs
        .resolve_exam_type(transport, &raw_type_exam)
        .await?;

    let reason_code = match effective_val(row, mapping, "reasonCode") {
        Some(raw) => catalogs.resolve_exam_object(transport, &raw).await?,
        None => Value::Null,
    };

    let facility_id = profile
        .and_then(|p| p.healthfacilities_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_string()))
        .or_else(|| effective_val(row, mapping, "healthfacilitiesId"))
        .unwrap_or(Value::Null);

    let doctor_name = effective_str(row, mapping, "doctorName")
        .or_else(|| {
            profile
                .map(|p| p.display_name.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .map(Value::String)
        .unwrap_or(Value::Null);

    // 4. medicalRecords object (exact 41 keys)
    let mut rec = Map::new();
    rec.insert("weight".to_string(), weight_val.clone());
    rec.insert("height".to_string(), height_val.clone());
    rec.insert("physicalType".to_string(), physical_type.clone());
    rec.insert("healthfacilitiesId".to_string(), facility_id);
    rec.insert("examinationDate".to_string(), Value::String(exam_date_str));
    rec.insert("examinationHour".to_string(), exam_hour_val);
    rec.insert(
        "typeOfExamination".to_string(),
        Value::Number(type_of_exam.into()),
    );
    rec.insert("reasonCode".to_string(), reason_code);
    rec.insert(
        "reasonsMedicalexamination".to_string(),
        effective_json_or_null(row, mapping, "reasonsMedicalexamination"),
    );
    rec.insert(
        "personalHistory".to_string(),
        effective_json_or_null(row, mapping, "personalHistory"),
    );
    rec.insert(
        "familyHistory".to_string(),
        effective_json_or_null(row, mapping, "familyHistory"),
    );

    for key in ORGAN_TYPE_KEYS {
        let grade = parse_grade(
            effective_val(row, mapping, key).as_ref(),
            &format!("medicalRecords.{key}"),
        )?;
        rec.insert(key.to_string(), grade);
        if key == "osteoarthritisType" {
            rec.insert(
                "osteoarthritisResult".to_string(),
                effective_json_or_null(row, mapping, "osteoarthritisResult"),
            );
        }
    }

    rec.insert("bloodAbo".to_string(), blood_abo.clone());
    rec.insert("bloodRh".to_string(), blood_rh.clone());
    rec.insert("healthType".to_string(), health_type);
    rec.insert(
        "reasonHealth".to_string(),
        effective_json_or_null(row, mapping, "reasonHealth"),
    );
    rec.insert("isOccupationalDisease".to_string(), Value::Bool(false));
    rec.insert(
        "preliminaryDiagnosis".to_string(),
        effective_json_or_null(row, mapping, "preliminaryDiagnosis"),
    );
    rec.insert(
        "concludesDisease".to_string(),
        effective_json_or_null(row, mapping, "concludesDisease"),
    );
    rec.insert(
        "conclusionDiseaseRisk".to_string(),
        effective_json_or_null(row, mapping, "conclusionDiseaseRisk"),
    );
    rec.insert(
        "otherConclusionDesc".to_string(),
        effective_json_or_null(row, mapping, "otherConclusionDesc"),
    );
    rec.insert("occupationalRiskId".to_string(), Value::Null);
    rec.insert(
        "inspectionResults".to_string(),
        effective_json_or_null(row, mapping, "inspectionResults"),
    );
    rec.insert(
        "treatmentDirection".to_string(),
        effective_json_or_null(row, mapping, "treatmentDirection"),
    );
    rec.insert("doctorName".to_string(), doctor_name);
    rec.insert(
        "finishExaminationDate".to_string(),
        Value::String(finish_date_str),
    );

    // 5. medicalPatientDetails (exact 21 keys)
    let mut det = Map::new();
    for k in [
        "pulse",
        "temperature",
        "bloodPressureMax",
        "bloodPressureMin",
        "breath",
        "heartBeat",
        "spo2Score",
    ] {
        det.insert(k.to_string(), effective_json_or_null(row, mapping, k));
    }
    det.insert("weight".to_string(), weight_val);
    det.insert("height".to_string(), height_val);
    det.insert("bmi".to_string(), bmi_val);
    for k in ["waistCircumference", "chestCircumference"] {
        det.insert(k.to_string(), effective_json_or_null(row, mapping, k));
    }
    det.insert("physicalType".to_string(), physical_type);
    for k in [
        "rightEyeNoGlasses",
        "leftEyeNoGlasses",
        "rightEyeGlasses",
        "leftEyeGlasses",
        "leftEarSpeakDis",
        "leftEarWhisperDis",
        "rightEarSpeakDis",
        "rightEarWhisperDis",
    ] {
        det.insert(k.to_string(), effective_json_or_null(row, mapping, k));
    }

    // 6. diseases, bodyParts, formKhamCanLamSang, patientInfo, patientInsuranceInfo
    let diseases = resolve_diseases(row, mapping, catalogs, transport).await?;
    let body_parts = build_body_parts(row, mapping);
    let healthcheck_items = catalogs.get_healthcheck_details(transport).await?.to_vec();
    let form_cls =
        build_form_kham_can_lam_sang(row, mapping, &healthcheck_items, &blood_abo, &blood_rh);

    let (patient_info, patient_id, who) = build_patient_info(
        row,
        mapping,
        existing_patient,
        resolved_patient,
        &blood_abo,
        &blood_rh,
        catalogs,
        transport,
    )
    .await?;
    let patient_insurance =
        build_patient_insurance_info(row, mapping, patient_id.as_ref(), existing_insurances);

    let payload = json!({
        "medicalRecordId": Value::Null,
        "medicalRecords": Value::Object(rec),
        "diseases": diseases,
        "medicalRecordsBodyParts": body_parts,
        "medicalPatientDetails": Value::Object(det),
        "formKhamCanLamSang": form_cls,
        "formDonThuoc": [],
        "patientInfo": patient_info,
        "patientInsuranceInfo": patient_insurance,
    });

    schema::validate_payload(&payload)?;
    ensure_facility_resolved_checkup(&payload)?;

    Ok(BuiltCheckup {
        payload,
        patient_id,
        who,
    })
}

/// Ensure `medicalRecords.healthfacilitiesId` is non-empty before sending or dumping dry-run payload.
pub fn ensure_facility_resolved_checkup(payload: &Value) -> Result<(), HsskError> {
    // Reuse medical_history's facility check shape if wrapped, or check medicalRecords directly.
    let resolved = payload
        .get("medicalRecords")
        .and_then(|r| r.get("healthfacilitiesId"))
        .is_some_and(|v| match v {
            Value::String(s) => !s.trim().is_empty(),
            Value::Number(_) => true,
            _ => false,
        });
    if resolved {
        return Ok(());
    }
    let wrapped = json!({
        "medicalRecordInfo": {
            "healthfacilitiesId": payload.get("medicalRecords").and_then(|r| r.get("healthfacilitiesId")).cloned().unwrap_or(Value::Null)
        }
    });
    ensure_facility_resolved(&wrapped)
}
