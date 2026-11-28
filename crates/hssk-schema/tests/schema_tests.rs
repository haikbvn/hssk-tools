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
use hssk_schema::excel::coerce::coerce_row;
use hssk_schema::excel::export_writer::{ExportFormat, ExportWriter, write_export};
use hssk_schema::excel::failed_rows::{
    ERROR_COLUMN_HEADER, FailedRowEntry, write_failed_rows_in_dir,
};
use hssk_schema::excel::reader::{CellValue, RawRow, make_dedup_key, read_rows};
use hssk_schema::excel::template::{TemplateMode, make_template};
use hssk_schema::mapping::{
    filter_delete_mapping, filter_update_mapping, load_mapping_for_schema, load_mapping_or_default,
    merge_overlay_yaml, parse_mapping_for_schema, save_record_defaults_for_schema,
    seed_default_mapping, validate_mapping,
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
    for row in &create_rows {
        let res = coerce_row(row, &create_mapping, &schema);
        assert!(res.ok(), "create example row failed: {:?}", res.errors);
        assert!(res.values.contains_key("bmi"));
    }

    // Verify "Hướng dẫn" guide sheet exists
    let wb = open_workbook_auto(&create_path).unwrap();
    assert!(wb.sheet_names().contains(&"Hướng dẫn".to_string()));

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
