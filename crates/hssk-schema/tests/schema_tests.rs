//! Integration tests for `hssk-schema` using a self-contained test `RecordSchema` fixture.

use std::collections::{BTreeMap, HashSet};
use std::fs;

use calamine::{Data, Reader, open_workbook_auto};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use indexmap::IndexMap;
use serde_json::{Value, json};
use tempfile::tempdir;

use hssk_platform::errors::HsskError;
use hssk_platform::events::{Language, MessageCode, Msg, render_en};
use hssk_schema::excel::coerce::{RowResult, coerce_cells, coerce_row};
use hssk_schema::excel::export_writer::{ExportFormat, ExportWriter, write_export};
use hssk_schema::excel::failed_rows::{
    ERROR_COLUMN_HEADER, FailedRowEntry, write_failed_rows_in_dir,
};
use hssk_schema::excel::reader::{
    CellValue, RawRow, STANDARD_DISPLAY_COLUMNS, check_headers, make_dedup_key, read_rows,
};
use hssk_schema::excel::template::{TemplateMode, make_template};
use hssk_schema::mapping::{
    SearchSpec, filter_delete_mapping, filter_update_mapping, load_mapping_for_schema,
    load_mapping_or_default, merge_overlay_yaml, parse_mapping_for_schema, parse_mapping_str,
    save_record_defaults_for_schema, seed_default_mapping, validate_mapping,
};
use hssk_schema::schema::{
    ExampleVal, ExportSource, FieldDefault, FieldGroup, FieldKind, FieldMeta, FieldSection,
    RecordSchema, field_by_id_from_fields, patient_detail_targets_from_fields,
    record_info_targets_from_fields, validate_payload_against_schema,
};

const TEST_FIELDS: [FieldMeta; 13] = [
    FieldMeta {
        id: "identifier.medicalIdentifierCode",
        api_path: "medicalIdentifierCode",
        section: FieldSection::Identifier,
        group: FieldGroup::PatientId,
        kind: FieldKind::String,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Mã định danh",
        label_en: "Identifier",
        hint_vi: "CCCD hoặc số thẻ BHYT",
        range_label_vi: "",
        examples: [
            ExampleVal::str("027148003240"),
            ExampleVal::str("2720551044"),
        ],
    },
    FieldMeta {
        id: "recordInfo.medicalRecordId",
        api_path: "medicalRecordId",
        section: FieldSection::RecordInfo,
        group: FieldGroup::PatientId,
        kind: FieldKind::Integer,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Mã hồ sơ",
        label_en: "Record ID",
        hint_vi: "Mã hồ sơ hệ thống",
        range_label_vi: "",
        examples: [ExampleVal::int(388261169), ExampleVal::int(388261170)],
    },
    FieldMeta {
        id: "recordInfo.examinationDate",
        api_path: "examinationDate",
        section: FieldSection::RecordInfo,
        group: FieldGroup::VisitInfo,
        kind: FieldKind::Date,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::ListSummary,
        label_vi: "Ngày khám",
        label_en: "Exam Date",
        hint_vi: "Ngày khám dd/mm/yyyy",
        range_label_vi: "",
        examples: [
            ExampleVal::datetime(2026, 6, 17, 7, 0, 0),
            ExampleVal::datetime(2026, 6, 17, 7, 30, 0),
        ],
    },
    FieldMeta {
        id: "recordInfo.finishExaminationDate",
        api_path: "finishExaminationDate",
        section: FieldSection::RecordInfo,
        group: FieldGroup::VisitInfo,
        kind: FieldKind::Date,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Giờ kết thúc",
        label_en: "Finish Date",
        hint_vi: "Phải sau Ngày khám",
        range_label_vi: "",
        examples: [
            ExampleVal::datetime(2026, 6, 17, 8, 30, 0),
            ExampleVal::datetime(2026, 6, 17, 9, 0, 0),
        ],
    },
    FieldMeta {
        id: "recordInfo.heartDesc",
        api_path: "heartDesc",
        section: FieldSection::RecordInfo,
        group: FieldGroup::OrganSystems,
        kind: FieldKind::String,
        default_value: FieldDefault::NormalText,
        is_desc: true,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Tim mạch",
        label_en: "Heart",
        hint_vi: "Để trống = Bình thường",
        range_label_vi: "",
        examples: [ExampleVal::NORMAL, ExampleVal::NORMAL],
    },
    FieldMeta {
        id: "recordInfo.treatmentDirection",
        api_path: "treatmentDirection",
        section: FieldSection::RecordInfo,
        group: FieldGroup::Diagnosis,
        kind: FieldKind::String,
        default_value: FieldDefault::NormalText,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Tư vấn điều trị",
        label_en: "Treatment Direction",
        hint_vi: "Để trống = Bình thường",
        range_label_vi: "",
        examples: [ExampleVal::NORMAL, ExampleVal::NORMAL],
    },
    FieldMeta {
        id: "recordInfo.isUrgent",
        api_path: "isUrgent",
        section: FieldSection::RecordInfo,
        group: FieldGroup::VisitInfo,
        kind: FieldKind::Boolean,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Khám khẩn",
        label_en: "Urgent",
        hint_vi: "Có / Không",
        range_label_vi: "",
        examples: [ExampleVal::str("Không"), ExampleVal::str("Có")],
    },
    FieldMeta {
        id: "recordInfo.examinalMoney",
        api_path: "examinalMoney",
        section: FieldSection::RecordInfo,
        group: FieldGroup::Costs,
        kind: FieldKind::Money,
        default_value: FieldDefault::ZeroInt,
        is_desc: false,
        is_money: true,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Tiền khám",
        label_en: "Exam Fee",
        hint_vi: "VNĐ",
        range_label_vi: "",
        examples: [ExampleVal::int(150000), ExampleVal::int(200000)],
    },
    FieldMeta {
        id: "patientDetail.pulse",
        api_path: "pulse",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Integer,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: Some((30.0, 220.0)),
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Mạch",
        label_en: "Pulse",
        hint_vi: "lần/phút",
        range_label_vi: "Mạch (lần/phút)",
        examples: [ExampleVal::int(80), ExampleVal::int(78)],
    },
    FieldMeta {
        id: "patientDetail.temperature",
        api_path: "temperature",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Float,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: Some((34.0, 43.0)),
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Nhiệt độ",
        label_en: "Temperature",
        hint_vi: "°C",
        range_label_vi: "Nhiệt độ (°C)",
        examples: [ExampleVal::float(36.8), ExampleVal::float(37.0)],
    },
    FieldMeta {
        id: "patientDetail.weight",
        api_path: "weight",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Float,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: Some((1.0, 300.0)),
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Cân nặng",
        label_en: "Weight",
        hint_vi: "kg",
        range_label_vi: "Cân nặng (kg)",
        examples: [ExampleVal::int(60), ExampleVal::int(55)],
    },
    FieldMeta {
        id: "patientDetail.height",
        api_path: "height",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Float,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: Some((30.0, 230.0)),
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "Chiều cao",
        label_en: "Height",
        hint_vi: "cm",
        range_label_vi: "Chiều cao (cm)",
        examples: [ExampleVal::int(165), ExampleVal::int(160)],
    },
    FieldMeta {
        id: "patientDetail.bmi",
        api_path: "bmi",
        section: FieldSection::PatientDetail,
        group: FieldGroup::Vitals,
        kind: FieldKind::Float,
        default_value: FieldDefault::None,
        is_desc: false,
        is_money: false,
        soft_range: None,
        export_source: ExportSource::RequiresDetailFetch,
        label_vi: "BMI",
        label_en: "BMI",
        hint_vi: "Tự tính từ cân nặng & chiều cao",
        range_label_vi: "",
        examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
    },
];

struct TestRecordSchema;

impl RecordSchema for TestRecordSchema {
    fn module_id(&self) -> &'static str {
        "test-module"
    }

    fn fields(&self) -> &'static [FieldMeta] {
        &TEST_FIELDS
    }

    fn record_info_targets(&self) -> HashSet<&'static str> {
        record_info_targets_from_fields(&TEST_FIELDS)
    }

    fn patient_detail_targets(&self) -> HashSet<&'static str> {
        patient_detail_targets_from_fields(&TEST_FIELDS)
    }

    fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
        field_by_id_from_fields(&TEST_FIELDS, id)
    }

    fn validate_payload(&self, payload: &Value) -> Result<(), HsskError> {
        validate_payload_against_schema(self, payload)
    }
}

const TEST_BASE_MAPPING_YAML: &str = r#"# Test module mapping
sheet: null
header_row: 1

identifier:
  column: "Mã định danh"

columns:
  "Mã định danh": { target: medicalIdentifierCode, type: str, required: true }
  "Ngày khám": { target: examinationDate, type: datetime, out_format: "%d/%m/%Y %H:%M:%S", default_time: "07:00:00", required: true }
  "Giờ kết thúc": { target: finishExaminationDate, type: datetime, out_format: "%d/%m/%Y %H:%M:%S", default_time: "08:00:00", required: true }
  "Tim mạch": { target: heartDesc, type: str }
  "Tư vấn điều trị": { target: treatmentDirection, type: str }
  "Khám khẩn": { target: isUrgent, type: bool }
  "Tiền khám": { target: examinalMoney, type: money }
  "Mạch": { target: pulse, type: int }
  "Nhiệt độ": { target: temperature, type: float }
  "Cân nặng": { target: weight, type: str_num }
  "Chiều cao": { target: height, type: str_num }
  "BMI": { target: bmi, type: str_num }

computed:
  bmi:
    from: [weight, height]
    only_if_missing: true
    round: 2

search:
  profileStatus: "1"
  page: 1
  size: 20
  multi_match: skip

defaults:
  normal_desc_value: "Bình thường"
  medicalRecordInfo:
    heartDesc: "Bình thường"
    treatmentDirection: "Bình thường"
  medicalPatientDetailInfo: {}
"#;

const TEST_UPDATE_OVERLAY_YAML: &str = r#"
columns:
  "Mã hồ sơ": { target: medicalRecordId, type: int, required: true }
"#;

#[test]
fn coercion_handles_vn_decimals_dates_money_booleans_and_soft_ranges() {
    let schema = TestRecordSchema;
    let mapping = parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "test").unwrap();

    // 1. Valid row with VN decimal, date-only + default_time, ISO finish date, money with VND, bool "Có"
    let mut raw = IndexMap::new();
    raw.insert(
        "Mã định danh".to_string(),
        CellValue::String("027148003240".into()),
    );
    raw.insert(
        "Ngày khám".to_string(),
        CellValue::String("17/06/2026".into()),
    );
    raw.insert(
        "Giờ kết thúc".to_string(),
        CellValue::String("2026-06-17T08:30:00Z".into()),
    );
    raw.insert("Khám khẩn".to_string(), CellValue::String("Có".into()));
    raw.insert(
        "Tiền khám".to_string(),
        CellValue::String("1.500.000 VNĐ".into()),
    );
    raw.insert("Mạch".to_string(), CellValue::Int(250)); // out of soft range 30..220
    raw.insert("Nhiệt độ".to_string(), CellValue::String("36,8".into()));
    raw.insert("Cân nặng".to_string(), CellValue::String("60,5".into()));
    raw.insert("Chiều cao".to_string(), CellValue::Int(165));

    let row = RawRow::new(2, raw.keys().cloned().collect(), raw);
    assert_eq!(row.dedup_key(&mapping), "027148003240|17/06/2026");

    let res = coerce_row(&row, &mapping, &schema);
    assert!(res.ok(), "unexpected errors: {:?}", res.errors);
    assert_eq!(
        res.values.get("examinationDate"),
        Some(&json!("17/06/2026 07:00:00"))
    );
    assert_eq!(
        res.values.get("finishExaminationDate"),
        Some(&json!("17/06/2026 08:30:00"))
    );
    assert_eq!(res.values.get("isUrgent"), Some(&json!(true)));
    assert_eq!(res.values.get("examinalMoney"), Some(&json!(1500000)));
    assert_eq!(res.values.get("temperature"), Some(&json!(36.8)));
    assert_eq!(res.values.get("weight"), Some(&json!("60.5")));
    assert_eq!(res.values.get("bmi"), Some(&json!("22.22")));
    assert_eq!(res.warnings.len(), 1);
    assert_eq!(res.warnings[0].code, MessageCode::CoerceRange);
    assert_eq!(
        render_en(&res.warnings[0]),
        "pulse=250 outside expected range 30–220"
    );

    // 2. Excel serial date + VN thousands with decimal + finish < start date error + bad bool
    let mut raw2 = IndexMap::new();
    raw2.insert(
        "Mã định danh".to_string(),
        CellValue::String("A|B\\C".into()),
    );
    // Excel serial 46190.0 == 2026-06-17
    raw2.insert("Ngày khám".to_string(), CellValue::Float(46190.5)); // 12:00:00
    raw2.insert(
        "Giờ kết thúc".to_string(),
        CellValue::DateTime(NaiveDateTime::new(
            NaiveDate::from_ymd_opt(2026, 6, 17).unwrap(),
            NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
        )),
    );
    raw2.insert("Khám khẩn".to_string(), CellValue::String("maybe".into()));
    raw2.insert("Tiền khám".to_string(), CellValue::String("1.234,5".into()));
    let row2 = RawRow::new(3, raw2.keys().cloned().collect(), raw2);
    let res2 = coerce_row(&row2, &mapping, &schema);
    assert!(!res2.ok());
    assert_eq!(
        res2.values.get("examinationDate"),
        Some(&json!("17/06/2026 12:00:00"))
    );
    assert_eq!(res2.values.get("examinalMoney"), Some(&json!(1234.5)));
    assert_eq!(res2.dedup_key(), r"A\|B\\C|17/06/2026 12:00:00");
    assert!(
        res2.errors
            .iter()
            .any(|e| e.code == MessageCode::CoerceCannotParse)
    );
    assert!(
        res2.errors
            .iter()
            .any(|e| e.code == MessageCode::CoerceDateBefore)
    );
}

#[test]
fn mapping_loading_validation_overlay_filtering_and_defaults_save() {
    let dir = tempdir().unwrap();
    let schema = TestRecordSchema;
    let base_path = dir.path().join("mapping.yaml");
    let overlay_path = dir.path().join("mapping.update.yaml");

    assert!(seed_default_mapping(&base_path, TEST_BASE_MAPPING_YAML).unwrap());
    assert!(!seed_default_mapping(&base_path, "should not overwrite").unwrap());
    fs::write(&overlay_path, TEST_UPDATE_OVERLAY_YAML).unwrap();

    let base_cfg = load_mapping_for_schema(&base_path, None, &schema).unwrap();
    assert_eq!(
        base_cfg.columns.keys().next().map(String::as_str),
        Some("Mã định danh")
    );
    assert!(filter_update_mapping(&base_cfg).is_err());
    assert!(filter_delete_mapping(&base_cfg).is_err());

    let merged = load_mapping_or_default(
        Some(&base_path),
        Some(&overlay_path),
        TEST_BASE_MAPPING_YAML,
        Some(TEST_UPDATE_OVERLAY_YAML),
        &schema,
    )
    .unwrap();
    assert_eq!(merged.columns.len(), base_cfg.columns.len() + 1);
    assert_eq!(
        merged.columns.keys().last().map(String::as_str),
        Some("Mã hồ sơ")
    );

    let via_merge = merge_overlay_yaml(&base_cfg, TEST_UPDATE_OVERLAY_YAML).unwrap();
    assert_eq!(via_merge.columns, merged.columns);

    let update_cfg = filter_update_mapping(&merged).unwrap();
    assert_eq!(update_cfg.columns.len(), merged.columns.len());

    let delete_cfg = filter_delete_mapping(&merged).unwrap();
    let del_cols: Vec<&str> = delete_cfg.columns.keys().map(String::as_str).collect();
    assert_eq!(del_cols, vec!["Mã định danh", "Mã hồ sơ"]);

    // Reject unknown column target and unknown default key against schema
    let bad_col_yaml = TEST_BASE_MAPPING_YAML.replace("heartDesc", "nonExistentTarget");
    assert!(parse_mapping_for_schema(&bad_col_yaml, None, &schema, "bad").is_err());

    let mut bad_cfg = base_cfg.clone();
    bad_cfg
        .defaults
        .medical_record_info
        .insert("typoDefaultKey".into(), json!("x"));
    assert!(validate_mapping(&bad_cfg, &schema).is_err());

    // Lossless save_record_defaults_for_schema preserves comments and column order
    let mut rec = base_cfg.defaults.medical_record_info.clone();
    rec.insert("treatmentDirection".into(), json!("Theo dõi thêm"));
    save_record_defaults_for_schema(&base_path, &rec, "Không bất thường", &schema).unwrap();

    let updated_text = fs::read_to_string(&base_path).unwrap();
    assert!(updated_text.contains("# Test module mapping"));
    let reloaded = load_mapping_for_schema(&base_path, None, &schema).unwrap();
    assert_eq!(reloaded.defaults.normal_desc_value, "Không bất thường");
    assert_eq!(
        reloaded
            .defaults
            .medical_record_info
            .get("treatmentDirection"),
        Some(&json!("Theo dõi thêm"))
    );
    assert_eq!(
        reloaded.columns.keys().collect::<Vec<_>>(),
        base_cfg.columns.keys().collect::<Vec<_>>()
    );
}

#[test]
fn template_generation_round_trip_create_update_delete() {
    let dir = tempdir().unwrap();
    let schema = TestRecordSchema;
    let create_mapping =
        parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "create").unwrap();
    let update_mapping = parse_mapping_for_schema(
        TEST_BASE_MAPPING_YAML,
        Some(TEST_UPDATE_OVERLAY_YAML),
        &schema,
        "update",
    )
    .unwrap();
    let delete_mapping = filter_delete_mapping(&update_mapping).unwrap();

    // 1. Create with examples + protection
    let create_path = dir.path().join("create_tpl.xlsx");
    make_template(
        &schema,
        &create_mapping,
        TemplateMode::Create,
        &create_path,
        true,
        true,
    )
    .unwrap();
    let create_rows = read_rows::<fn(Msg)>(&create_path, &create_mapping, None).unwrap();
    assert_eq!(create_rows.len(), 2);
    assert_eq!(create_rows[0].row_index, 4);
    assert_eq!(create_rows[1].row_index, 5);
    for row in &create_rows {
        let res = coerce_row(row, &create_mapping, &schema);
        assert!(res.ok(), "create example row failed: {:?}", res.errors);
        assert!(res.values.contains_key("bmi"));
    }

    // Verify 3-row header structure + "Hướng dẫn" guide sheet
    let mut wb = open_workbook_auto(&create_path).unwrap();
    assert!(wb.sheet_names().contains(&"Hướng dẫn".to_string()));
    let create_range = wb.worksheet_range("Dữ liệu").unwrap();
    let mut create_raw_rows = create_range.rows();
    let r1_banners: Vec<String> = create_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        r1_banners,
        vec![
            "THÔNG TIN HÀNH CHÍNH",
            "KHÁM THỂ LỰC",
            "KHÁM LÂM SÀNG",
            "KẾT LUẬN"
        ]
    );
    let r2_headers: Vec<String> = create_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(r2_headers.len(), 12);
    assert_eq!(r2_headers[0], "Mã định danh");
    let r3_hints: Vec<String> = create_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(r3_hints.len(), 12);
    assert!(r3_hints.iter().all(|h| !h.trim().is_empty()));

    // 2. Create without examples -> 0 data rows
    let empty_path = dir.path().join("create_empty.xlsx");
    make_template(
        &schema,
        &create_mapping,
        TemplateMode::Create,
        &empty_path,
        false,
        false,
    )
    .unwrap();
    let empty_rows = read_rows::<fn(Msg)>(&empty_path, &create_mapping, None).unwrap();
    assert!(empty_rows.is_empty());

    // 3. Update with examples + protection
    let update_path = dir.path().join("update_tpl.xlsx");
    make_template(
        &schema,
        &update_mapping,
        TemplateMode::Update,
        &update_path,
        true,
        true,
    )
    .unwrap();
    let update_rows = read_rows::<fn(Msg)>(&update_path, &update_mapping, None).unwrap();
    assert_eq!(update_rows.len(), 2);
    assert_eq!(update_rows[0].row_index, 4);
    assert_eq!(update_rows[1].row_index, 5);
    for row in &update_rows {
        let res = coerce_row(row, &update_mapping, &schema);
        assert!(res.ok(), "update example row failed: {:?}", res.errors);
        assert!(
            res.values
                .get("medicalRecordId")
                .and_then(Value::as_i64)
                .is_some()
        );
    }
    let mut upd_wb = open_workbook_auto(&update_path).unwrap();
    let upd_range = upd_wb.worksheet_range("Dữ liệu").unwrap();
    let mut upd_raw_rows = upd_range.rows();
    let upd_r1: Vec<String> = upd_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        upd_r1,
        vec![
            "THÔNG TIN HÀNH CHÍNH",
            "KHÁM THỂ LỰC",
            "KHÁM LÂM SÀNG",
            "KẾT LUẬN"
        ]
    );
    let upd_r2: Vec<String> = upd_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(&upd_r2[..2], &["Mã định danh", "Mã hồ sơ"]);

    // 4. Delete with examples + protection
    let delete_path = dir.path().join("delete_tpl.xlsx");
    make_template(
        &schema,
        &update_mapping,
        TemplateMode::Delete,
        &delete_path,
        true,
        true,
    )
    .unwrap();
    let delete_rows = read_rows::<fn(Msg)>(&delete_path, &delete_mapping, None).unwrap();
    assert_eq!(delete_rows.len(), 2);
    assert_eq!(delete_rows[0].row_index, 4);
    assert_eq!(delete_rows[1].row_index, 5);
    for row in &delete_rows {
        let res = coerce_row(row, &delete_mapping, &schema);
        assert!(res.ok(), "delete example row failed: {:?}", res.errors);
        assert!(res.identifier().is_some());
        assert!(
            res.values
                .get("medicalRecordId")
                .and_then(Value::as_i64)
                .is_some()
        );
    }
    let mut del_wb = open_workbook_auto(&delete_path).unwrap();
    let del_range = del_wb.worksheet_range("Dữ liệu").unwrap();
    let mut del_raw_rows = del_range.rows();
    let del_r1: Vec<String> = del_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(del_r1, vec!["THÔNG TIN HÀNH CHÍNH"]);
    let del_r2: Vec<String> = del_raw_rows
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(del_r2, vec!["Mã định danh", "Mã hồ sơ"]);
}

#[test]
fn failed_rows_xlsx_preserves_only_failed_rows_and_adds_diagnostic_column() {
    let dir = tempdir().unwrap();

    // Empty failed list writes nothing
    assert!(write_failed_rows_in_dir(dir.path(), &[]).unwrap().is_none());

    let headers = vec![
        "Mã định danh".to_string(),
        "Mạch".to_string(),
        "Nhiệt độ".to_string(),
        "Ghi chú".to_string(),
    ];

    let mut row2_cells = IndexMap::new();
    row2_cells.insert(
        "Mã định danh".into(),
        CellValue::String("027148003240".into()),
    );
    row2_cells.insert("Mạch".into(), CellValue::String("abc".into()));
    row2_cells.insert("Nhiệt độ".into(), CellValue::Float(36.8));
    row2_cells.insert("Ghi chú".into(), CellValue::String("Khám lần 1".into()));
    let raw_row2 = RawRow::new(2, headers.clone(), row2_cells);

    // Row 3 succeeded (excluded from failed_rows)
    // Row 4 failed
    let mut row4_cells = IndexMap::new();
    row4_cells.insert(
        "Mã định danh".into(),
        CellValue::String("001099000111".into()),
    );
    row4_cells.insert("Mạch".into(), CellValue::Int(82));
    row4_cells.insert("Nhiệt độ".into(), CellValue::String("37,2".into()));
    row4_cells.insert("Ghi chú".into(), CellValue::Empty);
    let raw_row4 = RawRow::new(4, headers, row4_cells);

    let failed = vec![
        FailedRowEntry {
            raw_row: &raw_row4,
            diagnostic: "Không tìm thấy bệnh nhân".to_string(),
        },
        FailedRowEntry {
            raw_row: &raw_row2,
            diagnostic: "'Mạch': không đọc được giá trị 'abc'".to_string(),
        },
    ];

    let out = write_failed_rows_in_dir(dir.path(), &failed)
        .unwrap()
        .expect("failed_rows.xlsx should be written");
    assert_eq!(
        out.file_name().and_then(|n| n.to_str()),
        Some("failed_rows.xlsx")
    );

    let mut wb = open_workbook_auto(&out).unwrap();
    let sheet_name = wb.sheet_names().first().unwrap().clone();
    let range = wb.worksheet_range(&sheet_name).unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();

    // Header + 2 failed rows (row 2 and row 4 sorted by row_index)
    assert_eq!(rows.len(), 3);
    let header_strs: Vec<String> = rows[0].iter().map(|c| c.to_string()).collect();
    assert_eq!(
        header_strs,
        vec![
            "Mã định danh",
            "Mạch",
            "Nhiệt độ",
            "Ghi chú",
            ERROR_COLUMN_HEADER,
        ]
    );

    // Row 2 comes first (leading zero preserved!)
    assert_eq!(rows[1][0].to_string(), "027148003240");
    assert_eq!(rows[1][1].to_string(), "abc");
    assert_eq!(rows[1][2], Data::Float(36.8));
    assert_eq!(rows[1][3].to_string(), "Khám lần 1");
    assert_eq!(
        rows[1][4].to_string(),
        "'Mạch': không đọc được giá trị 'abc'"
    );

    // Row 4 comes second
    assert_eq!(rows[2][0].to_string(), "001099000111");
    assert_eq!(rows[2][1], Data::Float(82.0));
    assert_eq!(rows[2][2].to_string(), "37,2");
    assert_eq!(rows[2][3], Data::Empty);
    assert_eq!(rows[2][4].to_string(), "Không tìm thấy bệnh nhân");
}

#[test]
fn export_writer_streams_xlsx_and_csv_outputs() {
    let dir = tempdir().unwrap();
    let selected = vec![
        TEST_FIELDS[0],
        TEST_FIELDS[2],
        TEST_FIELDS[7],
        TEST_FIELDS[8],
    ];

    let mut r1 = BTreeMap::new();
    r1.insert(
        "identifier.medicalIdentifierCode".to_string(),
        json!("027148003240"),
    );
    r1.insert("examinationDate".to_string(), json!("17/06/2026 07:00:00"));
    r1.insert("examinalMoney".to_string(), json!(150000));
    r1.insert("pulse".to_string(), json!(80));

    let mut r2 = BTreeMap::new();
    r2.insert("medicalIdentifierCode".to_string(), json!("2720551044"));
    r2.insert("examinationDate".to_string(), json!("18/06/2026 08:00:00"));
    r2.insert("examinalMoney".to_string(), json!(200000));
    r2.insert("pulse".to_string(), json!(76));

    // 1. XLSX output (Vietnamese headers)
    let xlsx_path = dir.path().join("export.xlsx");
    write_export(
        &xlsx_path,
        ExportFormat::Xlsx,
        &selected,
        &[r1.clone(), r2.clone()],
        Language::Vi,
    )
    .unwrap();

    let mut wb = open_workbook_auto(&xlsx_path).unwrap();
    let sheet = wb.sheet_names().first().unwrap().clone();
    let range = wb.worksheet_range(&sheet).unwrap();
    let xrows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(xrows.len(), 3);
    assert_eq!(
        xrows[0].iter().map(|c| c.to_string()).collect::<Vec<_>>(),
        vec!["Mã định danh", "Ngày khám", "Tiền khám", "Mạch"]
    );
    assert_eq!(xrows[1][0].to_string(), "027148003240");
    assert_eq!(xrows[1][2], Data::Float(150000.0));
    assert_eq!(xrows[2][3], Data::Float(76.0));

    // 2. CSV streaming output (English headers, UTF-8 BOM + CRLF)
    let csv_path = dir.path().join("export.csv");
    let mut writer =
        ExportWriter::create(&csv_path, ExportFormat::Csv, selected, Language::En).unwrap();
    writer.write_row(&r1).unwrap();
    writer.write_row(&r2).unwrap();
    writer.finish().unwrap();

    let csv_bytes = fs::read(&csv_path).unwrap();
    assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));
    let csv_text = std::str::from_utf8(&csv_bytes[3..]).unwrap();
    assert!(csv_text.contains("\r\n"));
    let lines: Vec<&str> = csv_text.split("\r\n").filter(|l| !l.is_empty()).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0], "Identifier,Exam Date,Exam Fee,Pulse");
    assert_eq!(lines[1], "027148003240,17/06/2026 07:00:00,150000,80");
    assert_eq!(lines[2], "2720551044,18/06/2026 08:00:00,200000,76");
}

#[test]
fn validate_payload_against_schema_rejects_unknown_keys_without_leaking_pii() {
    let schema = TestRecordSchema;
    let payload = json!({
        "medicalRecordInfo": {
            "medicalIdentifierCode": "027148003240",
            "medicalRecordId": null,
            "examinationDate": "17/06/2026 07:00:00",
            "finishExaminationDate": "17/06/2026 08:00:00",
            "heartDesc": "Bình thường",
            "treatmentDirection": "Bình thường",
            "isUrgent": false,
            "examinalMoney": 150000,
            "secret_note": "Nguyễn Văn A — HIV+"
        },
        "medicalPatientDetailInfo": {
            "pulse": 80,
            "temperature": 36.8,
            "weight": 60.5,
            "height": 165,
            "bmi": 22.22
        },
        "serviceList": [],
        "drugList": []
    });

    let err = schema.validate_payload(&payload).unwrap_err();
    let detail = err.msg().and_then(|m| m.detail.as_deref()).unwrap_or("");
    assert!(detail.contains("medicalRecordInfo.secret_note"));
    assert!(!detail.contains("HIV"));
    assert!(!detail.contains("Nguyễn"));
    assert_eq!(make_dedup_key(Some("A"), Some("B")), "A|B");
}

#[test]
fn legacy_one_row_workbook_round_trips_via_read_rows() {
    let dir = tempdir().unwrap();
    let schema = TestRecordSchema;
    let mapping =
        parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "legacy").unwrap();

    let path = dir.path().join("legacy_one_row.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    let headers: Vec<&str> = mapping.columns.keys().map(String::as_str).collect();
    for (c, h) in headers.iter().enumerate() {
        ws.write_string(0, c as u16, *h).unwrap();
    }
    // Row 2: patient 1
    ws.write_string(1, 0, "027148003240").unwrap();
    ws.write_string(1, 1, "17/06/2026").unwrap();
    ws.write_string(1, 2, "17/06/2026 08:30:00").unwrap();
    ws.write_number(1, 7, 80.0).unwrap();
    ws.write_number(1, 9, 60.0).unwrap();
    ws.write_number(1, 10, 165.0).unwrap();

    // Row 3: patient 2
    ws.write_string(2, 0, "2720551044").unwrap();
    ws.write_string(2, 1, "18/06/2026").unwrap();
    ws.write_string(2, 2, "18/06/2026 09:00:00").unwrap();
    ws.write_number(2, 7, 76.0).unwrap();
    wb.save(&path).unwrap();

    let mut warnings = Vec::new();
    let rows = read_rows(&path, &mapping, Some(|m| warnings.push(m))).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].row_index, 2);
    assert_eq!(rows[1].row_index, 3);
    assert_eq!(rows[0].cell_str("Mã định danh"), Some("027148003240"));
    assert_eq!(rows[1].cell_str("Mã định danh"), Some("2720551044"));

    for row in &rows {
        let res = coerce_row(row, &mapping, &schema);
        assert!(
            res.ok(),
            "legacy row {} failed: {:?}",
            row.row_index,
            res.errors
        );
    }
}

#[test]
fn check_headers_ignores_standard_display_columns_while_warning_on_custom() {
    let schema = TestRecordSchema;
    let mapping = parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "hdrs").unwrap();

    let mut headers: Vec<String> = STANDARD_DISPLAY_COLUMNS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    headers.extend(mapping.columns.keys().cloned());

    assert!(check_headers(&headers, &mapping).is_empty());

    headers.push("Cột Tuỳ Chỉnh".to_string());
    let warnings = check_headers(&headers, &mapping);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].code, MessageCode::LogUnmappedColumns);
    assert!(render_en(&warnings[0]).contains("Cột Tuỳ Chỉnh"));
}

#[test]
fn template_and_failed_rows_xml_verify_arial_unlocked_no_zebra_no_comments_and_summary_sheet() {
    let dir = tempdir().unwrap();
    let schema = TestRecordSchema;
    let create_mapping =
        parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "create").unwrap();

    let tpl_path = dir.path().join("styled_template.xlsx");
    make_template(
        &schema,
        &create_mapping,
        TemplateMode::Create,
        &tpl_path,
        true,
        true,
    )
    .unwrap();

    let tpl_entries = read_xlsx_entries(&tpl_path);
    for name in tpl_entries.keys() {
        let lower = name.to_ascii_lowercase();
        assert!(
            !lower.contains("comments") && !lower.contains("vmldrawing"),
            "unexpected comment/VML entry in template: {name}"
        );
    }

    let tpl_styles = String::from_utf8(tpl_entries["xl/styles.xml"].clone()).unwrap();
    assert!(
        tpl_styles.contains("Arial"),
        "template styles must use Arial"
    );
    assert!(
        !tpl_styles.contains("Calibri"),
        "template styles must not contain Calibri: {tpl_styles}"
    );
    assert!(
        !tpl_styles.to_ascii_uppercase().contains("F4F7FA"),
        "template styles must not contain zebra fill F4F7FA"
    );
    assert!(
        tpl_styles.contains("locked=\"0\""),
        "protected template must unlock editable column/cell styles"
    );

    let tpl_sheet1 = String::from_utf8(tpl_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(
        !tpl_sheet1.contains("MOD(ROW(),2)"),
        "template sheet1 must not contain zebra MOD(ROW(),2) conditional formatting"
    );
    assert!(
        !tpl_sheet1.to_ascii_uppercase().contains("F4F7FA"),
        "template sheet1 must not contain F4F7FA"
    );
    assert!(
        tpl_sheet1.contains("sheetProtection"),
        "protected template must include sheetProtection"
    );

    // Failed rows workbook verification (Sheet 1 "Dữ liệu" + Sheet 2 "Tóm tắt lỗi")
    let headers = vec!["Mã định danh".to_string(), "Mạch".to_string()];
    let mut cells = IndexMap::new();
    cells.insert(
        "Mã định danh".into(),
        CellValue::String("027148003240".into()),
    );
    cells.insert("Mạch".into(), CellValue::String("bad".into()));
    let raw_row = RawRow::new(2, headers, cells);
    let failed = vec![FailedRowEntry {
        raw_row: &raw_row,
        diagnostic: "Mạch không hợp lệ".to_string(),
    }];

    let failed_path = write_failed_rows_in_dir(dir.path(), &failed)
        .unwrap()
        .expect("failed_rows.xlsx should be generated");

    let mut failed_wb = open_workbook_auto(&failed_path).unwrap();
    assert_eq!(failed_wb.sheet_names(), &["Dữ liệu", "Tóm tắt lỗi"]);
    let summary_range = failed_wb.worksheet_range("Tóm tắt lỗi").unwrap();
    let summary_text: String = summary_range
        .rows()
        .flat_map(|r| r.iter())
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        summary_text.contains("TỔNG HỢP DÒNG LỖI"),
        "Sheet 2 should contain summary title, got: {summary_text}"
    );
    assert!(
        summary_text.contains("Mạch không hợp lệ"),
        "Sheet 2 should contain diagnostic summary, got: {summary_text}"
    );

    let failed_entries = read_xlsx_entries(&failed_path);
    for name in failed_entries.keys() {
        let lower = name.to_ascii_lowercase();
        assert!(
            !lower.contains("comments") && !lower.contains("vmldrawing"),
            "unexpected comment/VML entry in failed_rows.xlsx: {name}"
        );
    }
    let failed_styles = String::from_utf8(failed_entries["xl/styles.xml"].clone()).unwrap();
    assert!(failed_styles.contains("Arial"));
    assert!(
        !failed_styles.contains("Calibri"),
        "failed_rows styles must not contain Calibri: {failed_styles}"
    );
    assert!(!failed_styles.to_ascii_uppercase().contains("F4F7FA"));

    let failed_sheet1 =
        String::from_utf8(failed_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(!failed_sheet1.contains("MOD(ROW(),2)"));
    assert!(!failed_sheet1.to_ascii_uppercase().contains("F4F7FA"));
}

#[test]
fn search_spec_allow_create_patient_defaults_false_and_parses_true() {
    assert!(!SearchSpec::default().allow_create_patient);

    // Backwards compatibility when allow_create_patient is omitted under deny_unknown_fields
    let base_cfg = parse_mapping_str(TEST_BASE_MAPPING_YAML, "base").unwrap();
    assert!(!base_cfg.search.allow_create_patient);

    let with_create = TEST_BASE_MAPPING_YAML.replace(
        "  multi_match: skip",
        "  multi_match: skip\n  allow_create_patient: true",
    );
    let parsed = parse_mapping_str(&with_create, "with_create").unwrap();
    assert!(parsed.search.allow_create_patient);
}

#[test]
fn row_result_identifier_falls_back_to_citizen_identification() {
    let mut values = BTreeMap::new();
    values.insert("citizenIdentification".to_string(), json!("001099000111"));
    let fallback_only = RowResult {
        row_index: 2,
        raw: IndexMap::new(),
        values,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    assert_eq!(fallback_only.identifier().as_deref(), Some("001099000111"));

    let mut both_values = BTreeMap::new();
    both_values.insert("medicalIdentifierCode".to_string(), json!("027148003240"));
    both_values.insert("citizenIdentification".to_string(), json!("001099000111"));
    let prefers_med_id = RowResult {
        row_index: 3,
        raw: IndexMap::new(),
        values: both_values,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    assert_eq!(prefers_med_id.identifier().as_deref(), Some("027148003240"));
}

#[test]
fn compute_bmi_skips_zero_weight_or_height() {
    let schema = TestRecordSchema;
    let mapping = parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "bmi").unwrap();

    let mut zero_weight = IndexMap::new();
    zero_weight.insert(
        "Mã định danh".to_string(),
        CellValue::String("027148003240".into()),
    );
    zero_weight.insert(
        "Ngày khám".to_string(),
        CellValue::String("17/06/2026".into()),
    );
    zero_weight.insert(
        "Giờ kết thúc".to_string(),
        CellValue::String("17/06/2026 08:30:00".into()),
    );
    zero_weight.insert("Cân nặng".to_string(), CellValue::Int(0));
    zero_weight.insert("Chiều cao".to_string(), CellValue::Int(165));

    let res_w0 = coerce_cells(&zero_weight, 2, &mapping, &schema);
    assert!(res_w0.ok(), "unexpected errors: {:?}", res_w0.errors);
    assert!(
        !res_w0.values.contains_key("bmi"),
        "zero weight must not produce bmi, got: {:?}",
        res_w0.values.get("bmi")
    );

    let mut zero_height = zero_weight;
    zero_height.insert("Cân nặng".to_string(), CellValue::Int(60));
    zero_height.insert("Chiều cao".to_string(), CellValue::Int(0));

    let res_h0 = coerce_cells(&zero_height, 3, &mapping, &schema);
    assert!(res_h0.ok(), "unexpected errors: {:?}", res_h0.errors);
    assert!(
        !res_h0.values.contains_key("bmi"),
        "zero height must not produce bmi, got: {:?}",
        res_h0.values.get("bmi")
    );
}

#[test]
fn template_reason_code_str_vs_int_and_datetime_formats() {
    #[derive(Clone, Copy)]
    struct ReasonAndDateSchema {
        reason_kind: FieldKind,
        fields: [FieldMeta; 5],
    }

    impl ReasonAndDateSchema {
        fn new(reason_kind: FieldKind) -> Self {
            let fields = [
                FieldMeta {
                    id: "identifier.citizenIdentification",
                    api_path: "citizenIdentification",
                    section: FieldSection::Identifier,
                    group: FieldGroup::PatientId,
                    kind: FieldKind::String,
                    default_value: FieldDefault::None,
                    is_desc: false,
                    is_money: false,
                    soft_range: None,
                    export_source: ExportSource::ListSummary,
                    label_vi: "CCCD",
                    label_en: "CCCD",
                    hint_vi: "",
                    range_label_vi: "",
                    examples: [ExampleVal::str("001099000111"), ExampleVal::EMPTY],
                },
                FieldMeta {
                    id: "patient.fullname",
                    api_path: "fullname",
                    section: FieldSection::PatientDetail,
                    group: FieldGroup::PatientId,
                    kind: FieldKind::String,
                    default_value: FieldDefault::None,
                    is_desc: false,
                    is_money: false,
                    soft_range: None,
                    export_source: ExportSource::ListSummary,
                    label_vi: "Họ tên",
                    label_en: "Full name",
                    hint_vi: "",
                    range_label_vi: "",
                    examples: [ExampleVal::str("Nguyễn Văn An"), ExampleVal::EMPTY],
                },
                FieldMeta {
                    id: "recordInfo.reasonCode",
                    api_path: "reasonCode",
                    section: FieldSection::RecordInfo,
                    group: FieldGroup::LabAndImaging,
                    kind: reason_kind,
                    default_value: FieldDefault::Fixed("K1"),
                    is_desc: false,
                    is_money: false,
                    soft_range: None,
                    export_source: ExportSource::RequiresDetailFetch,
                    label_vi: "Lý do khám",
                    label_en: "Reason code",
                    hint_vi: "",
                    range_label_vi: "",
                    examples: [ExampleVal::str("K1"), ExampleVal::EMPTY],
                },
                FieldMeta {
                    id: "recordInfo.examinationDate",
                    api_path: "examinationDate",
                    section: FieldSection::RecordInfo,
                    group: FieldGroup::VisitInfo,
                    kind: FieldKind::Date,
                    default_value: FieldDefault::None,
                    is_desc: false,
                    is_money: false,
                    soft_range: None,
                    export_source: ExportSource::ListSummary,
                    label_vi: "Ngày khám",
                    label_en: "Exam date",
                    hint_vi: "",
                    range_label_vi: "",
                    examples: [
                        ExampleVal::datetime(2026, 6, 17, 0, 0, 0),
                        ExampleVal::EMPTY,
                    ],
                },
                FieldMeta {
                    id: "recordInfo.finishExaminationDate",
                    api_path: "finishExaminationDate",
                    section: FieldSection::RecordInfo,
                    group: FieldGroup::VisitInfo,
                    kind: FieldKind::Date,
                    default_value: FieldDefault::None,
                    is_desc: false,
                    is_money: false,
                    soft_range: None,
                    export_source: ExportSource::RequiresDetailFetch,
                    label_vi: "Giờ kết thúc",
                    label_en: "Finish date",
                    hint_vi: "",
                    range_label_vi: "",
                    examples: [
                        ExampleVal::datetime(2026, 6, 17, 8, 30, 0),
                        ExampleVal::EMPTY,
                    ],
                },
            ];
            Self {
                reason_kind,
                fields,
            }
        }
    }

    impl RecordSchema for ReasonAndDateSchema {
        fn module_id(&self) -> &'static str {
            if self.reason_kind == FieldKind::String {
                "reason-str"
            } else {
                "reason-int"
            }
        }

        fn fields(&self) -> &'static [FieldMeta] {
            Box::leak(Box::new(self.fields))
        }

        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(self.fields())
        }

        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(self.fields())
        }

        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(self.fields(), id)
        }

        fn validate_payload(&self, payload: &Value) -> Result<(), HsskError> {
            validate_payload_against_schema(self, payload)
        }
    }

    let dir = tempdir().unwrap();

    // 1. reasonCode as ColumnType::Str + date-only examinationDate + datetime finishExaminationDate
    let str_yaml = r#"
header_row: 1
identifier:
  column: "CCCD"
columns:
  "CCCD": { target: citizenIdentification, type: str, required: true }
  "Họ tên": { target: fullname, type: str, required: true }
  "Lý do khám": { target: reasonCode, type: str }
  "Ngày khám": { target: examinationDate, type: datetime, out_format: "%d/%m/%Y", required: true }
  "Giờ kết thúc": { target: finishExaminationDate, type: datetime, out_format: "%d/%m/%Y %H:%M:%S", required: true }
"#;
    let str_schema = ReasonAndDateSchema::new(FieldKind::String);
    let str_mapping = parse_mapping_for_schema(str_yaml, None, &str_schema, "str").unwrap();
    let str_path = dir.path().join("reason_str.xlsx");
    make_template(
        &str_schema,
        &str_mapping,
        TemplateMode::Create,
        &str_path,
        false,
        false,
    )
    .unwrap();

    let mut wb_str = open_workbook_auto(&str_path).unwrap();
    let range_str = wb_str.worksheet_range("Dữ liệu").unwrap();
    let mut rows_str = range_str.rows();
    let _banners = rows_str.next().unwrap();
    let headers_str: Vec<String> = rows_str
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    let hints_str: Vec<String> = rows_str
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    let reason_idx = headers_str
        .iter()
        .position(|h| h == "Lý do khám")
        .expect("reasonCode header");
    assert_eq!(hints_str[reason_idx], "Mặc định:\nK1");

    let str_entries = read_xlsx_entries(&str_path);
    let str_sheet1 = String::from_utf8(str_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(
        !str_sheet1.contains("type=\"whole\""),
        "ColumnType::Str reasonCode must not emit whole-number dataValidation: {str_sheet1}"
    );
    // name_col_letter fallback uses mapped `fullname` column (B) in required CF formula
    assert!(
        str_sheet1.contains("$B4"),
        "expected mapped fullname fallback column $B4 in sheet1 CF formulas: {str_sheet1}"
    );

    let str_styles = String::from_utf8(str_entries["xl/styles.xml"].clone()).unwrap();
    assert!(
        str_styles.contains("formatCode=\"dd/mm/yyyy\""),
        "date-only out_format must emit dd/mm/yyyy numFmt: {str_styles}"
    );
    assert!(
        str_styles.contains("formatCode=\"dd/mm/yyyy hh:mm\""),
        "datetime out_format must emit dd/mm/yyyy hh:mm numFmt: {str_styles}"
    );

    // 2. reasonCode as ColumnType::Int with Integer field
    let int_yaml = str_yaml.replace(
        "\"Lý do khám\": { target: reasonCode, type: str }",
        "\"Lý do khám\": { target: reasonCode, type: int }",
    );
    let int_schema = ReasonAndDateSchema::new(FieldKind::Integer);
    let int_mapping = parse_mapping_for_schema(&int_yaml, None, &int_schema, "int").unwrap();
    let int_path = dir.path().join("reason_int.xlsx");
    make_template(
        &int_schema,
        &int_mapping,
        TemplateMode::Create,
        &int_path,
        false,
        false,
    )
    .unwrap();

    let mut wb_int = open_workbook_auto(&int_path).unwrap();
    let range_int = wb_int.worksheet_range("Dữ liệu").unwrap();
    let mut rows_int = range_int.rows();
    let _banners = rows_int.next().unwrap();
    let headers_int: Vec<String> = rows_int
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    let hints_int: Vec<String> = rows_int
        .next()
        .unwrap()
        .iter()
        .map(|c| c.to_string())
        .collect();
    let reason_int_idx = headers_int
        .iter()
        .position(|h| h == "Lý do khám")
        .expect("reasonCode header");
    assert_eq!(hints_int[reason_int_idx], "Số nguyên ≥ 0\nMặc định: K1");

    let int_entries = read_xlsx_entries(&int_path);
    let int_sheet1 = String::from_utf8(int_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(
        int_sheet1.contains("type=\"whole\""),
        "ColumnType::Int reasonCode must emit whole-number dataValidation: {int_sheet1}"
    );
}

// ── Minimal pure-Rust ZIP + RFC 1951 DEFLATE reader for OOXML assertions ────

fn read_u16_le(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

fn read_u32_le(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

fn read_xlsx_entries(path: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    let data = fs::read(path).expect("read xlsx bytes");
    let eocd_pos = (0..=data.len().saturating_sub(22))
        .rev()
        .find(|&i| &data[i..i + 4] == b"PK\x05\x06")
        .expect("ZIP EOCD not found");
    let total_entries = read_u16_le(&data, eocd_pos + 10) as usize;
    let cd_offset = read_u32_le(&data, eocd_pos + 16) as usize;

    let mut out = BTreeMap::new();
    let mut pos = cd_offset;
    for _ in 0..total_entries {
        assert_eq!(&data[pos..pos + 4], b"PK\x01\x02", "invalid ZIP CD header");
        let method = read_u16_le(&data, pos + 10);
        let comp_size = read_u32_le(&data, pos + 20) as usize;
        let fname_len = read_u16_le(&data, pos + 28) as usize;
        let extra_len = read_u16_le(&data, pos + 30) as usize;
        let comment_len = read_u16_le(&data, pos + 32) as usize;
        let local_off = read_u32_le(&data, pos + 42) as usize;
        let name = String::from_utf8(data[pos + 46..pos + 46 + fname_len].to_vec()).unwrap();
        pos += 46 + fname_len + extra_len + comment_len;

        assert_eq!(
            &data[local_off..local_off + 4],
            b"PK\x03\x04",
            "invalid ZIP local header"
        );
        let lf_fname_len = read_u16_le(&data, local_off + 26) as usize;
        let lf_extra_len = read_u16_le(&data, local_off + 28) as usize;
        let payload_start = local_off + 30 + lf_fname_len + lf_extra_len;
        let payload = &data[payload_start..payload_start + comp_size];

        let bytes = match method {
            0 => payload.to_vec(),
            8 => inflate_raw(payload),
            other => panic!("unsupported ZIP compression method {other} for {name}"),
        };
        out.insert(name, bytes);
    }
    out
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    bits: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            buf: 0,
            bits: 0,
        }
    }

    fn read_bits(&mut self, n: u8) -> u32 {
        while self.bits < n {
            let b = self.data[self.pos] as u32;
            self.pos += 1;
            self.buf |= b << self.bits;
            self.bits += 8;
        }
        let mask = (1u32 << n) - 1;
        let val = self.buf & mask;
        self.buf >>= n;
        self.bits -= n;
        val
    }

    fn align_byte(&mut self) {
        let drop = self.bits % 8;
        self.buf >>= drop;
        self.bits -= drop;
    }

    fn read_aligned_u16(&mut self) -> u16 {
        self.align_byte();
        let lo = self.read_bits(8) as u16;
        let hi = self.read_bits(8) as u16;
        lo | (hi << 8)
    }
}

struct HuffTable {
    count: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Self {
        let mut count = [0u16; 16];
        for &len in lengths {
            if len > 0 {
                count[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        for bits in 1..15 {
            offsets[bits + 1] = offsets[bits] + count[bits];
        }
        let total: usize = count.iter().map(|&c| c as usize).sum();
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = offsets[len as usize] as usize;
                offsets[len as usize] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Self { count, symbols }
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> u16 {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: usize = 0;
        for len in 1..=15 {
            code |= reader.read_bits(1) as i32;
            let count = self.count[len] as i32;
            if code - count < first {
                return self.symbols[index + (code - first) as usize];
            }
            index += count as usize;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        panic!("invalid Huffman code in DEFLATE stream");
    }
}

fn inflate_raw(input: &[u8]) -> Vec<u8> {
    const LEN_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(input);
    let mut out = Vec::new();

    loop {
        let bfinal = br.read_bits(1);
        let btype = br.read_bits(2);
        match btype {
            0 => {
                let len = br.read_aligned_u16() as usize;
                let nlen = br.read_aligned_u16();
                assert_eq!(len as u16, !nlen, "invalid stored DEFLATE block");
                for _ in 0..len {
                    out.push(br.read_bits(8) as u8);
                }
            }
            1 | 2 => {
                let (lit_table, dist_table) = if btype == 1 {
                    let mut lit_lens = vec![0u8; 288];
                    for (i, len) in lit_lens.iter_mut().enumerate() {
                        *len = match i {
                            0..=143 => 8,
                            144..=255 => 9,
                            256..=279 => 7,
                            _ => 8,
                        };
                    }
                    let dist_lens = vec![5u8; 32];
                    (
                        HuffTable::from_lengths(&lit_lens),
                        HuffTable::from_lengths(&dist_lens),
                    )
                } else {
                    let hlit = br.read_bits(5) as usize + 257;
                    let hdist = br.read_bits(5) as usize + 1;
                    let hclen = br.read_bits(4) as usize + 4;
                    let mut cl_lens = [0u8; 19];
                    for &idx in CL_ORDER.iter().take(hclen) {
                        cl_lens[idx] = br.read_bits(3) as u8;
                    }
                    let cl_table = HuffTable::from_lengths(&cl_lens);
                    let mut all_lens = Vec::with_capacity(hlit + hdist);
                    while all_lens.len() < hlit + hdist {
                        let sym = cl_table.decode(&mut br);
                        match sym {
                            0..=15 => all_lens.push(sym as u8),
                            16 => {
                                let prev = *all_lens.last().unwrap();
                                let repeat = br.read_bits(2) as usize + 3;
                                all_lens.resize(all_lens.len() + repeat, prev);
                            }
                            17 => {
                                let repeat = br.read_bits(3) as usize + 3;
                                all_lens.resize(all_lens.len() + repeat, 0);
                            }
                            18 => {
                                let repeat = br.read_bits(7) as usize + 11;
                                all_lens.resize(all_lens.len() + repeat, 0);
                            }
                            _ => unreachable!(),
                        }
                    }
                    (
                        HuffTable::from_lengths(&all_lens[..hlit]),
                        HuffTable::from_lengths(&all_lens[hlit..]),
                    )
                };

                loop {
                    let sym = lit_table.decode(&mut br);
                    if sym < 256 {
                        out.push(sym as u8);
                    } else if sym == 256 {
                        break;
                    } else {
                        let len_idx = (sym - 257) as usize;
                        let length = LEN_BASE[len_idx] + br.read_bits(LEN_EXTRA[len_idx]) as usize;
                        let dist_sym = dist_table.decode(&mut br) as usize;
                        let distance =
                            DIST_BASE[dist_sym] + br.read_bits(DIST_EXTRA[dist_sym]) as usize;
                        for _ in 0..length {
                            let b = out[out.len() - distance];
                            out.push(b);
                        }
                    }
                }
            }
            other => panic!("invalid DEFLATE block type {other}"),
        }
        if bfinal == 1 {
            break;
        }
    }
    out
}
