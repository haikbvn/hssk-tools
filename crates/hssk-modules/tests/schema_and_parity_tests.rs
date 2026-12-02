//! Schema invariant, zero-PII validation, and byte-for-byte parity tests for `medical-history`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde_json::{Value, json};
use tempfile::tempdir;

use hssk_jobs::operation::BatchMode;
use hssk_platform::auth::ProfileData;
use hssk_platform::errors::HsskError;
use hssk_platform::events::{Language, MessageCode, Msg};
use hssk_schema::excel::coerce::{RowResult, coerce_row};
use hssk_schema::excel::reader::read_rows;
use hssk_schema::excel::template::{TemplateMode, make_template};
use hssk_schema::mapping::{
    filter_delete_mapping, filter_update_mapping, load_mapping_for_schema, parse_mapping_for_schema,
};
use hssk_schema::schema::{
    ExampleVal, ExtraColumnKind, FieldDefault, FieldSection, RecordSchema, TemplateSection,
    is_valid_target,
};

use hssk_modules::medical_history::schema::MEDICAL_HISTORY_SCHEMA;
use hssk_modules::medical_history::templates::{
    DESC_FIELDS, MONEY_FIELDS, NORMAL, PATIENT_DETAIL_TARGETS, RECORD_INFO_TARGETS,
    default_payload, patient_detail_template, record_info_template,
};
use hssk_modules::medical_history::{MedicalHistoryModule, builder, update_builder};
use hssk_modules::traits::{ClinicalModule, NavGroup};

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
    let raw_btree: BTreeMap<&String, _> = r.raw.iter().collect();
    let _ = raw_btree;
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
fn module_metadata_and_embedded_yaml_validate_cleanly() {
    let module = MedicalHistoryModule;
    assert_eq!(module.id(), "medical-history");
    assert_eq!(module.nav_group(), NavGroup::ClinicalWorkflow);
    assert_eq!(module.display_name(Language::Vi), "Lịch sử khám bệnh");
    assert_eq!(module.display_name(Language::En), "Medical History");
    assert!(!module.description(Language::Vi).is_empty());
    assert!(!module.description(Language::En).is_empty());

    let caps = module.capabilities();
    assert!(caps.supports_create);
    assert!(caps.supports_update);
    assert!(caps.supports_delete);
    assert!(!caps.supports_export);
    assert!(caps.supports_autofill);

    let create_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        None,
        module.schema(),
        "default-create",
    )
    .unwrap();
    assert!(
        module
            .make_batch_op(BatchMode::Create, create_mapping.clone())
            .is_ok()
    );
    assert!(
        module
            .make_batch_op(BatchMode::Update, create_mapping.clone())
            .is_err()
    );
    assert!(
        module
            .make_batch_op(BatchMode::Delete, create_mapping)
            .is_err()
    );

    let update_mapping = parse_mapping_for_schema(
        module.default_mapping_yaml(),
        Some(module.default_update_overlay_yaml()),
        module.schema(),
        "default-update",
    )
    .unwrap();
    assert!(
        module
            .make_batch_op(BatchMode::Update, update_mapping.clone())
            .is_ok()
    );
    assert!(
        module
            .make_batch_op(BatchMode::Delete, update_mapping)
            .is_ok()
    );
}

#[test]
fn schema_75_field_invariants_and_treatment_direction_contract() {
    let schema = &MEDICAL_HISTORY_SCHEMA;
    assert_eq!(schema.module_id(), "medical-history");
    let fields = schema.fields();
    assert_eq!(fields.len(), 75);

    let ids: BTreeSet<&str> = fields.iter().map(|f| f.id).collect();
    assert_eq!(ids.len(), 75, "all FieldMeta.id values must be unique");

    let api_paths: BTreeSet<&str> = fields.iter().map(|f| f.api_path).collect();
    assert_eq!(
        api_paths.len(),
        75,
        "all FieldMeta.api_path values must be unique"
    );

    let rec_targets: BTreeSet<&str> = schema.record_info_targets().into_iter().collect();
    let expected_rec: BTreeSet<&str> = RECORD_INFO_TARGETS.iter().copied().collect();
    assert_eq!(rec_targets.len(), 60);
    assert_eq!(rec_targets, expected_rec);
    assert_eq!(
        record_info_template(NORMAL)
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        expected_rec
    );

    let det_targets: BTreeSet<&str> = schema.patient_detail_targets().into_iter().collect();
    let expected_det: BTreeSet<&str> = PATIENT_DETAIL_TARGETS.iter().copied().collect();
    assert_eq!(det_targets.len(), 15);
    assert_eq!(det_targets, expected_det);
    assert_eq!(
        patient_detail_template()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        expected_det
    );

    let desc_fields: BTreeSet<&str> = fields
        .iter()
        .filter(|f| f.is_desc)
        .map(|f| f.api_path)
        .collect();
    let expected_desc: BTreeSet<&str> = DESC_FIELDS.iter().copied().collect();
    assert_eq!(desc_fields.len(), 20);
    assert_eq!(desc_fields, expected_desc);

    let money_fields: BTreeSet<&str> = fields
        .iter()
        .filter(|f| f.is_money)
        .map(|f| f.api_path)
        .collect();
    let expected_money: BTreeSet<&str> = MONEY_FIELDS.iter().copied().collect();
    assert_eq!(money_fields.len(), 21);
    assert_eq!(money_fields, expected_money);

    // Critical invariant: treatmentDirection is NOT one of the 20 *Desc fields,
    // yet defaults to NormalText ("Bình thường") with NORMAL template examples.
    let td = schema
        .field_by_id("recordInfo.treatmentDirection")
        .expect("treatmentDirection present in schema");
    assert_eq!(td.api_path, "treatmentDirection");
    assert_eq!(td.section, FieldSection::RecordInfo);
    assert!(!td.is_desc);
    assert_eq!(td.default_value, FieldDefault::NormalText);
    assert_eq!(td.default_value.to_json_value(NORMAL), json!(NORMAL));
    assert_eq!(td.examples, [ExampleVal::NORMAL, ExampleVal::NORMAL]);

    // Identifier field uses FieldSection::Identifier.
    let ident = schema
        .field_by_id("identifier.medicalIdentifierCode")
        .expect("medicalIdentifierCode present in schema");
    assert_eq!(ident.section, FieldSection::Identifier);
    assert!(is_valid_target(schema, "medicalIdentifierCode"));
    assert!(is_valid_target(schema, "treatmentDirection"));
}

#[test]
fn validate_payload_rejects_unknown_keys_and_never_leaks_pii() {
    let payload = default_payload(NORMAL);
    MEDICAL_HISTORY_SCHEMA.validate_payload(&payload).unwrap();

    // Unknown top-level key
    let mut bad_root = payload.clone();
    bad_root["secretRootKey"] = Value::String("Trần Văn B — 0123456789".to_string());
    let err_root = MEDICAL_HISTORY_SCHEMA
        .validate_payload(&bad_root)
        .unwrap_err();
    let detail_root = err_root
        .msg()
        .and_then(|m| m.detail.as_deref())
        .unwrap_or("");
    assert!(detail_root.contains("secretRootKey"));
    assert!(!detail_root.contains("Trần"));
    assert!(!detail_root.contains("0123456789"));

    // Unknown YAML default key propagated through builder::build
    let mut mapping =
        load_mapping_for_schema(&example_mapping_path(), None, &MEDICAL_HISTORY_SCHEMA).unwrap();
    mapping.defaults.medical_record_info.insert(
        "secret_patient_note".to_string(),
        Value::String("Nguyễn Văn A — HIV+".to_string()),
    );
    let base = builder::prepare_base(&mapping);
    let empty_row = RowResult {
        row_index: 2,
        raw: IndexMap::new(),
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

    // Invalid type on diagnosesDischargeList must not leak the offending PII string
    let mut bad_typed = default_payload(NORMAL);
    bad_typed["medicalRecordInfo"]["diagnosesDischargeList"] =
        Value::String("Patient Secret Diagnosis 12345".to_string());
    let err2 = builder::validate_payload(&bad_typed).unwrap_err();
    let detail2 = err2.msg().and_then(|m| m.detail.as_deref()).unwrap_or("");
    assert!(detail2.contains("medicalRecordInfo.diagnosesDischargeList"));
    assert!(!detail2.contains("Patient Secret"));
    assert!(!detail2.contains("12345"));
}

#[test]
fn create_sample_coercion_matches_parity_fixture() {
    let mapping =
        load_mapping_for_schema(&example_mapping_path(), None, &MEDICAL_HISTORY_SCHEMA).unwrap();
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
        .map(|row| row_result_to_parity_json(&coerce_row(row, &mapping, &MEDICAL_HISTORY_SCHEMA)))
        .collect();

    let expected_text = fs::read_to_string(parity_dir().join("coerced_create.json")).unwrap();
    let expected: Vec<Value> = serde_json::from_str(&expected_text).unwrap();

    assert_eq!(actual.len(), expected.len());
    for (act, exp) in actual.iter().zip(expected.iter()) {
        assert_eq!(act, exp);
    }
}

#[test]
fn create_payloads_match_parity_fixture_byte_for_byte() {
    let mapping =
        load_mapping_for_schema(&example_mapping_path(), None, &MEDICAL_HISTORY_SCHEMA).unwrap();
    let base = builder::prepare_base(&mapping);
    let rows =
        read_rows::<fn(Msg)>(&parity_dir().join("create_sample.xlsx"), &mapping, None).unwrap();

    let profile = ProfileData {
        display_name: String::new(),
        username: "test_27084_u".to_string(),
        healthfacilities_id: Some("27084".to_string()),
        captured_at: 0.0,
        ..Default::default()
    };

    let expected_text = fs::read_to_string(parity_dir().join("payloads_create.json")).unwrap();
    let expected: Vec<Value> = serde_json::from_str(&expected_text).unwrap();

    let mut actual: Vec<Value> = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        let coerced = coerce_row(row, &mapping, &MEDICAL_HISTORY_SCHEMA);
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
fn update_payload_matches_parity_fixture_byte_for_byte() {
    let mapping = load_mapping_for_schema(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
        &MEDICAL_HISTORY_SCHEMA,
    )
    .unwrap();
    assert!(builder::validate_targets(&mapping).is_empty());

    let rows =
        read_rows::<fn(Msg)>(&parity_dir().join("update_sample.xlsx"), &mapping, None).unwrap();
    assert!(!rows.is_empty());

    let row2 = coerce_row(&rows[0], &mapping, &MEDICAL_HISTORY_SCHEMA);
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
        ..Default::default()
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
    let merged = load_mapping_for_schema(
        &example_mapping_path(),
        Some(&example_update_overlay_path()),
        &MEDICAL_HISTORY_SCHEMA,
    )
    .unwrap();
    let del_mapping = filter_delete_mapping(&merged).unwrap();
    let del_cols: Vec<&str> = del_mapping.columns.keys().map(String::as_str).collect();
    assert_eq!(del_cols, vec!["Mã định danh", "Mã hồ sơ"]);

    let rows =
        read_rows::<fn(Msg)>(&parity_dir().join("delete_sample.xlsx"), &del_mapping, None).unwrap();
    assert!(!rows.is_empty());

    for row in &rows {
        let res = coerce_row(row, &del_mapping, &MEDICAL_HISTORY_SCHEMA);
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
fn generated_templates_round_trip_cleanly_using_medical_history_schema() {
    const EXPECTED_COLUMNS_52: [&str; 52] = [
        // 1. THÔNG TIN HÀNH CHÍNH (A–F, 6 cols)
        "STT",
        "Họ và tên",
        "Ngày tháng năm sinh",
        "Giới tính",
        "Mã định danh",
        "Mã đối tượng khám",
        // 2. KHÁM THỂ LỰC (G–P, 10 cols)
        "Cân nặng",
        "Chiều cao",
        "BMI",
        "Mạch",
        "HA tối đa",
        "HA tối thiểu",
        "Vòng ngực",
        "Vòng bụng",
        "Nhiệt độ",
        "Nhịp thở",
        // 3. KHÁM LÂM SÀNG (Q–AS, 29 cols)
        "Ngày khám",
        "Giờ kết thúc",
        "Mã hình thức khám",
        "Lý do khám",
        "Bệnh sử",
        "Toàn thân khác",
        "Da niêm mạc",
        "Tim mạch",
        "Hô hấp",
        "Tiêu hoá",
        "Thận, tiết niệu",
        "Nội tiết",
        "Cơ xương khớp",
        "Tâm thần - Thần kinh",
        "Bệnh máu",
        "Ngoại khoa",
        "Mắt phải (không kính)",
        "Mắt trái (không kính)",
        "Mắt phải (kính)",
        "Mắt trái (kính)",
        "Mắt",
        "Tai mũi họng",
        "Răng hàm mặt",
        "Da liễu",
        "Sản phụ khoa",
        "Dinh dưỡng",
        "Vận động",
        "Đánh giá phát triển thể chất",
        "Cơ quan khác",
        // 4. KẾT LUẬN (AT–AZ, 7 cols)
        "Chẩn đoán",
        "Bệnh kèm theo",
        "Bệnh theo dõi",
        "Tư vấn điều trị",
        "Mã kết quả khám",
        "Mã tình trạng ra viện",
        "Bác sĩ",
    ];

    let extra_ctx = MEDICAL_HISTORY_SCHEMA.template_extra_columns(true);
    assert_eq!(extra_ctx.len(), 4);
    assert_eq!(extra_ctx[0].kind, ExtraColumnKind::AutoSequence);
    assert!(
        MEDICAL_HISTORY_SCHEMA
            .template_extra_columns(false)
            .is_empty()
    );
    assert_eq!(
        MEDICAL_HISTORY_SCHEMA.template_section_for("medicalRecordId"),
        TemplateSection::AdminInfo
    );
    assert_eq!(
        MEDICAL_HISTORY_SCHEMA.template_column_width("medicalRecordId"),
        Some(18.0)
    );

    let dir = tempdir().unwrap();
    let base_mapping =
        load_mapping_for_schema(&example_mapping_path(), None, &MEDICAL_HISTORY_SCHEMA).unwrap();
    let update_mapping = filter_update_mapping(
        &load_mapping_for_schema(
            &example_mapping_path(),
            Some(&example_update_overlay_path()),
            &MEDICAL_HISTORY_SCHEMA,
        )
        .unwrap(),
    )
    .unwrap();
    let delete_mapping = filter_delete_mapping(&update_mapping).unwrap();

    let create_xlsx = dir.path().join("create_tpl.xlsx");
    make_template(
        &MEDICAL_HISTORY_SCHEMA,
        &base_mapping,
        TemplateMode::Create,
        &create_xlsx,
        true,
        true,
    )
    .unwrap();
    let mut create_warnings = Vec::new();
    let create_rows = read_rows(
        &create_xlsx,
        &base_mapping,
        Some(|m| create_warnings.push(m)),
    )
    .unwrap();
    assert!(
        create_warnings.is_empty(),
        "unexpected create template warnings: {create_warnings:?}"
    );
    assert_eq!(create_rows.len(), 2);
    assert_eq!(create_rows[0].row_index, 4);
    assert_eq!(create_rows[1].row_index, 5);
    let create_headers: Vec<&str> = create_rows[0].headers.iter().map(String::as_str).collect();
    assert_eq!(create_headers, EXPECTED_COLUMNS_52);
    assert_eq!(create_rows[0].cell_str("STT"), Some("1"));
    assert_eq!(create_rows[1].cell_str("STT"), Some("2"));
    for row in &create_rows {
        let res = coerce_row(row, &base_mapping, &MEDICAL_HISTORY_SCHEMA);
        assert!(
            res.ok(),
            "create row {} failed: {:?}",
            row.row_index,
            res.errors
        );
        assert!(res.values.get("bmi").and_then(Value::as_str).is_some());
    }

    let update_xlsx = dir.path().join("update_tpl.xlsx");
    make_template(
        &MEDICAL_HISTORY_SCHEMA,
        &update_mapping,
        TemplateMode::Update,
        &update_xlsx,
        true,
        true,
    )
    .unwrap();
    let mut update_warnings = Vec::new();
    let update_rows = read_rows(
        &update_xlsx,
        &update_mapping,
        Some(|m| update_warnings.push(m)),
    )
    .unwrap();
    assert!(
        update_warnings.is_empty(),
        "unexpected update template warnings: {update_warnings:?}"
    );
    assert_eq!(update_rows.len(), 2);
    assert_eq!(update_rows[0].row_index, 4);
    assert_eq!(update_rows[1].row_index, 5);
    let update_headers: Vec<&str> = update_rows[0].headers.iter().map(String::as_str).collect();
    assert_eq!(update_headers.len(), 53);
    // "Mã hồ sơ" must sit immediately after "Mã định danh" inside AdminInfo (first 7 columns).
    assert_eq!(
        &update_headers[..7],
        &[
            "STT",
            "Họ và tên",
            "Ngày tháng năm sinh",
            "Giới tính",
            "Mã định danh",
            "Mã hồ sơ",
            "Mã đối tượng khám",
        ]
    );
    assert_eq!(&update_headers[7..], &EXPECTED_COLUMNS_52[6..]);
    for row in &update_rows {
        let res = coerce_row(row, &update_mapping, &MEDICAL_HISTORY_SCHEMA);
        assert!(
            res.ok(),
            "update row {} failed: {:?}",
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

    let delete_xlsx = dir.path().join("delete_tpl.xlsx");
    make_template(
        &MEDICAL_HISTORY_SCHEMA,
        &delete_mapping,
        TemplateMode::Delete,
        &delete_xlsx,
        true,
        true,
    )
    .unwrap();
    let mut delete_warnings = Vec::new();
    let delete_rows = read_rows(
        &delete_xlsx,
        &delete_mapping,
        Some(|m| delete_warnings.push(m)),
    )
    .unwrap();
    assert!(
        delete_warnings.is_empty(),
        "unexpected delete template warnings: {delete_warnings:?}"
    );
    assert_eq!(delete_rows.len(), 2);
    assert_eq!(delete_rows[0].row_index, 4);
    assert_eq!(delete_rows[1].row_index, 5);
    assert_eq!(
        delete_rows[0].headers,
        vec!["Mã định danh".to_string(), "Mã hồ sơ".to_string()]
    );
    for row in &delete_rows {
        let res = coerce_row(row, &delete_mapping, &MEDICAL_HISTORY_SCHEMA);
        assert!(
            res.ok(),
            "delete row {} failed: {:?}",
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
