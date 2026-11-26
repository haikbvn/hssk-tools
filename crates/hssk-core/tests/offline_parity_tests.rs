//! Offline parity tests verifying Rust `hssk-core` matches Python fixtures byte/field-for-field.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hssk_core::auth::ProfileData;
use hssk_core::errors::HsskError;
use hssk_core::events::{MessageCode, Msg, render_en};
use hssk_core::excel::coerce::{RowResult, coerce_row};
use hssk_core::excel::reader::{CellValue, read_rows};
use hssk_core::excel::template::make_template;
use hssk_core::mapping::{filter_for_delete, load_mapping, save_record_defaults};
use hssk_core::payload::{builder, templates, update_builder};
use serde_json::{Value, json};
use tempfile::tempdir;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn example_mapping_path() -> PathBuf {
    repo_root().join("config/mapping.example.yaml")
}

fn example_update_overlay_path() -> PathBuf {
    repo_root().join("config/mapping.update.example.yaml")
}

fn parity_dir() -> PathBuf {
    repo_root().join("tests/fixtures/parity")
}

fn row_result_to_parity_json(r: &RowResult) -> Value {
    json!({
        "row_index": r.row_index,
        "ok": r.ok(),
        "identifier": r.identifier(),
        "exam_date": r.exam_date(),
        "values": r.values,
        "errors": r.errors,
        "warnings": r.warnings,
    })
}

#[test]
fn create_sample_coercion_matches_python_parity_fixture() {
    let mapping = load_mapping(&example_mapping_path(), None).unwrap();
    assert!(builder::validate_targets(&mapping).is_empty());

    let mut warnings: Vec<Msg> = Vec::new();
    let rows = read_rows(
        &parity_dir().join("create_sample.xlsx"),
        &mapping,
        Some(|m| warnings.push(m)),
    )
    .unwrap();
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
    assert_eq!(rows.len(), 3);

    let actual: Vec<Value> = rows
        .iter()
        .map(|row| row_result_to_parity_json(&coerce_row(&row.raw, &mapping, row.row_index)))
        .collect();

    let expected_text = fs::read_to_string(parity_dir().join("coerced_create.json")).unwrap();
    let expected: Vec<Value> = serde_json::from_str(&expected_text).unwrap();

    assert_eq!(actual.len(), expected.len());
    for (act, exp) in actual.iter().zip(expected.iter()) {
        assert_eq!(act, exp);
    }
}

#[test]
fn create_payloads_match_python_parity_fixture() {
    let mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let base = builder::prepare_base(&mapping);
    let rows =
        read_rows::<fn(Msg)>(&parity_dir().join("create_sample.xlsx"), &mapping, None).unwrap();

    let profile = ProfileData {
        display_name: String::new(),
        username: "test_27084_u".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        captured_at: 0.0,
    };

    let expected_text = fs::read_to_string(parity_dir().join("payloads_create.json")).unwrap();
    let expected: Vec<Value> = serde_json::from_str(&expected_text).unwrap();

    let mut actual: Vec<Value> = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        let coerced = coerce_row(&row.raw, &mapping, row.row_index);
        if !coerced.ok() {
            continue;
        }
        let patient_id = 372_954_972_i64 + (idx as i64);
        let mic = format!("MIC_{}", row.row_index);
        let payload = builder::build(
            &coerced,
            &base,
            json!(patient_id),
            Some(&mic),
            Some(&profile),
        )
        .unwrap();
        builder::ensure_facility_resolved(&payload).unwrap();
        actual.push(json!({
            "row_index": row.row_index,
            "payload": payload,
        }));
    }

    assert_eq!(actual, expected);
}

#[test]
fn update_payload_matches_python_parity_fixture() {
    let mapping = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    assert!(builder::validate_targets(&mapping).is_empty());

    let rows =
        read_rows::<fn(Msg)>(&parity_dir().join("update_sample.xlsx"), &mapping, None).unwrap();
    assert!(!rows.is_empty());

    let row2 = coerce_row(&rows[0].raw, &mapping, rows[0].row_index);
    assert!(row2.ok(), "unexpected errors: {:?}", row2.errors);
    let record_id = row2
        .values
        .get("medicalRecordId")
        .cloned()
        .expect("medicalRecordId in update_sample.xlsx");

    let profile = ProfileData {
        display_name: String::new(),
        username: "test_27084_u".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        captured_at: 0.0,
    };

    let actual = update_builder::build_update(
        &row2,
        &mapping,
        json!(372_954_972_i64),
        record_id,
        Some("MIC_2"),
        Some(&profile),
        None,
        None,
    )
    .unwrap();
    builder::ensure_facility_resolved(&actual).unwrap();

    let expected_text = fs::read_to_string(parity_dir().join("payload_update.json")).unwrap();
    let expected: Value = serde_json::from_str(&expected_text).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn delete_sample_reads_and_coerces_with_filtered_mapping() {
    let merged = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    let del_mapping = filter_for_delete(&merged).unwrap();
    let del_cols: Vec<&str> = del_mapping.columns.keys().map(String::as_str).collect();
    assert_eq!(del_cols, vec!["Mã định danh", "Mã hồ sơ"]);

    let rows =
        read_rows::<fn(Msg)>(&parity_dir().join("delete_sample.xlsx"), &del_mapping, None).unwrap();
    assert!(!rows.is_empty());

    for row in &rows {
        let res = coerce_row(&row.raw, &del_mapping, row.row_index);
        assert!(res.ok(), "row {} errors: {:?}", row.row_index, res.errors);
        assert!(res.identifier().is_some());
        assert!(
            res.values
                .get("medicalRecordId")
                .and_then(Value::as_i64)
                .is_some()
        );
    }
}

#[test]
fn generated_create_update_delete_templates_round_trip_cleanly() {
    let dir = tempdir().unwrap();
    let base_mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let update_mapping = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    let delete_mapping = filter_for_delete(&update_mapping).unwrap();

    // 1. Create template (with examples & protection)
    let create_xlsx = dir.path().join("create_tpl.xlsx");
    make_template(&base_mapping, &create_xlsx, true, true).unwrap();
    let create_rows = read_rows::<fn(Msg)>(&create_xlsx, &base_mapping, None).unwrap();
    assert_eq!(create_rows.len(), 2);
    for row in &create_rows {
        let res = coerce_row(&row.raw, &base_mapping, row.row_index);
        assert!(
            res.ok(),
            "create template row {} failed: {:?}",
            row.row_index,
            res.errors
        );
        assert!(
            res.values.get("bmi").and_then(Value::as_str).is_some(),
            "BMI should be auto-calculated on create template example row"
        );
    }

    // 2. Create template without examples -> header-only (0 data rows)
    let empty_xlsx = dir.path().join("empty_tpl.xlsx");
    make_template(&base_mapping, &empty_xlsx, false, false).unwrap();
    let empty_rows = read_rows::<fn(Msg)>(&empty_xlsx, &base_mapping, None).unwrap();
    assert!(empty_rows.is_empty());

    // 3. Update template (with examples & protection)
    let update_xlsx = dir.path().join("update_tpl.xlsx");
    make_template(&update_mapping, &update_xlsx, true, true).unwrap();
    let update_rows = read_rows::<fn(Msg)>(&update_xlsx, &update_mapping, None).unwrap();
    assert_eq!(update_rows.len(), 2);
    for row in &update_rows {
        let res = coerce_row(&row.raw, &update_mapping, row.row_index);
        assert!(
            res.ok(),
            "update template row {} failed: {:?}",
            row.row_index,
            res.errors
        );
        assert!(
            res.values
                .get("medicalRecordId")
                .and_then(Value::as_i64)
                .is_some()
        );
    }

    // 4. Delete template (with examples & protection)
    let delete_xlsx = dir.path().join("delete_tpl.xlsx");
    make_template(&delete_mapping, &delete_xlsx, true, true).unwrap();
    let delete_rows = read_rows::<fn(Msg)>(&delete_xlsx, &delete_mapping, None).unwrap();
    assert_eq!(delete_rows.len(), 2);
    for row in &delete_rows {
        let res = coerce_row(&row.raw, &delete_mapping, row.row_index);
        assert!(
            res.ok(),
            "delete template row {} failed: {:?}",
            row.row_index,
            res.errors
        );
        assert!(res.identifier().is_some());
        assert!(
            res.values
                .get("medicalRecordId")
                .and_then(Value::as_i64)
                .is_some()
        );
    }
}

#[test]
fn validate_payload_rejects_unknown_defaults_and_never_leaks_pii() {
    let mut mapping = load_mapping(&example_mapping_path(), None).unwrap();
    mapping.defaults.medical_record_info.insert(
        "secret_patient_note".to_string(),
        Value::String("Nguyễn Văn A — HIV+".to_string()),
    );

    let base = builder::prepare_base(&mapping);
    let empty_row = RowResult {
        row_index: 2,
        raw: BTreeMap::new(),
        values: BTreeMap::new(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    let err = builder::build(&empty_row, &base, json!(1), Some("MIC_1"), None).unwrap_err();
    match &err {
        HsskError::PayloadInvalid { msg, .. } => {
            assert_eq!(msg.code, MessageCode::RowPayloadInvalid);
            let detail = msg.detail.as_deref().unwrap_or("");
            assert!(detail.contains("medicalRecordInfo.secret_patient_note"));
            assert!(!detail.contains("HIV"));
            assert!(!detail.contains("Nguyễn"));
        }
        other => panic!("expected PayloadInvalid, got {other:?}"),
    }

    // Also verify invalid type on a valid field never leaks the offending PII value.
    let mut bad_typed = templates::default_payload(templates::NORMAL);
    bad_typed["medicalRecordInfo"]["diagnosesDischargeList"] =
        Value::String("Patient Secret Diagnosis 12345".to_string());
    let err2 = builder::validate_payload(&bad_typed).unwrap_err();
    let detail2 = err2.msg().and_then(|m| m.detail.as_deref()).unwrap_or("");
    assert!(detail2.contains("medicalRecordInfo.diagnosesDischargeList"));
    assert!(!detail2.contains("Patient Secret"));
    assert!(!detail2.contains("12345"));
}

#[test]
fn save_record_defaults_preserves_comments_and_column_order_on_example_copy() {
    let dir = tempdir().unwrap();
    let copy_path = dir.path().join("mapping.yaml");
    fs::copy(example_mapping_path(), &copy_path).unwrap();

    let orig_text = fs::read_to_string(&copy_path).unwrap();
    let orig_mapping = load_mapping(&copy_path, None).unwrap();

    let mut updated_rec = orig_mapping.defaults.medical_record_info.clone();
    updated_rec.insert(
        "doctorName".into(),
        Value::String("BS. Nguyễn Văn B".into()),
    );
    updated_rec.insert("healthfacilitiesId".into(), Value::String("27084".into()));

    save_record_defaults(&copy_path, &updated_rec, "Không bất thường").unwrap();

    let new_text = fs::read_to_string(&copy_path).unwrap();
    let orig_prefix = orig_text.split("defaults:").next().unwrap();
    let new_prefix = new_text.split("defaults:").next().unwrap();
    assert_eq!(new_prefix, orig_prefix);
    assert!(new_text.contains("# HSSK Tools — Excel → API field mapping"));
    assert!(new_text.contains("# doctorName: leave blank to use the logged-in account's name"));

    let reloaded = load_mapping(&copy_path, None).unwrap();
    assert_eq!(reloaded.defaults.normal_desc_value, "Không bất thường");
    assert_eq!(
        reloaded.defaults.medical_record_info.get("doctorName"),
        Some(&Value::String("BS. Nguyễn Văn B".into()))
    );
    assert_eq!(
        reloaded
            .defaults
            .medical_record_info
            .get("healthfacilitiesId"),
        Some(&Value::String("27084".into()))
    );
    assert_eq!(
        reloaded.columns.keys().collect::<Vec<_>>(),
        orig_mapping.columns.keys().collect::<Vec<_>>()
    );
}

#[test]
fn ensure_facility_resolved_covers_profile_defaults_existing_and_missing() {
    let mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let base = builder::prepare_base(&mapping);
    let empty_row = RowResult {
        row_index: 2,
        raw: BTreeMap::new(),
        values: BTreeMap::new(),
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    // 1. All three empty -> build succeeds (offline parity), ensure_facility_resolved fails
    let no_fac = builder::build(&empty_row, &base, json!(1), Some("MIC"), None).unwrap();
    let err = builder::ensure_facility_resolved(&no_fac).unwrap_err();
    assert_eq!(
        err.msg().map(|m| m.code),
        Some(MessageCode::RowPayloadInvalid)
    );
    assert!(
        err.msg()
            .and_then(|m| m.detail.as_deref())
            .unwrap_or("")
            .contains("healthfacilitiesId")
    );

    // 2. Populated via profile -> passes
    let profile = ProfileData {
        display_name: "Trạm Y tế".into(),
        username: "bnh_27084_u".into(),
        healthfacilities_id: Some("27084".into()),
        captured_at: 0.0,
    };
    let via_profile =
        builder::build(&empty_row, &base, json!(1), Some("MIC"), Some(&profile)).unwrap();
    builder::ensure_facility_resolved(&via_profile).unwrap();
    assert_eq!(
        via_profile["medicalRecordInfo"]["healthfacilitiesId"],
        json!("27084")
    );

    // 3. Populated via mapping.defaults -> passes without profile
    let mut mapping_with_default = mapping.clone();
    mapping_with_default
        .defaults
        .medical_record_info
        .insert("healthfacilitiesId".into(), json!("55555"));
    let base_default = builder::prepare_base(&mapping_with_default);
    let via_default =
        builder::build(&empty_row, &base_default, json!(1), Some("MIC"), None).unwrap();
    builder::ensure_facility_resolved(&via_default).unwrap();
    assert_eq!(
        via_default["medicalRecordInfo"]["healthfacilitiesId"],
        json!("55555")
    );

    // 4. Populated via existing_facility_id fallback in build_update -> passes without profile/defaults
    let existing = json!("88888");
    let via_existing = update_builder::build_update(
        &empty_row,
        &mapping,
        json!(1),
        json!(999),
        Some("MIC"),
        None,
        Some(&existing),
        None,
    )
    .unwrap();
    builder::ensure_facility_resolved(&via_existing).unwrap();
    assert_eq!(
        via_existing["medicalRecordInfo"]["healthfacilitiesId"],
        json!("88888")
    );

    // 5. Blank whitespace facility ID still fails
    let mut blank_payload = no_fac;
    blank_payload["medicalRecordInfo"]["healthfacilitiesId"] = Value::String("   ".to_string());
    assert!(builder::ensure_facility_resolved(&blank_payload).is_err());
}

#[test]
fn reader_reports_structured_missing_columns_and_unmapped_warnings() {
    let dir = tempdir().unwrap();
    let full_mapping = load_mapping(&example_mapping_path(), None).unwrap();
    let update_mapping = load_mapping(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
    )
    .unwrap();
    let delete_mapping = filter_for_delete(&update_mapping).unwrap();

    // Reading delete_sample.xlsx (2 cols) against full_mapping fails with FILE_MISSING_COLUMNS
    let err = read_rows::<fn(Msg)>(
        &parity_dir().join("delete_sample.xlsx"),
        &full_mapping,
        None,
    )
    .unwrap_err();
    let msg = err.msg().expect("structured ConfigError carries Msg");
    assert_eq!(msg.code, MessageCode::FileMissingColumns);
    assert!(render_en(msg).contains("missing mapped column"));

    // Reading update_sample.xlsx against delete_mapping emits 1 LOG_UNMAPPED_COLUMNS warning
    let mut warnings = Vec::new();
    let rows = read_rows(
        &parity_dir().join("update_sample.xlsx"),
        &delete_mapping,
        Some(|m| warnings.push(m)),
    )
    .unwrap();
    assert!(!rows.is_empty());
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, MessageCode::LogUnmappedColumns);

    // Missing file returns ConfigError
    let missing_err = read_rows::<fn(Msg)>(&dir.path().join("missing.xlsx"), &full_mapping, None);
    assert!(missing_err.is_err());

    // Coerce edge cases: VN decimal, non-finite, missing required
    let mut raw = BTreeMap::new();
    raw.insert("Mã định danh".to_string(), CellValue::String("ID1".into()));
    raw.insert("Nhiệt độ".to_string(), CellValue::String("36,8".into()));
    raw.insert("Cân nặng".to_string(), CellValue::String("1.234,5".into()));
    raw.insert("Chiều cao".to_string(), CellValue::String("inf".into()));
    let coerced = coerce_row(&raw, &full_mapping, 2);
    assert!(!coerced.ok());
    assert_eq!(coerced.values.get("temperature"), Some(&json!(36.8)));
    assert_eq!(coerced.values.get("weight"), Some(&json!("1234.5")));
    assert!(
        coerced
            .errors
            .iter()
            .any(|e| e.code == MessageCode::CoerceCannotParse && render_en(e).contains("Chiều cao"))
    );
}
