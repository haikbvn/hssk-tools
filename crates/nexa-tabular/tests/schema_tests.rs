//! Integration tests for `nexa-tabular` using a self-contained test `RecordSchema` fixture.

use std::collections::{BTreeMap, HashSet};
use std::fs;

use calamine::{Data, Reader, open_workbook_auto};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use indexmap::IndexMap;
use serde_json::{Value, json};
use tempfile::tempdir;

use nexa_platform::errors::NexaError;
use nexa_platform::events::{Language, MessageCode, Msg, render_en};
use nexa_tabular::excel::coerce::{
    RowResult, check_row_facility_mismatch, coerce_cells, coerce_one, coerce_row,
    extract_row_facility_code, read_coerced_rows,
};
use nexa_tabular::excel::export_writer::{
    ExportFormat, ExportWriter, escape_csv_formula, write_export,
};
use nexa_tabular::excel::failed_rows::{
    ERROR_COLUMN_HEADER, FailedRowEntry, write_failed_rows_in_dir,
};
use nexa_tabular::excel::reader::{
    CellValue, OFFICIAL_FACILITY_COLUMN_HEADER, RawRow, STANDARD_DISPLAY_COLUMNS, check_headers,
    make_dedup_key, nfc_vietnamese, normalize_header_key, read_rows, resolve_header_row,
};
use nexa_tabular::excel::template::{
    ExamObjectCatalogRow, JobCatalogRow, ProvinceCatalogRow, TemplateCatalogData, TemplateMode,
    TemplateOptions, WardCatalogRow, make_template, make_template_with_catalogs,
};
use nexa_tabular::mapping::{
    ColumnSpec, ColumnType, SearchSpec, filter_delete_mapping, filter_update_mapping,
    load_mapping_for_schema, load_mapping_or_default, merge_overlay_yaml, parse_mapping_for_schema,
    parse_mapping_str, save_record_defaults_for_schema, seed_default_mapping, validate_mapping,
};
use nexa_tabular::schema::{
    ExampleVal, ExportSource, FieldDefault, FieldGroup, FieldKind, FieldMeta, FieldSection,
    Official4RowLayout, OfficialCellAlign, OfficialColumnDef, OfficialColumnDropdown,
    OfficialSectionSpan, OfficialSubGroupSpan, RecordSchema, TemplateSection,
    field_by_id_from_fields, patient_detail_targets_from_fields, record_info_targets_from_fields,
    validate_payload_against_schema,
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

    fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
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
fn direct_validation_matches_full_rows_including_diagnostics_and_extra_cells() {
    let schema = TestRecordSchema;
    let mut mapping =
        parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "test").unwrap();
    mapping.columns["Ngày khám"].out_format = "%Y-%m-%d".into();
    mapping.columns["Giờ kết thúc"].out_format = "%d.%m.%Y %H:%M".into();
    let dir = tempdir().unwrap();
    let path = dir.path().join("validation.xlsx");
    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    for (i, header) in mapping.columns.keys().enumerate() {
        ws.write_string(0, i as u16, header.as_str()).unwrap();
    }
    ws.write_string(0, 12, "Extra").unwrap();
    ws.write_string(0, 13, OFFICIAL_FACILITY_COLUMN_HEADER)
        .unwrap();
    ws.write_string(1, 0, "001").unwrap();
    ws.write_string(1, 1, "18/06/2026").unwrap();
    ws.write_string(1, 2, "17/06/2026").unwrap();
    ws.write_string(1, 5, "invalid").unwrap();
    ws.write_number(1, 7, 250.0).unwrap();
    ws.write_boolean(1, 12, true).unwrap();
    ws.write_string(1, 13, "ABC").unwrap();
    ws.write_string(3, 0, "002").unwrap();
    wb.save(&path).unwrap();

    let mut expected_warnings = Vec::new();
    let raw = read_rows(&path, &mapping, Some(|m| expected_warnings.push(m))).unwrap();
    let expected: Vec<_> = raw
        .iter()
        .map(|r| coerce_row(r, &mapping, &schema))
        .collect();
    let mut warnings = Vec::new();
    let rows = read_coerced_rows(&path, &mapping, &schema, Some(|m| warnings.push(m))).unwrap();
    assert_eq!(rows, expected);
    assert_eq!(warnings, expected_warnings);
    assert_eq!(warnings.len(), 1);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].row_index, 4);
    assert_eq!(rows[0].raw["Extra"], CellValue::Bool(true));
    assert_eq!(
        extract_row_facility_code(&rows[0], None).as_deref(),
        Some("ABC")
    );
    assert_eq!(rows[0].errors.len(), 2);
    assert_eq!(rows[0].errors[0].code, MessageCode::CoerceCannotParse);
    assert_eq!(rows[0].errors[1].code, MessageCode::CoerceDateBefore);
    assert_eq!(rows[0].warnings[0].code, MessageCode::CoerceRange);
}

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
    save_record_defaults_for_schema(&base_path, &rec, &schema).unwrap();

    let updated_text = fs::read_to_string(&base_path).unwrap();
    assert!(updated_text.contains("# Test module mapping"));
    let reloaded = load_mapping_for_schema(&base_path, None, &schema).unwrap();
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

    // Legacy `normal_desc_value` in defaults is tolerated on parse, real typos are rejected,
    // and saving strips the legacy key cleanly.
    let legacy_yaml = TEST_BASE_MAPPING_YAML.replace(
        "defaults:\n",
        "defaults:\n  normal_desc_value: \"Bình thường\"\n",
    );
    let legacy_parsed = parse_mapping_for_schema(&legacy_yaml, None, &schema, "legacy").unwrap();
    assert_eq!(
        legacy_parsed.defaults.medical_record_info.get("heartDesc"),
        Some(&json!("Bình thường"))
    );

    let typo_yaml = TEST_BASE_MAPPING_YAML.replace("defaults:\n", "defaults:\n  unknownKey: 1\n");
    assert!(parse_mapping_for_schema(&typo_yaml, None, &schema, "typo").is_err());

    let legacy_path = dir.path().join("legacy_mapping.yaml");
    fs::write(&legacy_path, &legacy_yaml).unwrap();
    save_record_defaults_for_schema(&legacy_path, &rec, &schema).unwrap();
    let cleaned_text = fs::read_to_string(&legacy_path).unwrap();
    assert!(!cleaned_text.contains("normal_desc_value"));
    assert!(cleaned_text.contains("# Test module mapping"));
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

        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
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

#[test]
fn normalize_header_key_handles_vietnamese_nfd_whitespace_and_case() {
    // Specific NFD patterns seen in real Excel files (a + dot-below, ê + dot-below, e + circumflex + dot-below)
    assert_eq!(
        normalize_header_key("Ba\u{0323}ch cầu (G/L)"),
        "bạch cầu (g/l)"
    );
    assert_eq!(
        normalize_header_key("Protein ni\u{00EA}\u{0323}u (g/l)"),
        "protein niệu (g/l)"
    );
    assert_eq!(
        normalize_header_key("Protein nie\u{0302}\u{0323}u (g/l)"),
        "protein niệu (g/l)"
    );
    assert_eq!(
        normalize_header_key("Protein nie\u{0323}\u{0302}u (g/l)"),
        "protein niệu (g/l)"
    );

    // All Vietnamese vowels + shapes + tones in NFD (both tone-before-shape and shape-before-tone)
    assert_eq!(
        normalize_header_key(
            "A\u{0300} A\u{0301} A\u{0303} A\u{0309} A\u{0323} a\u{0302}\u{0323} a\u{0306}\u{0301} o\u{031B}\u{0309} u\u{031B}\u{0323} y\u{0303}"
        ),
        "à á ã ả ạ ậ ắ ở ự ỹ"
    );
    assert_eq!(
        normalize_header_key("ĐO\u{0302}\u{0301}I TƯO\u{031B}\u{0323}NG"),
        "đối tượng"
    );

    // Newlines, tabs, NBSP, repeated spaces, leading/trailing whitespace
    assert_eq!(
        normalize_header_key("  Mã bệnh\t\tICD-10*\n(Ghi\u{00A0}theo   mã)  "),
        "mã bệnh icd-10* (ghi theo mã)"
    );
}

#[test]
fn check_headers_recognizes_new_standard_display_columns_with_nfd_and_spacing() {
    let schema = TestRecordSchema;
    let mapping = parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "disp").unwrap();

    let mut headers: Vec<String> = mapping.columns.keys().cloned().collect();
    headers.extend([
        "TT".to_string(),
        "Nơi\u{00A0}công   tác,\nhọc tập".to_string(),
        "Nga\u{0300}y đo*".to_string(),
        "Mã Cơ sở KCB  thực hiện khám*".to_string(),
    ]);
    assert!(
        check_headers(&headers, &mapping).is_empty(),
        "expected standard display columns to be ignored"
    );
}

#[test]
fn column_spec_options_and_strict_parse_with_backwards_compat() {
    let yaml = r#"
header_row: 1
identifier:
  column: "Mã định danh"
columns:
  "Mã định danh": { target: medicalIdentifierCode, type: str, required: true }
  "Tim mạch":
    target: heartDesc
    type: str
    options: ["Bình thường", "Bất thường"]
    strict: true
  "Mạch": { target: pulse, type: int }
"#;
    let schema = TestRecordSchema;
    let cfg = parse_mapping_for_schema(yaml, None, &schema, "opts").unwrap();
    let id_spec = &cfg.columns["Mã định danh"];
    assert!(id_spec.options.is_empty());
    assert_eq!(id_spec.strict, None);

    let heart_spec = &cfg.columns["Tim mạch"];
    assert_eq!(heart_spec.options, vec!["Bình thường", "Bất thường"]);
    assert_eq!(heart_spec.strict, Some(true));

    // Serialization skips empty options and None strict
    let serialized = serde_saphyr::to_string(id_spec).unwrap();
    assert!(!serialized.contains("options"));
    assert!(!serialized.contains("strict"));
}

#[test]
fn read_rows_handles_five_row_official_headers_subgroup_resets_and_failed_rows_roundtrip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("five_row_official.xlsx");

    let mut wb = rust_xlsxwriter::Workbook::new();
    let ws = wb.add_worksheet();
    ws.set_name("Ket qua KSKDK").unwrap();

    // Row 1 (idx 0): Title banner
    ws.merge_range(
        0,
        0,
        0,
        10,
        "BẢNG KẾT QUẢ KHÁM SỨC KHỎE",
        &Default::default(),
    )
    .unwrap();
    // Row 2 (idx 1): Major sections
    ws.merge_range(1, 0, 2, 1, "I. THÔNG TIN HÀNH CHÍNH", &Default::default())
        .unwrap();
    ws.merge_range(1, 2, 1, 8, "III. KHÁM LÂM SÀNG & CLS", &Default::default())
        .unwrap();
    ws.merge_range(1, 9, 2, 10, "V. KẾT LUẬN", &Default::default())
        .unwrap();
    // Row 3 (idx 2): Sub-groups
    ws.merge_range(2, 2, 2, 3, "KHÁM NGOẠI KHOA", &Default::default())
        .unwrap();
    ws.merge_range(2, 4, 2, 5, "KHÁM MẮT", &Default::default())
        .unwrap();
    ws.merge_range(2, 6, 2, 7, "Công thức máu", &Default::default())
        .unwrap();
    ws.merge_range(2, 8, 3, 8, "Các xét nghiệm khác", &Default::default())
        .unwrap();
    // Row 4 (idx 3): Leaf headers (note NFD on Bạch cầu and repeated "Phân loại", col 8 covered by merge)
    ws.write_string(3, 0, "TT").unwrap();
    ws.write_string(3, 1, "Số CCCD/Mã định danh công dân*")
        .unwrap();
    ws.write_string(3, 2, "Khám ngoại khoa").unwrap();
    ws.write_string(3, 3, "Phân loại").unwrap();
    ws.write_string(3, 4, "Các bệnh về mắt").unwrap();
    ws.write_string(3, 5, "Phân loại").unwrap();
    ws.write_string(3, 6, "Ba\u{0323}ch cầu (G/L)").unwrap();
    ws.write_string(3, 7, "Protein ni\u{00EA}\u{0323}u (g/l)")
        .unwrap();
    // col 8 skipped (vertically merged Row 3..4 "Các xét nghiệm khác")
    ws.write_string(3, 9, "Phân loại sức khỏe*").unwrap();
    ws.write_string(3, 10, "Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)")
        .unwrap();

    // Row 5 (idx 4): Official hint row
    ws.write_string(4, 0, "Nhập Số thứ tự tăng dần").unwrap();
    ws.write_string(4, 1, "Nhập Số CCCD/Mã định danh công dân")
        .unwrap();
    ws.write_string(4, 3, "Nhập theo mã dưới:\n- Loại 1: 1")
        .unwrap();
    ws.write_string(4, 5, "Nhập theo mã dưới:\n- Loại 1: 1")
        .unwrap();
    ws.write_string(4, 9, "Nhập theo định dạng: 1-5").unwrap();

    // Row 6 (idx 5): Real patient row
    ws.write_number(5, 0, 1.0).unwrap();
    ws.write_string(5, 1, "027148003240").unwrap();
    ws.write_string(5, 2, "Bình thường").unwrap();
    ws.write_string(5, 3, "1").unwrap();
    ws.write_string(5, 4, "Không").unwrap();
    ws.write_string(5, 5, "2").unwrap();
    ws.write_string(5, 6, "6.5").unwrap();
    ws.write_string(5, 7, "Âm tính").unwrap();
    ws.write_string(5, 8, "CRP bình thường").unwrap();
    ws.write_string(5, 9, "1").unwrap();
    ws.write_string(5, 10, "Z00.0").unwrap();
    wb.save(&path).unwrap();

    let mapping_yaml = r#"
header_row: 1
identifier:
  column: "Số CCCD/Mã định danh công dân*"
columns:
  "Số CCCD/Mã định danh công dân*": { target: medicalIdentifierCode, type: str, required: true }
  "Khám ngoại khoa": { target: heartDesc, type: str }
  "KHÁM NGOẠI KHOA > Phân loại": { target: pulse, type: int }
  "KHÁM MẮT > Phân loại": { target: temperature, type: int }
  "Bạch cầu (G/L)": { target: weight, type: str_num }
  "Protein niệu (g/l)": { target: height, type: str }
  "Các xét nghiệm khác": { target: treatmentDirection, type: str }
  "Phân loại sức khỏe*": { target: examinalMoney, type: int, required: true }
  "Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)": { target: examinationDate, type: str }
"#;
    let mapping = parse_mapping_str(mapping_yaml, "five_row").unwrap();

    let mut cal_wb = open_workbook_auto(&path).unwrap();
    let range = cal_wb.worksheet_range("Ket qua KSKDK").unwrap();
    assert_eq!(resolve_header_row(&range, &mapping), 4);

    let mut warnings = Vec::new();
    let rows = read_rows(&path, &mapping, Some(|m| warnings.push(m))).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].row_index, 6);
    assert_eq!(
        rows[0].cell_str("Số CCCD/Mã định danh công dân*"),
        Some("027148003240")
    );
    assert_eq!(rows[0].cell_str("KHÁM NGOẠI KHOA > Phân loại"), Some("1"));
    assert_eq!(rows[0].cell_str("KHÁM MẮT > Phân loại"), Some("2"));
    assert_eq!(rows[0].cell_str("Bạch cầu (G/L)"), Some("6.5"));
    assert_eq!(rows[0].cell_str("Protein niệu (g/l)"), Some("Âm tính"));
    assert_eq!(
        rows[0].cell_str("Các xét nghiệm khác"),
        Some("CRP bình thường")
    );
    // Ensure Col CV sub-group did NOT bleed into Col CW ("Phân loại sức khỏe*")
    assert_eq!(rows[0].cell_str("Phân loại sức khỏe*"), Some("1"));
    assert_eq!(
        rows[0].cell_str("Mã bệnh theo ICD-10* (Ghi theo mã ICD-10)"),
        Some("Z00.0")
    );
    // TT is a standard display column; "Các bệnh về mắt" is unmapped so 1 warning for it
    assert_eq!(warnings.len(), 1);
    assert!(!render_en(&warnings[0]).contains("'TT'"));

    // Round-trip through failed_rows.xlsx (1-row format): canonical headers remain distinct!
    let failed_dir = dir.path().join("failed");
    let failed_path = write_failed_rows_in_dir(
        &failed_dir,
        &[FailedRowEntry {
            raw_row: &rows[0],
            diagnostic: "Lỗi mẫu".to_string(),
        }],
    )
    .unwrap()
    .unwrap();
    let mut failed_wb = open_workbook_auto(&failed_path).unwrap();
    let failed_range = failed_wb.worksheet_range("Dữ liệu").unwrap();
    assert_eq!(resolve_header_row(&failed_range, &mapping), 1);
    let rt_rows = read_rows::<fn(Msg)>(&failed_path, &mapping, None).unwrap();
    assert_eq!(rt_rows.len(), 1);
    assert_eq!(rt_rows[0].row_index, 2);
    assert_eq!(
        rt_rows[0].cell_str("KHÁM NGOẠI KHOA > Phân loại"),
        Some("1")
    );
    assert_eq!(rt_rows[0].cell_str("KHÁM MẮT > Phân loại"), Some("2"));
}

#[test]
fn official_4row_template_generation_catalogs_validations_and_delete_fallback() {
    static OFFICIAL_FIELDS: [FieldMeta; 10] = [
        FieldMeta {
            id: "fullname",
            api_path: "fullname",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Họ và tên*",
            label_en: "Full name",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        FieldMeta {
            id: "province",
            api_path: "newCurrentProvinceId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Tỉnh/TP",
            label_en: "Province",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Thành phố Hà Nội"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "ward",
            api_path: "newCurrentWardId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Xã/Phường",
            label_en: "Ward",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Phường Ba Đình"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "citizenIdentification",
            api_path: "citizenIdentification",
            section: FieldSection::Identifier,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Số CCCD",
            label_en: "Citizen ID",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::str("027148003240"),
                ExampleVal::str("001099000111"),
            ],
        },
        FieldMeta {
            id: "reasonCode",
            api_path: "reasonCode",
            section: FieldSection::RecordInfo,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Đối tượng",
            label_en: "Object",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "jobId",
            api_path: "jobId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Nghề nghiệp",
            label_en: "Job",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("04 - Công nhân"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "genderId",
            api_path: "genderId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Giới tính",
            label_en: "Gender",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("1"), ExampleVal::str("2")],
        },
        FieldMeta {
            id: "surgeryType",
            api_path: "surgeryType",
            section: FieldSection::RecordInfo,
            group: FieldGroup::OrganSystems,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Phân loại ngoại khoa",
            label_en: "Surgery grade",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("1"), ExampleVal::str("1")],
        },
        FieldMeta {
            id: "eyeType",
            api_path: "eyeType",
            section: FieldSection::RecordInfo,
            group: FieldGroup::OrganSystems,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Phân loại mắt",
            label_en: "Eye grade",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("1"), ExampleVal::str("2")],
        },
        FieldMeta {
            id: "medicalRecordId",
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
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::int(388261169), ExampleVal::int(388261170)],
        },
    ];

    static SECTIONS: [OfficialSectionSpan; 2] = [
        OfficialSectionSpan {
            title: "I. THÔNG TIN HÀNH CHÍNH",
            description: "Thông tin định danh, địa chỉ, nghề nghiệp, đối tượng khám.",
            start_col: 0,
            end_col: 7,
            merge_rows_1_2: true,
            banner_bg: 0x1F4E79,
            header_bg: 0xDEEBF7,
            hint_bg: 0xF4F8FC,
            border_color: 0x8FB4D9,
        },
        OfficialSectionSpan {
            title: "III. KHÁM LÂM SÀNG & CẬN LÂM SÀNG",
            description: "Phân loại chuyên khoa và xét nghiệm khác.",
            start_col: 8,
            end_col: 10,
            merge_rows_1_2: false,
            banner_bg: 0x0E7490,
            header_bg: 0xD9F0F5,
            hint_bg: 0xF2FAFC,
            border_color: 0x6DB9CC,
        },
    ];

    static SUB_GROUPS: [OfficialSubGroupSpan; 3] = [
        OfficialSubGroupSpan {
            title: "KHÁM NGOẠI KHOA",
            start_col: 8,
            end_col: 8,
            merge_rows_2_3: false,
            bg: 0xA8DCE8,
            fg: 0x0B4F63,
            border_color: 0x6DB9CC,
            top_border_color: 0x0E7490,
        },
        OfficialSubGroupSpan {
            title: "KHÁM MẮT",
            start_col: 9,
            end_col: 9,
            merge_rows_2_3: false,
            bg: 0xA8DCE8,
            fg: 0x0B4F63,
            border_color: 0x6DB9CC,
            top_border_color: 0x0E7490,
        },
        OfficialSubGroupSpan {
            title: "Các xét nghiệm khác",
            start_col: 10,
            end_col: 10,
            merge_rows_2_3: true,
            bg: 0xF6D2A8,
            fg: 0x7A3E06,
            border_color: 0xE0A368,
            top_border_color: 0xB55A0A,
        },
    ];

    static GENDER_OPTS: &[&str] = &["1", "2"];
    static GRADE_OPTS: &[&str] = &["1", "2", "3", "4", "5"];

    static COLUMNS: [OfficialColumnDef; 11] = [
        OfficialColumnDef {
            header: "TT",
            hint: "Nhập Số thứ tự tăng dần",
            canonical_key: None,
            width: 7.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: true,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Họ và tên*",
            hint: "Nhập đầy đủ, có dấu",
            canonical_key: Some("Họ và tên*"),
            width: 23.5,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        OfficialColumnDef {
            header: "Tỉnh/Thành phố nơi ở hiện tại*",
            hint: "Tỉnh/Thành phố cư trú",
            canonical_key: Some("Tỉnh/Thành phố nơi ở hiện tại*"),
            width: 29.5,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::ProvinceRef,
            examples: [ExampleVal::str("Thành phố Hà Nội"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Xã/Phường nơi ở hiện tại*",
            hint: "Xã/Phường cư trú",
            canonical_key: Some("Xã/Phường nơi ở hiện tại*"),
            width: 30.33,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::WardCascadeRef { province_col: 2 },
            examples: [ExampleVal::str("Phường Ba Đình"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Số CCCD/Mã định danh công dân*",
            hint: "Nhập Số CCCD/Mã định danh công dân",
            canonical_key: Some("Số CCCD/Mã định danh công dân*"),
            width: 23.0,
            align: OfficialCellAlign::Center,
            num_format: Some("@"),
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [
                ExampleVal::str("027148003240"),
                ExampleVal::str("001099000111"),
            ],
        },
        OfficialColumnDef {
            header: "Đối tượng Khám sức khỏe*",
            hint: "Tham chiếu DM Mã đối tượng KSK",
            canonical_key: Some("Đối tượng Khám sức khỏe*"),
            width: 30.66,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::ExamObjectRef,
            examples: [
                ExampleVal::str("KSK: Khám sức khỏe cho đối tượng chính sách"),
                ExampleVal::str("KSK: Khám sức khỏe theo yêu cầu"),
            ],
        },
        OfficialColumnDef {
            header: "Nghề nghiệp",
            hint: "Chọn nghề nghiệp",
            canonical_key: Some("Nghề nghiệp"),
            width: 28.5,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::JobRef,
            examples: [ExampleVal::str("04 - Công nhân"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Giới tính*",
            hint: "Nhập theo mã dưới:\n- Nam: 1\n- Nữ: 2",
            canonical_key: Some("Giới tính*"),
            width: 17.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::Inline {
                options: GENDER_OPTS,
                strict: true,
            },
            examples: [ExampleVal::str("1"), ExampleVal::str("2")],
        },
        OfficialColumnDef {
            header: "Phân loại",
            hint: "Nhập theo mã dưới:\n1-5",
            canonical_key: Some("KHÁM NGOẠI KHOA > Phân loại"),
            width: 18.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::Inline {
                options: GRADE_OPTS,
                strict: false,
            },
            examples: [ExampleVal::str("1"), ExampleVal::str("1")],
        },
        OfficialColumnDef {
            header: "Phân loại",
            hint: "Nhập theo mã dưới:\n1-5",
            canonical_key: Some("KHÁM MẮT > Phân loại"),
            width: 18.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::Inline {
                options: GRADE_OPTS,
                strict: false,
            },
            examples: [ExampleVal::str("1"), ExampleVal::str("2")],
        },
        OfficialColumnDef {
            header: "",
            hint: "Mô tả kết quả xét nghiệm khác",
            canonical_key: None,
            width: 24.0,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
    ];

    static LAYOUT: Official4RowLayout = Official4RowLayout {
        sheet_name: "Dữ liệu",
        freeze_rows: 4,
        freeze_cols: 2,
        data_row_count: 1000,
        sections: &SECTIONS,
        sub_groups: &SUB_GROUPS,
        columns: &COLUMNS,
    };

    struct OfficialTestSchema;
    impl RecordSchema for OfficialTestSchema {
        fn module_id(&self) -> &'static str {
            "official-test"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &OFFICIAL_FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&OFFICIAL_FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&OFFICIAL_FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&OFFICIAL_FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
        fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
            Some(&LAYOUT)
        }
    }

    let yaml = r#"
header_row: 1
identifier:
  column: "Số CCCD/Mã định danh công dân*"
columns:
  "Số CCCD/Mã định danh công dân*": { target: citizenIdentification, type: str, required: true }
  "Họ và tên*": { target: fullname, type: str, required: true }
  "Tỉnh/Thành phố nơi ở hiện tại*": { target: newCurrentProvinceId, type: str, required: true }
  "Xã/Phường nơi ở hiện tại*": { target: newCurrentWardId, type: str, required: true }
  "Đối tượng Khám sức khỏe*": { target: reasonCode, type: str, required: true }
  "Nghề nghiệp": { target: jobId, type: str }
  "Giới tính*": { target: genderId, type: str, required: true }
  "KHÁM NGOẠI KHOA > Phân loại": { target: surgeryType, type: str, options: ["Loại 1", "Loại 2"], strict: true }
  "KHÁM MẮT > Phân loại": { target: eyeType, type: str }
"#;
    let overlay_yaml = r#"
columns:
  "Mã hồ sơ": { target: medicalRecordId, type: int, required: true }
"#;
    let schema = OfficialTestSchema;
    let mapping = parse_mapping_for_schema(yaml, None, &schema, "official").unwrap();
    let update_mapping =
        parse_mapping_for_schema(yaml, Some(overlay_yaml), &schema, "official_upd").unwrap();

    let catalogs = TemplateCatalogData {
        exam_objects: vec![
            ExamObjectCatalogRow {
                code: "58".into(),
                description: "KSK: Khám sức khỏe cho đối tượng chính sách".into(),
                note: "".into(),
            },
            ExamObjectCatalogRow {
                code: "59".into(),
                description: "KSK: Khám sức khỏe an toàn thực phẩm".into(),
                note: "Ghi chú".into(),
            },
        ],
        provinces: vec![
            ProvinceCatalogRow {
                name: "Thành phố Hà Nội".into(),
                code: "01".into(),
            },
            ProvinceCatalogRow {
                name: "Tỉnh Bắc Ninh".into(),
                code: "24".into(),
            },
        ],
        wards: vec![
            WardCatalogRow {
                province_name: "Thành phố Hà Nội".into(),
                ward_name: "Phường Ba Đình".into(),
                province_code: "01".into(),
                ward_code: "00004".into(),
            },
            WardCatalogRow {
                province_name: "Thành phố Hà Nội".into(),
                ward_name: "Phường Hoàn Kiếm".into(),
                province_code: "01".into(),
                ward_code: "00070".into(),
            },
            WardCatalogRow {
                province_name: "Tỉnh Bắc Ninh".into(),
                ward_name: "Phường Bắc Giang".into(),
                province_code: "24".into(),
                ward_code: "07210".into(),
            },
        ],
        jobs: vec![
            JobCatalogRow {
                name: "04 - Công nhân".into(),
                code: "04".into(),
            },
            JobCatalogRow {
                name: "08 - Hành chính, sự nghiệp".into(),
                code: "08".into(),
            },
        ],
        synced_at_display: Some("03/12/2026 12:00".into()),
    };

    let dir = tempdir().unwrap();
    let out_path = dir.path().join("official_4row.xlsx");
    make_template_with_catalogs(
        &out_path,
        &mapping,
        &schema,
        Some(&catalogs),
        TemplateOptions {
            mode: TemplateMode::Create,
            examples: true,
            protect: true,
            brand_label: None,
        },
    )
    .unwrap();

    // 1. Verify all 4 sheets are present and visible (no Hướng dẫn sheet on 4-row Create)
    let mut wb = open_workbook_auto(&out_path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        &[
            "Dữ liệu",
            "DM Mã đối tượng KSK",
            "DM Địa chỉ",
            "DM Nghề nghiệp",
        ]
    );

    // 2. Verify reader auto-detects Row 3 (4-row layout), skips Row 4 hints, and reads Rows 5-6
    let range = wb.worksheet_range("Dữ liệu").unwrap();
    assert_eq!(resolve_header_row(&range, &mapping), 3);
    let rows = read_rows::<fn(Msg)>(&out_path, &mapping, None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].row_index, 5);
    assert_eq!(rows[1].row_index, 6);
    assert_eq!(
        rows[0].cell_str("Số CCCD/Mã định danh công dân*"),
        Some("027148003240")
    );
    assert_eq!(rows[0].cell_str("KHÁM NGOẠI KHOA > Phân loại"), Some("1"));
    assert_eq!(rows[1].cell_str("KHÁM MẮT > Phân loại"), Some("2"));

    // 3. Verify XML details (Task 6 rust_xlsxwriter checks + styling)
    let entries = read_xlsx_entries(&out_path);
    let wb_xml = String::from_utf8(entries["xl/workbook.xml"].clone()).unwrap();
    assert!(
        wb_xml.contains("name=\"refExamObjects\"")
            && wb_xml.contains("'DM Mã đối tượng KSK'!$C$2:$C$3"),
        "expected refExamObjects definedName in workbook.xml: {wb_xml}"
    );
    assert!(
        wb_xml.contains("name=\"refAddress\"") && wb_xml.contains("'DM Địa chỉ'!$A$2:$A$3"),
        "expected refAddress definedName in workbook.xml: {wb_xml}"
    );
    assert!(
        wb_xml.contains("name=\"refJobs\"") && wb_xml.contains("'DM Nghề nghiệp'!$A$2:$A$3"),
        "expected refJobs definedName in workbook.xml: {wb_xml}"
    );
    assert!(
        !wb_xml.contains("state=\"hidden\""),
        "all 4 sheets must be visible: {wb_xml}"
    );
    let core_xml = String::from_utf8(entries["docProps/core.xml"].clone()).unwrap();
    assert!(
        core_xml.contains("Đồng bộ danh mục: 03/12/2026 12:00"),
        "expected synced_at_display preserved in docProps/core.xml: {core_xml}"
    );

    let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(
        sheet1.contains("xSplit=\"2\"") && sheet1.contains("ySplit=\"4\""),
        "expected freeze panes (4,2): {sheet1}"
    );
    assert!(
        sheet1.contains("autoFilter ref=\"A4:K1004\""),
        "expected AutoFilter A4:K1004: {sheet1}"
    );
    assert!(
        sheet1.contains("IF(AND($B5=\"\",$E5=\"\"),\"\",ROW()-4)"),
        "expected Col A auto sequence formula anchored at Row 5: {sheet1}"
    );
    assert!(
        sheet1.contains(
            "OFFSET('DM Địa chỉ'!$D$2,MATCH($C5,'DM Địa chỉ'!$C$2:$C$4,0)-1,0,COUNTIF('DM Địa chỉ'!$C$2:$C$4,$C5),1)"
        ),
        "expected WardCascadeRef OFFSET/MATCH/COUNTIF formula: {sheet1}"
    );
    assert!(
        sheet1.contains("sqref=\"D5:D1004\""),
        "expected WardCascadeRef single range D5:D1004: {sheet1}"
    );
    assert!(
        sheet1.contains("<formula1>refAddress</formula1>")
            && sheet1.contains("<formula1>refJobs</formula1>")
            && sheet1.contains("<formula1>refExamObjects</formula1>"),
        "expected catalog dataValidations in sheet1.xml: {sheet1}"
    );
    // Custom YAML override on Col I (index 8) with strict: true -> Stop (no errorStyle="warning")
    assert!(
        sheet1.contains("\"Loại 1,Loại 2\""),
        "expected UTF-8 custom YAML allow_list_strings on Col I: {sheet1}"
    );
    // Non-strict inline on Col J (index 9) -> warning
    assert!(
        sheet1.contains("errorStyle=\"warning\""),
        "expected warning errorStyle on non-strict dropdown: {sheet1}"
    );
    assert!(
        sheet1.contains("sheetProtection"),
        "expected sheetProtection on Dữ liệu"
    );

    let styles = String::from_utf8(entries["xl/styles.xml"].clone()).unwrap();
    assert!(styles.contains("Arial"));
    assert!(styles.to_ascii_uppercase().contains("F4F7FA"));
    assert!(styles.to_ascii_uppercase().contains("1F4E79"));
    assert!(styles.to_ascii_uppercase().contains("5A6B7B"));
    assert!(styles.to_ascii_uppercase().contains("B4BEC9"));
    assert!(styles.contains("locked=\"0\""));

    // Sheet 2, 3, 4 protection (all 3 catalog sheets)
    for s_key in [
        "xl/worksheets/sheet2.xml",
        "xl/worksheets/sheet3.xml",
        "xl/worksheets/sheet4.xml",
    ] {
        let s_xml = String::from_utf8(entries[s_key].clone()).unwrap();
        assert!(
            s_xml.contains("sheetProtection"),
            "catalog sheet {s_key} must be protected when protect=true"
        );
    }

    // 4. Verify allow_list_strings > 255 UTF-16 chars fails cleanly (does not panic)
    let long_opts: Vec<String> = (0..40).map(|i| format!("Giá trị số {i:02}")).collect();
    let mut bad_mapping = mapping.clone();
    bad_mapping
        .columns
        .get_mut("KHÁM MẮT > Phân loại")
        .unwrap()
        .options = long_opts;
    let err_path = dir.path().join("too_long_opts.xlsx");
    let err = make_template_with_catalogs(
        &err_path,
        &bad_mapping,
        &schema,
        Some(&catalogs),
        TemplateOptions::default(),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("255"),
        "expected 255-char Excel DataValidation limit error, got: {err}"
    );

    // 5. Verify TemplateMode::Delete falls back to existing 3-row renderer even on Official4RowLayout schema
    let del_path = dir.path().join("official_delete.xlsx");
    make_template_with_catalogs(
        &del_path,
        &update_mapping,
        &schema,
        Some(&catalogs),
        TemplateOptions {
            mode: TemplateMode::Delete,
            examples: true,
            protect: true,
            brand_label: None,
        },
    )
    .unwrap();
    let del_wb = open_workbook_auto(&del_path).unwrap();
    assert_eq!(del_wb.sheet_names(), &["Dữ liệu", "Hướng dẫn"]);

    // 6. Verify ExamObjectRef example rows adapt to live catalog entries lacking "KSK:" prefix
    let live_like_catalogs = TemplateCatalogData {
        exam_objects: vec![
            ExamObjectCatalogRow {
                code: "10".into(),
                description: "KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT".into(),
                note: String::new(),
            },
            ExamObjectCatalogRow {
                code: "58".into(),
                description: "Khám sức khỏe cho đối tượng chính sách".into(),
                note: String::new(),
            },
        ],
        ..catalogs
    };
    let live_path = dir.path().join("official_live_exam_objs.xlsx");
    make_template_with_catalogs(
        &live_path,
        &mapping,
        &schema,
        Some(&live_like_catalogs),
        TemplateOptions {
            mode: TemplateMode::Create,
            examples: true,
            protect: false,
            brand_label: None,
        },
    )
    .unwrap();
    let live_rows = read_rows::<fn(Msg)>(&live_path, &mapping, None).unwrap();
    assert_eq!(live_rows.len(), 2);
    // Row 5 matches code 58 after stripping "KSK:" from the static example
    assert_eq!(
        live_rows[0].cell_str("Đối tượng Khám sức khỏe*"),
        Some("Khám sức khỏe cho đối tượng chính sách")
    );
    // Row 6 falls back to the first live catalog entry verbatim when unmatched
    assert_eq!(
        live_rows[1].cell_str("Đối tượng Khám sức khỏe*"),
        Some(
            "KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT"
        )
    );
}

fn extract_row_tag(sheet_xml: &str, row_1based: u32) -> Option<&str> {
    let target_r = format!("r=\"{row_1based}\"");
    for chunk in sheet_xml.split("<row ").skip(1) {
        let tag = chunk.split('>').next()?;
        if tag.split_whitespace().any(|attr| attr == target_r) {
            return Some(tag);
        }
    }
    None
}

fn extract_row_ht(sheet_xml: &str, row_1based: u32) -> Option<f64> {
    let tag = extract_row_tag(sheet_xml, row_1based)?;
    for attr in tag.split_whitespace() {
        if let Some(val) = attr.strip_prefix("ht=\"").and_then(|s| s.strip_suffix('"')) {
            return val.parse::<f64>().ok();
        }
    }
    None
}

#[test]
fn official_4row_template_autofit_rows_and_unified_catalog_sheets() {
    static FIELDS: [FieldMeta; 5] = [
        FieldMeta {
            id: "fullname",
            api_path: "fullname",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Họ và tên*",
            label_en: "Full name",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        FieldMeta {
            id: "province",
            api_path: "newCurrentProvinceId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Tỉnh/TP",
            label_en: "Province",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Thành phố Hà Nội"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "ward",
            api_path: "newCurrentWardId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Xã/Phường",
            label_en: "Ward",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Phường Ba Đình"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "reasonCode",
            api_path: "reasonCode",
            section: FieldSection::RecordInfo,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Đối tượng",
            label_en: "Object",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "jobId",
            api_path: "jobId",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Nghề nghiệp",
            label_en: "Job",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("04 - Công nhân"), ExampleVal::EMPTY],
        },
    ];

    static SECTIONS: [OfficialSectionSpan; 1] = [OfficialSectionSpan {
        title: "I. THÔNG TIN HÀNH CHÍNH",
        description: "Thông tin định danh, địa chỉ, nghề nghiệp, đối tượng khám.",
        start_col: 0,
        end_col: 5,
        merge_rows_1_2: true,
        banner_bg: 0x1F4E79,
        header_bg: 0xDEEBF7,
        hint_bg: 0xF4F8FC,
        border_color: 0x8FB4D9,
    }];

    static COLUMNS: [OfficialColumnDef; 6] = [
        OfficialColumnDef {
            header: "TT",
            hint: "STT",
            canonical_key: None,
            width: 7.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: true,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Họ và tên*",
            hint: "Họ tên",
            canonical_key: Some("Họ và tên*"),
            width: 23.5,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Tỉnh/Thành phố nơi ở hiện tại*",
            hint: "Tỉnh",
            canonical_key: Some("Tỉnh/Thành phố nơi ở hiện tại*"),
            width: 29.5,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::ProvinceRef,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Xã/Phường nơi ở hiện tại*",
            hint: "Xã",
            canonical_key: Some("Xã/Phường nơi ở hiện tại*"),
            width: 30.33,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::WardCascadeRef { province_col: 2 },
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Đối tượng Khám sức khỏe*",
            hint: "Đối tượng",
            canonical_key: Some("Đối tượng Khám sức khỏe*"),
            width: 30.66,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::ExamObjectRef,
            examples: [
                ExampleVal::str("KSK: Khám sức khỏe cho đối tượng chính sách"),
                ExampleVal::str("KSK: Khám sức khỏe theo yêu cầu"),
            ],
        },
        OfficialColumnDef {
            header: "Nghề nghiệp",
            hint: "Nghề",
            canonical_key: Some("Nghề nghiệp"),
            width: 28.5,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::JobRef,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
    ];

    static LAYOUT: Official4RowLayout = Official4RowLayout {
        sheet_name: "Dữ liệu",
        freeze_rows: 4,
        freeze_cols: 2,
        data_row_count: 1000,
        sections: &SECTIONS,
        sub_groups: &[],
        columns: &COLUMNS,
    };

    struct LayoutTestSchema;
    impl RecordSchema for LayoutTestSchema {
        fn module_id(&self) -> &'static str {
            "official-layout-test"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
        fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
            Some(&LAYOUT)
        }
    }

    let yaml = r#"
header_row: 1
identifier:
  column: "Họ và tên*"
columns:
  "Họ và tên*": { target: fullname, type: str, required: true }
  "Tỉnh/Thành phố nơi ở hiện tại*": { target: newCurrentProvinceId, type: str, required: true }
  "Xã/Phường nơi ở hiện tại*": { target: newCurrentWardId, type: str, required: true }
  "Đối tượng Khám sức khỏe*": { target: reasonCode, type: str, required: true }
  "Nghề nghiệp": { target: jobId, type: str }
"#;
    let schema = LayoutTestSchema;
    let mapping = parse_mapping_for_schema(yaml, None, &schema, "official_layout").unwrap();

    let catalogs = TemplateCatalogData {
        exam_objects: vec![
            ExamObjectCatalogRow {
                code: "58".into(),
                description: "Khám sức khỏe cho đối tượng chính sách".into(),
                note: String::new(),
            },
            ExamObjectCatalogRow {
                code: "59".into(),
                description: "Khám sức khỏe định kỳ cho người lao động làm việc trong môi trường độc hại".into(),
                note: String::new(),
            },
            ExamObjectCatalogRow {
                code: "10".into(),
                description: "KCB BHYT: Tự đến KCB tại cơ sở KCB cấp cơ bản đối với các bệnh thuộc Phụ lục II ban hành kèm theo Thông tư số 01/2025/TT-BYT".into(),
                note: String::new(),
            },
        ],
        provinces: vec![
            ProvinceCatalogRow {
                name: "Thành phố Hà Nội".into(),
                code: "01".into(),
            },
            ProvinceCatalogRow {
                name: "Tỉnh có tên rất dài vượt quá hai mươi tám ký tự chuẩn".into(),
                code: "99".into(),
            },
        ],
        wards: vec![
            WardCatalogRow {
                province_name: "Thành phố Hà Nội".into(),
                ward_name: "Phường Ba Đình".into(),
                province_code: "01".into(),
                ward_code: "00004".into(),
            },
            WardCatalogRow {
                province_name: "Tỉnh có tên rất dài vượt quá hai mươi tám ký tự chuẩn".into(),
                ward_name: "Phường Nông Trường Việt Trung Xã Vùng Sâu Vùng Xa Đặc Biệt Khó Khăn".into(),
                province_code: "99".into(),
                ward_code: "99999".into(),
            },
        ],
        jobs: vec![
            JobCatalogRow {
                name: "04 - Công nhân".into(),
                code: "04".into(),
            },
            JobCatalogRow {
                name: "99 - Lao động kỹ thuật chuyên ngành công nghệ thông tin và viễn thông trình độ cao".into(),
                code: "99".into(),
            },
        ],
        synced_at_display: None,
    };

    let dir = tempdir().unwrap();
    let out_path = dir.path().join("official_layout_heights.xlsx");
    make_template_with_catalogs(
        &out_path,
        &mapping,
        &schema,
        Some(&catalogs),
        TemplateOptions {
            mode: TemplateMode::Create,
            examples: true,
            protect: true,
            brand_label: None,
        },
    )
    .unwrap();

    let entries = read_xlsx_entries(&out_path);
    let mut wb = open_workbook_auto(&out_path).unwrap();
    assert_eq!(
        wb.sheet_names(),
        &[
            "Dữ liệu",
            "DM Mã đối tượng KSK",
            "DM Địa chỉ",
            "DM Nghề nghiệp",
        ]
    );

    // 1. DM Mã đối tượng KSK (sheet2.xml): no title header; Row 1 headers, freeze ySplit="1", data at Row 2
    let exam_range = wb.worksheet_range("DM Mã đối tượng KSK").unwrap();
    let exam_row1: Vec<String> = exam_range
        .rows()
        .next()
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        exam_row1,
        vec!["TT", "Mã đối tượng", "Tên đối tượng KSK", "Ghi chú"]
    );
    let exam_row2: Vec<String> = exam_range
        .rows()
        .nth(1)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(exam_row2[0], "1");
    assert_eq!(exam_row2[1], "58");
    assert_eq!(exam_row2[2], "Khám sức khỏe cho đối tượng chính sách");

    let shared_strings = String::from_utf8(entries["xl/sharedStrings.xml"].clone()).unwrap();
    assert!(
        !shared_strings.contains("PHỤ LỤC"),
        "DM Mã đối tượng KSK must not have a PHỤ LỤC banner: {shared_strings}"
    );

    // Unified header height (28 pt), ySplit="1", formatColumns/Rows allowed, and auto-fit data rows (no customHeight="1") across all 3 catalog sheets
    for (s_key, name) in [
        ("xl/worksheets/sheet2.xml", "DM Mã đối tượng KSK"),
        ("xl/worksheets/sheet3.xml", "DM Địa chỉ"),
        ("xl/worksheets/sheet4.xml", "DM Nghề nghiệp"),
    ] {
        let xml = String::from_utf8(entries[s_key].clone()).unwrap();
        let r1_ht = extract_row_ht(&xml, 1).expect("row 1 ht in catalog sheet");
        assert!(
            (r1_ht - 28.0).abs() <= 0.5,
            "{name} Row 1 header height must be ~28 pt, got {r1_ht}: {xml}"
        );
        assert!(
            xml.contains("ySplit=\"1\""),
            "{name} must freeze row 1: {xml}"
        );
        assert!(
            xml.contains("sheetProtection")
                && xml.contains("formatColumns=\"0\"")
                && xml.contains("formatRows=\"0\""),
            "{name} must allow column/row resize while read-only: {xml}"
        );
        for row_idx in 2..=4 {
            if let Some(tag) = extract_row_tag(&xml, row_idx) {
                assert!(
                    !tag.contains("customHeight=\"1\"") && !tag.contains("ht=\""),
                    "{name} data row {row_idx} must use native Excel Auto-Fit (no customHeight/ht): <row {tag}>"
                );
            }
        }
    }

    let sheet3 = String::from_utf8(entries["xl/worksheets/sheet3.xml"].clone()).unwrap();
    assert!(
        sheet3.contains("width=\"28.7109375\"") && sheet3.contains("width=\"34.7109375\""),
        "expected widened DM Địa chỉ columns (28.0 and 34.0): {sheet3}"
    );

    // 2. Dữ liệu (sheet1.xml): fixed header heights (28, 26, 57, 102) and native Auto-Fit on data rows 5..=1004
    let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    assert!(
        !sheet1.contains("<sheetFormatPr defaultRowHeight=\"26\"")
            && !sheet1.contains("sheetFormatPr defaultRowHeight=\"26.25\""),
        "Dữ liệu sheetFormatPr must not lock customHeight=1 default height: {sheet1}"
    );
    for (r, expected_ht) in [(1, 28.0), (2, 26.0), (3, 57.0), (4, 102.0)] {
        let ht = extract_row_ht(&sheet1, r).expect("header row ht in Dữ liệu");
        assert!(
            (ht - expected_ht).abs() <= 0.5,
            "Dữ liệu header row {r} height expected ~{expected_ht}, got {ht}"
        );
    }
    for r in [5u32, 6, 7, 1004] {
        let tag = extract_row_tag(&sheet1, r).expect("data row tag in Dữ liệu");
        assert!(
            !tag.contains("customHeight=\"1\"") && !tag.contains("ht=\""),
            "Dữ liệu data row {r} must use native Excel Auto-Fit (no customHeight/ht): <row {tag}>"
        );
    }

    // 3. xl/styles.xml: wrapped styles (wrapText="1") must NOT carry indent="1", while banner/title styles keep indent="1"
    let styles = String::from_utf8(entries["xl/styles.xml"].clone()).unwrap();
    let mut wrapped_count = 0usize;
    let mut indented_banner_count = 0usize;
    for chunk in styles.split("<alignment ").skip(1) {
        let tag = chunk.split('>').next().unwrap_or("");
        let has_wrap = tag.contains("wrapText=\"1\"");
        let has_indent = tag.contains("indent=\"1\"");
        if has_wrap {
            wrapped_count += 1;
            assert!(
                !has_indent,
                "wrapped alignment must not have indent=\"1\": <alignment {tag}>"
            );
        } else if has_indent {
            indented_banner_count += 1;
        }
    }
    assert!(
        wrapped_count > 0,
        "expected wrapped alignment tags in styles.xml"
    );
    assert!(
        indented_banner_count > 0,
        "expected banner/title alignment tags to keep indent=\"1\" in styles.xml"
    );
}

#[test]
fn official_4row_template_red_rich_text_headers() {
    static FIELDS: [FieldMeta; 7] = [
        FieldMeta {
            id: "fullname",
            api_path: "fullname",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Họ và tên*",
            label_en: "Full name",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        FieldMeta {
            id: "weight",
            api_path: "weight",
            section: FieldSection::RecordInfo,
            group: FieldGroup::Vitals,
            kind: FieldKind::Float,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Cân nặng (kg)*",
            label_en: "Weight",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("62.5"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "eyeDiseases",
            api_path: "eyeDiseases",
            section: FieldSection::RecordInfo,
            group: FieldGroup::OrganSystems,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: true,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Các bệnh về mắt (nếu có)",
            label_en: "Eye diseases",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Không"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "rbc",
            api_path: "rbc",
            section: FieldSection::RecordInfo,
            group: FieldGroup::LabAndImaging,
            kind: FieldKind::Float,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Hồng cầu (T/L)",
            label_en: "RBC",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("4.8"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "hbsAg",
            api_path: "hbsAg",
            section: FieldSection::RecordInfo,
            group: FieldGroup::LabAndImaging,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "HBsAg",
            label_en: "HBsAg",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Âm tính"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "obgynType",
            api_path: "obgynType",
            section: FieldSection::RecordInfo,
            group: FieldGroup::OrganSystems,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Phân loại sản phụ khoa",
            label_en: "OB/GYN grade",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("1"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "icdCode",
            api_path: "icdCode",
            section: FieldSection::RecordInfo,
            group: FieldGroup::Diagnosis,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Mã bệnh theo ICD-10",
            label_en: "ICD-10",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Z00"), ExampleVal::EMPTY],
        },
    ];

    static SECTIONS: [OfficialSectionSpan; 2] = [
        OfficialSectionSpan {
            title: "I. THÔNG TIN HÀNH CHÍNH",
            description: "Thông tin định danh.",
            start_col: 0,
            end_col: 1,
            merge_rows_1_2: true,
            banner_bg: 0x1F4E79,
            header_bg: 0xDEEBF7,
            hint_bg: 0xF4F8FC,
            border_color: 0x8FB4D9,
        },
        OfficialSectionSpan {
            title: "III. KHÁM LÂM SÀNG & CẬN LÂM SÀNG",
            description: "Khám chuyên khoa và xét nghiệm.",
            start_col: 2,
            end_col: 6,
            merge_rows_1_2: false,
            banner_bg: 0x0E7490,
            header_bg: 0xD9F0F5,
            hint_bg: 0xF2FAFC,
            border_color: 0x6DB9CC,
        },
    ];

    static SUB_GROUPS: [OfficialSubGroupSpan; 1] = [OfficialSubGroupSpan {
        title: "KHÁM SẢN PHỤ KHOA (đối với nữ)",
        start_col: 5,
        end_col: 6,
        merge_rows_2_3: false,
        bg: 0xA8DCE8,
        fg: 0x0B4F63,
        border_color: 0x6DB9CC,
        top_border_color: 0x0E7490,
    }];

    static COLUMNS: [OfficialColumnDef; 7] = [
        OfficialColumnDef {
            header: "Họ và tên*",
            hint: "Họ và tên (bắt buộc)",
            canonical_key: Some("Họ và tên*"),
            width: 24.0,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        OfficialColumnDef {
            header: "Cân nặng (kg)*",
            hint: "Số thập phân",
            canonical_key: Some("Cân nặng (kg)*"),
            width: 14.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("62.5"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Các bệnh về mắt (nếu có)",
            hint: "Để trống = Không",
            canonical_key: Some("Các bệnh về mắt (nếu có)"),
            width: 22.0,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("Không"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Hồng cầu (T/L)",
            hint: "Số thập phân",
            canonical_key: Some("Hồng cầu (T/L)"),
            width: 16.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("4.8"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "HBsAg",
            hint: "Âm/Dương",
            canonical_key: Some("HBsAg"),
            width: 14.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("Âm tính"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Phân loại",
            hint: "Nhập theo mã dưới:\n1-5",
            canonical_key: Some("KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại"),
            width: 14.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("1"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)",
            hint: "Mã ICD-10 (bắt buộc)",
            canonical_key: Some("Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)"),
            width: 24.0,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("Z00"), ExampleVal::EMPTY],
        },
    ];

    static LAYOUT: Official4RowLayout = Official4RowLayout {
        sheet_name: "Dữ liệu",
        freeze_rows: 4,
        freeze_cols: 1,
        data_row_count: 20,
        sections: &SECTIONS,
        sub_groups: &SUB_GROUPS,
        columns: &COLUMNS,
    };

    struct RedRichSchema;
    impl RecordSchema for RedRichSchema {
        fn module_id(&self) -> &'static str {
            "red-rich-test"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
        fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
            Some(&LAYOUT)
        }
    }

    let yaml = r#"
header_row: 1
identifier:
  column: "Họ và tên*"
columns:
  "Họ và tên*": { target: fullname, type: str, required: true }
  "Cân nặng (kg)*": { target: weight, type: float, required: true }
  "Các bệnh về mắt (nếu có)": { target: eyeDiseases, type: str }
  "Hồng cầu (T/L)": { target: rbc, type: float }
  "HBsAg": { target: hbsAg, type: str }
  "KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại": { target: obgynType, type: str }
  "Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)": { target: icdCode, type: str, required: true }
"#;

    let schema = RedRichSchema;
    let mapping = parse_mapping_for_schema(yaml, None, &schema, "red_rich").unwrap();

    let dir = tempdir().unwrap();
    let out_path = dir.path().join("red_rich_headers.xlsx");
    make_template_with_catalogs(
        &out_path,
        &mapping,
        &schema,
        None,
        TemplateOptions {
            mode: TemplateMode::Create,
            examples: true,
            protect: true,
            brand_label: None,
        },
    )
    .unwrap();

    let entries = read_xlsx_entries(&out_path);
    let shared_strings = String::from_utf8(entries["xl/sharedStrings.xml"].clone()).unwrap();
    let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();

    assert!(
        !shared_strings.contains("Calibri") && !shared_strings.contains("Times New Roman"),
        "sharedStrings.xml must not fall back to Calibri or Times New Roman: {shared_strings}"
    );
    assert!(
        shared_strings.contains("<si><t>HBsAg</t></si>"),
        "plain header HBsAg must stay a plain <t> shared string without <r>: {shared_strings}"
    );
    assert!(
        sheet1.contains("<mergeCell ref=\"F2:G2\"/>"),
        "merged sub-group span F2:G2 must remain intact in sheet1.xml: {sheet1}"
    );

    let si_entries: Vec<&str> = shared_strings
        .split("<si>")
        .skip(1)
        .map(|s| s.split("</si>").next().unwrap_or(""))
        .collect();

    let expected_rich: &[(&str, &str, &[&str], &[&str])] = &[
        (
            "KHÁM SẢN PHỤ KHOA (đối với nữ)",
            "FF0B4F63",
            &["KHÁM SẢN PHỤ KHOA "],
            &["(đối với nữ)"],
        ),
        ("Họ và tên*", "FF1F2937", &["Họ và tên"], &["*"]),
        ("Cân nặng (kg)*", "FF1F2937", &["Cân nặng "], &["(kg)*"]),
        ("Hồng cầu (T/L)", "FF1F2937", &["Hồng cầu "], &["(T/L)"]),
        (
            "Các bệnh về mắt (nếu có)",
            "FF1F2937",
            &["Các bệnh về mắt "],
            &["(nếu có)"],
        ),
        (
            "Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)",
            "FF1F2937",
            &["Mã bệnh theo ICD-10", "\n"],
            &["*", "(Ghi theo mã ICD-10)"],
        ),
    ];

    for &(label, base_rgb, base_tokens, red_tokens) in expected_rich {
        let si = si_entries
            .iter()
            .copied()
            .find(|entry| {
                let concatenated: String = entry
                    .split("<t")
                    .skip(1)
                    .map(|t_chunk| {
                        t_chunk
                            .split_once('>')
                            .map(|(_, rest)| rest.split("</t>").next().unwrap_or(""))
                            .unwrap_or("")
                    })
                    .collect();
                concatenated == label
            })
            .unwrap_or_else(|| {
                panic!("missing shared string entry for {label:?}: {shared_strings}")
            });

        assert!(
            si.contains("<r>"),
            "expected rich-text <r> runs for {label:?}: {si}"
        );

        let runs: Vec<&str> = si
            .split("<r>")
            .skip(1)
            .map(|r| r.split("</r>").next().unwrap_or(""))
            .collect();
        assert_eq!(
            runs.len(),
            base_tokens.len() + red_tokens.len(),
            "unexpected run count for {label:?}: {si}"
        );

        for run in &runs {
            assert!(
                run.contains("<b/>")
                    && run.contains("<sz val=\"11\"/>")
                    && run.contains("<rFont val=\"Arial\"/>"),
                "every rich run must carry Arial 11pt bold <rPr> for {label:?}: {run}"
            );
        }

        for tok in base_tokens {
            let expected_color = format!("rgb=\"{base_rgb}\"");
            let expected_text = format!(">{tok}</t>");
            assert!(
                runs.iter()
                    .any(|r| r.contains(&expected_color) && r.contains(&expected_text)),
                "missing base run {tok:?} with {expected_color} in {si}"
            );
        }
        for tok in red_tokens {
            let expected_text = format!(">{tok}</t>");
            assert!(
                runs.iter()
                    .any(|r| r.contains("rgb=\"FFFF0000\"") && r.contains(&expected_text)),
                "missing red run {tok:?} with FFFF0000 in {si}"
            );
        }
    }

    let rows = read_rows::<fn(Msg)>(&out_path, &mapping, None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].row_index, 5);
    assert_eq!(rows[0].cell_str("Họ và tên*"), Some("Nguyễn Văn An"));
    assert_eq!(rows[0].cell_str("Cân nặng (kg)*"), Some("62.5"));
    assert_eq!(rows[0].cell_str("Các bệnh về mắt (nếu có)"), Some("Không"));
    assert_eq!(rows[0].cell_str("Hồng cầu (T/L)"), Some("4.8"));
    assert_eq!(rows[0].cell_str("HBsAg"), Some("Âm tính"));
    assert_eq!(
        rows[0].cell_str("KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại"),
        Some("1")
    );
    assert_eq!(
        rows[0].cell_str("Mã bệnh theo ICD-10*\n(Ghi theo mã ICD-10)"),
        Some("Z00")
    );
    assert_eq!(rows[1].cell_str("Họ và tên*"), Some("Trần Thị Bình"));
}

#[test]
fn facility_code_extraction_and_mismatch_guard_cases() {
    let make_row = |values: BTreeMap<String, Value>, raw: IndexMap<String, CellValue>| RowResult {
        row_index: 5,
        raw,
        values,
        errors: Vec::new(),
        warnings: Vec::new(),
    };

    // 1. Blank cell / absent column -> None extracted, passes any account facility
    let blank_row = make_row(
        BTreeMap::new(),
        IndexMap::from([(
            OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
            CellValue::Empty,
        )]),
    );
    assert_eq!(
        extract_row_facility_code(&blank_row, Some("facilityCode")),
        None
    );
    assert_eq!(
        check_row_facility_mismatch(&blank_row, Some("27084"), Some("facilityCode")),
        None
    );

    let absent_row = make_row(BTreeMap::new(), IndexMap::new());
    assert_eq!(
        extract_row_facility_code(&absent_row, Some("facilityCode")),
        None
    );
    assert_eq!(
        check_row_facility_mismatch(&absent_row, Some("27084"), Some("facilityCode")),
        None
    );

    // 2. Matching string (whitespace-trimmed), integer, and `.0` float from Excel
    let str_match = make_row(
        BTreeMap::new(),
        IndexMap::from([(
            OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
            CellValue::String(" 27084 ".to_string()),
        )]),
    );
    assert_eq!(
        extract_row_facility_code(&str_match, None),
        Some("27084".to_string())
    );
    assert_eq!(
        check_row_facility_mismatch(&str_match, Some("27084"), None),
        None
    );

    let int_match = make_row(
        BTreeMap::new(),
        IndexMap::from([(
            OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
            CellValue::Int(27084),
        )]),
    );
    assert_eq!(
        extract_row_facility_code(&int_match, None),
        Some("27084".to_string())
    );
    assert_eq!(
        check_row_facility_mismatch(&int_match, Some("27084"), None),
        None
    );

    let float_match = make_row(
        BTreeMap::new(),
        IndexMap::from([(
            OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
            CellValue::Float(27084.0),
        )]),
    );
    assert_eq!(
        extract_row_facility_code(&float_match, None),
        Some("27084".to_string())
    );
    assert_eq!(
        check_row_facility_mismatch(&float_match, Some("27084"), None),
        None
    );

    // 3. Leading zeros preserved ("01001" matches "01001" and rejects "1001")
    let leading_zero = make_row(
        BTreeMap::new(),
        IndexMap::from([(
            OFFICIAL_FACILITY_COLUMN_HEADER.to_string(),
            CellValue::String("01001".to_string()),
        )]),
    );
    assert_eq!(
        check_row_facility_mismatch(&leading_zero, Some("01001"), None),
        None
    );
    let zero_mismatch = check_row_facility_mismatch(&leading_zero, Some("1001"), None).unwrap();
    assert_eq!(zero_mismatch.code, MessageCode::RowFacilityMismatch);
    assert_eq!(zero_mismatch.str_param("excel"), "01001");
    assert_eq!(zero_mismatch.str_param("account"), "1001");

    // 4. Header normalization (extra spaces in display header) + explicitly mapped facilityCode
    let spaced_header = make_row(
        BTreeMap::new(),
        IndexMap::from([(
            "Mã Cơ sở KCB  thực hiện khám*".to_string(),
            CellValue::String("99999".to_string()),
        )]),
    );
    assert_eq!(
        extract_row_facility_code(&spaced_header, Some("facilityCode")),
        Some("99999".to_string())
    );
    let mismatch =
        check_row_facility_mismatch(&spaced_header, Some("27084"), Some("facilityCode")).unwrap();
    assert_eq!(mismatch.code, MessageCode::RowFacilityMismatch);
    assert_eq!(mismatch.str_param("excel"), "99999");
    assert_eq!(mismatch.str_param("account"), "27084");

    // 5. Explicitly mapped facilityCode in row.values + None expected facility passes
    let mapped_row = make_row(
        BTreeMap::from([("facilityCode".to_string(), json!("88888"))]),
        IndexMap::new(),
    );
    assert_eq!(
        extract_row_facility_code(&mapped_row, Some("facilityCode")),
        Some("88888".to_string())
    );
    assert_eq!(
        check_row_facility_mismatch(&mapped_row, None, Some("facilityCode")),
        None
    );
    let mapped_mismatch =
        check_row_facility_mismatch(&mapped_row, Some("27084"), Some("facilityCode")).unwrap();
    assert_eq!(mapped_mismatch.code, MessageCode::RowFacilityMismatch);
    assert_eq!(mapped_mismatch.str_param("excel"), "88888");
    assert_eq!(mapped_mismatch.str_param("account"), "27084");

    // Multiple display aliases still use the first nonblank value in sheet order.
    let aliases = make_row(
        BTreeMap::new(),
        IndexMap::from([
            (
                "Mã Cơ sở KCB  thực hiện khám*".into(),
                CellValue::String("  ".into()),
            ),
            (
                "Ma\u{0303}\tCơ sở KCB thực hiện khám*".into(),
                CellValue::String(" 001 ".into()),
            ),
            (
                OFFICIAL_FACILITY_COLUMN_HEADER.into(),
                CellValue::String("002".into()),
            ),
        ]),
    );
    let mismatch = check_row_facility_mismatch(&aliases, Some("002"), None).unwrap();
    assert_eq!(mismatch.str_param("excel"), "001");
}

#[test]
fn official_4row_examples_honor_empty_without_field_meta_fallback() {
    static FIELDS: [FieldMeta; 3] = [
        FieldMeta {
            id: "fullname",
            api_path: "fullname",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Họ và tên*",
            label_en: "Full name",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        FieldMeta {
            id: "rightEyeGlasses",
            api_path: "rightEyeGlasses",
            section: FieldSection::PatientDetail,
            group: FieldGroup::Vitals,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Có kính - Mắt phải",
            label_en: "Right Eye (Glasses)",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("10/10"), ExampleVal::str("10/10")],
        },
        FieldMeta {
            id: "obgynType",
            api_path: "obgynType",
            section: FieldSection::RecordInfo,
            group: FieldGroup::OrganSystems,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Phân loại sản phụ khoa",
            label_en: "OB/GYN grade",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("1"), ExampleVal::str("1")],
        },
    ];

    static SECTIONS: [OfficialSectionSpan; 2] = [
        OfficialSectionSpan {
            title: "I. THÔNG TIN HÀNH CHÍNH",
            description: "Thông tin định danh.",
            start_col: 0,
            end_col: 0,
            merge_rows_1_2: true,
            banner_bg: 0x1F4E79,
            header_bg: 0xDEEBF7,
            hint_bg: 0xF4F8FC,
            border_color: 0x8FB4D9,
        },
        OfficialSectionSpan {
            title: "III. KHÁM LÂM SÀNG",
            description: "Khám chuyên khoa.",
            start_col: 1,
            end_col: 2,
            merge_rows_1_2: false,
            banner_bg: 0x0E7490,
            header_bg: 0xD9F0F5,
            hint_bg: 0xF2FAFC,
            border_color: 0x6DB9CC,
        },
    ];

    static SUB_GROUPS: [OfficialSubGroupSpan; 2] = [
        OfficialSubGroupSpan {
            title: "KHÁM MẮT",
            start_col: 1,
            end_col: 1,
            merge_rows_2_3: false,
            bg: 0xA8DCE8,
            fg: 0x0B4F63,
            border_color: 0x6DB9CC,
            top_border_color: 0x0E7490,
        },
        OfficialSubGroupSpan {
            title: "KHÁM SẢN PHỤ KHOA (đối với nữ)",
            start_col: 2,
            end_col: 2,
            merge_rows_2_3: false,
            bg: 0xA8DCE8,
            fg: 0x0B4F63,
            border_color: 0x6DB9CC,
            top_border_color: 0x0E7490,
        },
    ];

    static COLUMNS: [OfficialColumnDef; 3] = [
        OfficialColumnDef {
            header: "Họ và tên*",
            hint: "Họ và tên (bắt buộc)",
            canonical_key: Some("Họ và tên*"),
            width: 24.0,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [
                ExampleVal::str("Nguyễn Văn An"),
                ExampleVal::str("Trần Thị Bình"),
            ],
        },
        OfficialColumnDef {
            header: "Có kính - Mắt phải",
            hint: "Thị lực",
            canonical_key: Some("KHÁM MẮT > Có kính - Mắt phải"),
            width: 18.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Phân loại",
            hint: "1-5",
            canonical_key: Some("KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại"),
            width: 18.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::str("1")],
        },
    ];

    static LAYOUT: Official4RowLayout = Official4RowLayout {
        sheet_name: "Dữ liệu",
        freeze_rows: 4,
        freeze_cols: 1,
        data_row_count: 10,
        sections: &SECTIONS,
        sub_groups: &SUB_GROUPS,
        columns: &COLUMNS,
    };

    struct VerbatimExamplesSchema;
    impl RecordSchema for VerbatimExamplesSchema {
        fn module_id(&self) -> &'static str {
            "verbatim-examples"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
        fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
            Some(&LAYOUT)
        }
    }

    let yaml = r#"
header_row: 1
identifier:
  column: "Họ và tên*"
columns:
  "Họ và tên*": { target: fullname, type: str, required: true }
  "KHÁM MẮT > Có kính - Mắt phải": { target: rightEyeGlasses, type: str }
  "KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại": { target: obgynType, type: str }
"#;
    let schema = VerbatimExamplesSchema;
    let mapping = parse_mapping_for_schema(yaml, None, &schema, "verbatim").unwrap();
    let dir = tempdir().unwrap();
    let out_path = dir.path().join("verbatim_examples.xlsx");
    make_template_with_catalogs(
        &out_path,
        &mapping,
        &schema,
        None,
        TemplateOptions {
            mode: TemplateMode::Create,
            examples: true,
            protect: false,
            brand_label: None,
        },
    )
    .unwrap();

    let rows = read_rows::<fn(Msg)>(&out_path, &mapping, None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].cell_str("Họ và tên*"), Some("Nguyễn Văn An"));
    assert_eq!(rows[0].cell_str("KHÁM MẮT > Có kính - Mắt phải"), None);
    assert_eq!(
        rows[0].cell_str("KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại"),
        None
    );

    assert_eq!(rows[1].cell_str("Họ và tên*"), Some("Trần Thị Bình"));
    assert_eq!(rows[1].cell_str("KHÁM MẮT > Có kính - Mắt phải"), None);
    assert_eq!(
        rows[1].cell_str("KHÁM SẢN PHỤ KHOA (đối với nữ) > Phân loại"),
        Some("1")
    );
}

#[test]
fn circumference_validation_uses_decimal_range_and_finish_date_uses_dynamic_header() {
    static FIELDS: [FieldMeta; 5] = [
        FieldMeta {
            id: "fullname",
            api_path: "fullname",
            section: FieldSection::PatientDetail,
            group: FieldGroup::PatientId,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Họ và tên*",
            label_en: "Full name",
            hint_vi: "",
            range_label_vi: "",
            examples: [ExampleVal::str("Nguyễn Văn An"), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "chestCircumference",
            api_path: "chestCircumference",
            section: FieldSection::PatientDetail,
            group: FieldGroup::Vitals,
            kind: FieldKind::Float,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Vòng ngực (cm)",
            label_en: "Chest",
            hint_vi: "cm",
            range_label_vi: "",
            examples: [ExampleVal::float(86.5), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "waistCircumference",
            api_path: "waistCircumference",
            section: FieldSection::PatientDetail,
            group: FieldGroup::Vitals,
            kind: FieldKind::Float,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Vòng bụng (cm)",
            label_en: "Waist",
            hint_vi: "cm",
            range_label_vi: "",
            examples: [ExampleVal::float(74.5), ExampleVal::EMPTY],
        },
        FieldMeta {
            id: "examinationDate",
            api_path: "examinationDate",
            section: FieldSection::RecordInfo,
            group: FieldGroup::VisitInfo,
            kind: FieldKind::Date,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Ngày khám*",
            label_en: "Exam Date",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::datetime(2026, 6, 17, 7, 0, 0),
                ExampleVal::EMPTY,
            ],
        },
        FieldMeta {
            id: "finishExaminationDate",
            api_path: "finishExaminationDate",
            section: FieldSection::RecordInfo,
            group: FieldGroup::Diagnosis,
            kind: FieldKind::Date,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::RequiresDetailFetch,
            label_vi: "Ngày kết luận*",
            label_en: "Finish Date",
            hint_vi: "",
            range_label_vi: "",
            examples: [
                ExampleVal::datetime(2026, 6, 17, 17, 0, 0),
                ExampleVal::EMPTY,
            ],
        },
    ];

    static SECTIONS: [OfficialSectionSpan; 2] = [
        OfficialSectionSpan {
            title: "I. HÀNH CHÍNH",
            description: "Thông tin.",
            start_col: 0,
            end_col: 0,
            merge_rows_1_2: true,
            banner_bg: 0x1F4E79,
            header_bg: 0xDEEBF7,
            hint_bg: 0xF4F8FC,
            border_color: 0x8FB4D9,
        },
        OfficialSectionSpan {
            title: "II. THỂ LỰC & KẾT LUẬN",
            description: "Chỉ số và ngày.",
            start_col: 1,
            end_col: 4,
            merge_rows_1_2: true,
            banner_bg: 0x0E7490,
            header_bg: 0xD9F0F5,
            hint_bg: 0xF2FAFC,
            border_color: 0x6DB9CC,
        },
    ];

    static COLUMNS: [OfficialColumnDef; 5] = [
        OfficialColumnDef {
            header: "Họ và tên*",
            hint: "Họ tên",
            canonical_key: Some("Họ và tên*"),
            width: 24.0,
            align: OfficialCellAlign::LeftIndent,
            num_format: None,
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::str("Nguyễn Văn An"), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Vòng ngực (cm)",
            hint: "cm",
            canonical_key: Some("Vòng ngực (cm)"),
            width: 16.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::float(86.5), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Vòng bụng (cm)",
            hint: "cm",
            canonical_key: Some("Vòng bụng (cm)"),
            width: 16.0,
            align: OfficialCellAlign::Center,
            num_format: None,
            is_auto_seq: false,
            required: false,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::float(74.5), ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Ngày khám*",
            hint: "dd/mm/yyyy",
            canonical_key: Some("Ngày khám*"),
            width: 16.0,
            align: OfficialCellAlign::Center,
            num_format: Some("dd/mm/yyyy"),
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [
                ExampleVal::datetime(2026, 6, 17, 7, 0, 0),
                ExampleVal::EMPTY,
            ],
        },
        OfficialColumnDef {
            header: "Ngày kết luận*",
            hint: "dd/mm/yyyy",
            canonical_key: Some("Ngày kết luận*"),
            width: 18.0,
            align: OfficialCellAlign::Center,
            num_format: Some("dd/mm/yyyy"),
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [
                ExampleVal::datetime(2026, 6, 17, 17, 0, 0),
                ExampleVal::EMPTY,
            ],
        },
    ];

    static LAYOUT: Official4RowLayout = Official4RowLayout {
        sheet_name: "Dữ liệu",
        freeze_rows: 4,
        freeze_cols: 1,
        data_row_count: 10,
        sections: &SECTIONS,
        sub_groups: &[],
        columns: &COLUMNS,
    };

    struct ValidationTestSchema {
        with_official: bool,
    }
    impl RecordSchema for ValidationTestSchema {
        fn module_id(&self) -> &'static str {
            "validation-test"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
        fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
            self.with_official.then_some(&LAYOUT)
        }
    }

    let yaml = r#"
header_row: 1
identifier:
  column: "Họ và tên*"
columns:
  "Họ và tên*": { target: fullname, type: str, required: true }
  "Vòng ngực (cm)": { target: chestCircumference, type: float }
  "Vòng bụng (cm)": { target: waistCircumference, type: float }
  "Ngày khám*": { target: examinationDate, type: datetime, out_format: "%d/%m/%Y", required: true }
  "Ngày kết luận*": { target: finishExaminationDate, type: datetime, out_format: "%d/%m/%Y", required: true }
"#;

    let dir = tempdir().unwrap();

    // 1. Official 4-row template
    let official_schema = ValidationTestSchema {
        with_official: true,
    };
    let mapping = parse_mapping_for_schema(yaml, None, &official_schema, "val_off").unwrap();
    let official_path = dir.path().join("official_validations.xlsx");
    make_template_with_catalogs(
        &official_path,
        &mapping,
        &official_schema,
        None,
        TemplateOptions::default(),
    )
    .unwrap();
    let entries = read_xlsx_entries(&official_path);
    let sheet1 = String::from_utf8(entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    let validations: Vec<&str> = sheet1
        .split("<dataValidation ")
        .skip(1)
        .map(|s| s.split("</dataValidation>").next().unwrap_or(""))
        .collect();

    for sqref in ["B5:B14", "C5:C14"] {
        let dv = validations
            .iter()
            .find(|v| v.contains(sqref))
            .unwrap_or_else(|| panic!("missing dataValidation for {sqref}: {sheet1}"));
        assert!(
            dv.contains("type=\"decimal\""),
            "expected decimal validation for {sqref}: {dv}"
        );
        assert!(
            !dv.contains("type=\"whole\""),
            "must not use whole-number validation for {sqref}: {dv}"
        );
        assert!(
            dv.contains("<formula1>20</formula1>") && dv.contains("<formula2>250</formula2>"),
            "expected 20..250 bounds for {sqref}: {dv}"
        );
    }

    let finish_dv = validations
        .iter()
        .find(|v| v.contains("E5:E14"))
        .expect("missing finishExaminationDate dataValidation on E5:E14");
    assert!(
        finish_dv.contains("errorTitle=\"Ngày kết luận\""),
        "expected dynamic errorTitle without '*': {finish_dv}"
    );
    assert!(
        finish_dv.contains("error=\"Ngày kết luận phải bằng hoặc sau Ngày khám.\""),
        "expected dynamic error message: {finish_dv}"
    );
    assert!(
        !finish_dv.contains("Giờ kết thúc"),
        "must not hardcode 'Giờ kết thúc': {finish_dv}"
    );

    // 1b. Long multiline finishExaminationDate header trims '*' / newlines and truncates title <= 32 UTF-16 units
    static LONG_FINISH_COLS: [OfficialColumnDef; 2] = [
        OfficialColumnDef {
            header: "Ngày khám*",
            hint: "dd/mm/yyyy",
            canonical_key: Some("Ngày khám*"),
            width: 16.0,
            align: OfficialCellAlign::Center,
            num_format: Some("dd/mm/yyyy"),
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
        OfficialColumnDef {
            header: "Ngày kết luận khám sức khỏe định kỳ*\n(dd/mm/yyyy)",
            hint: "dd/mm/yyyy",
            canonical_key: Some("Ngày kết luận khám sức khỏe định kỳ*\n(dd/mm/yyyy)"),
            width: 24.0,
            align: OfficialCellAlign::Center,
            num_format: Some("dd/mm/yyyy"),
            is_auto_seq: false,
            required: true,
            dropdown: OfficialColumnDropdown::None,
            examples: [ExampleVal::EMPTY, ExampleVal::EMPTY],
        },
    ];
    static LONG_FINISH_SECTIONS: [OfficialSectionSpan; 1] = [OfficialSectionSpan {
        title: "I. KẾT LUẬN",
        description: "Ngày.",
        start_col: 0,
        end_col: 1,
        merge_rows_1_2: true,
        banner_bg: 0x0E7490,
        header_bg: 0xD9F0F5,
        hint_bg: 0xF2FAFC,
        border_color: 0x6DB9CC,
    }];
    static LONG_FINISH_LAYOUT: Official4RowLayout = Official4RowLayout {
        sheet_name: "Dữ liệu",
        freeze_rows: 4,
        freeze_cols: 0,
        data_row_count: 10,
        sections: &LONG_FINISH_SECTIONS,
        sub_groups: &[],
        columns: &LONG_FINISH_COLS,
    };
    struct LongFinishSchema;
    impl RecordSchema for LongFinishSchema {
        fn module_id(&self) -> &'static str {
            "long-finish"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
        fn official_4row_layout(&self) -> Option<&'static Official4RowLayout> {
            Some(&LONG_FINISH_LAYOUT)
        }
    }
    let long_yaml = r#"
header_row: 1
identifier:
  column: "Ngày khám*"
columns:
  "Ngày khám*": { target: examinationDate, type: datetime, out_format: "%d/%m/%Y", required: true }
  "Ngày kết luận khám sức khỏe định kỳ*\n(dd/mm/yyyy)": { target: finishExaminationDate, type: datetime, out_format: "%d/%m/%Y", required: true }
"#;
    let long_schema = LongFinishSchema;
    let long_mapping = parse_mapping_for_schema(long_yaml, None, &long_schema, "long_fin").unwrap();
    let long_path = dir.path().join("long_finish_validation.xlsx");
    make_template_with_catalogs(
        &long_path,
        &long_mapping,
        &long_schema,
        None,
        TemplateOptions::default(),
    )
    .unwrap();
    let long_entries = read_xlsx_entries(&long_path);
    let long_sheet1 = String::from_utf8(long_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    let long_dv = long_sheet1
        .split("<dataValidation ")
        .skip(1)
        .map(|s| s.split("</dataValidation>").next().unwrap_or(""))
        .find(|v| v.contains("B5:B14"))
        .expect("missing B5:B14 validation");
    let title_val = long_dv
        .split("errorTitle=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("missing errorTitle");
    assert!(
        title_val.encode_utf16().count() <= 32,
        "errorTitle exceeds 32 UTF-16 units: {title_val:?}"
    );
    assert!(
        !title_val.contains('*') && !title_val.contains('\n'),
        "errorTitle must strip '*' and newlines: {title_val:?}"
    );
    assert!(
        long_dv.contains("error=\"Ngày kết luận khám sức khỏe định kỳ (dd/mm/yyyy) phải bằng hoặc sau Ngày khám.\""),
        "expected cleaned dynamic error message: {long_dv}"
    );

    // 2. Legacy 3-row template also uses decimal validation for CIRC_TARGETS
    let legacy_schema = ValidationTestSchema {
        with_official: false,
    };
    let legacy_path = dir.path().join("legacy_validations.xlsx");
    make_template(
        &legacy_schema,
        &mapping,
        TemplateMode::Create,
        &legacy_path,
        false,
        false,
    )
    .unwrap();
    let legacy_entries = read_xlsx_entries(&legacy_path);
    let legacy_sheet1 =
        String::from_utf8(legacy_entries["xl/worksheets/sheet1.xml"].clone()).unwrap();
    let legacy_validations: Vec<&str> = legacy_sheet1
        .split("<dataValidation ")
        .skip(1)
        .map(|s| s.split("</dataValidation>").next().unwrap_or(""))
        .collect();
    for sqref in ["B4:B1003", "C4:C1003"] {
        let dv = legacy_validations
            .iter()
            .find(|v| v.contains(sqref))
            .unwrap_or_else(|| {
                panic!("missing legacy dataValidation for {sqref}: {legacy_sheet1}")
            });
        assert!(
            dv.contains("type=\"decimal\"")
                && dv.contains("<formula1>20</formula1>")
                && dv.contains("<formula2>250</formula2>"),
            "expected decimal 20..250 validation in legacy template for {sqref}: {dv}"
        );
    }
}

#[test]
fn reader_public_nfc_vietnamese_and_blank_leaf_subgroup_and_max_match_header_row() {
    // 1. Public `nfc_vietnamese` composes Vietnamese NFD sequences
    assert_eq!(
        nfc_vietnamese("Ba\u{0323}ch ca\u{0302}\u{0300}u"),
        "Bạch cầu"
    );

    let dir = tempdir().unwrap();

    // 2. Empty Row-3 leaf under a carried-over sub-group does not fabricate a duplicate header
    let carried_path = dir.path().join("carried_subgroup_blank_leaf.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        // Row 1 (idx 0): Sections
        ws.merge_range(0, 0, 1, 0, "I. HÀNH CHÍNH", &Default::default())
            .unwrap();
        ws.merge_range(0, 1, 0, 3, "III. KHÁM LÂM SÀNG", &Default::default())
            .unwrap();
        // Row 2 (idx 1): Sub-group spans cols 1..=2; col 3 is vertically merged Row 2..3
        ws.merge_range(1, 1, 1, 2, "KHÁM MẮT", &Default::default())
            .unwrap();
        ws.merge_range(1, 3, 2, 3, "Các xét nghiệm khác", &Default::default())
            .unwrap();
        // Row 3 (idx 2): Leaf headers — col 2 intentionally blank under "KHÁM MẮT"
        ws.write_string(2, 0, "Họ và tên*").unwrap();
        ws.write_string(2, 1, "Phân loại").unwrap();
        // col 2 left blank under carried-over "KHÁM MẮT"
        // col 3 covered by vertical merge ("Các xét nghiệm khác", non-empty sub_text)
        // Row 4 (idx 3): Data
        ws.write_string(3, 0, "Nguyễn Văn An").unwrap();
        ws.write_string(3, 1, "1").unwrap();
        ws.write_string(3, 3, "Âm tính").unwrap();
        wb.save(&carried_path).unwrap();
    }

    let mapping_yaml = r#"
header_row: 1
identifier:
  column: "Họ và tên*"
columns:
  "Họ và tên*": { target: fullname, type: str, required: true }
  "KHÁM MẮT > Phân loại": { target: eyeType, type: str }
  "Các xét nghiệm khác": { target: otherTests, type: str }
"#;
    let mapping = parse_mapping_str(mapping_yaml, "carried").unwrap();
    let mut warnings = Vec::new();
    let rows = read_rows(&carried_path, &mapping, Some(|m| warnings.push(m))).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cell_str("Họ và tên*"), Some("Nguyễn Văn An"));
    assert_eq!(rows[0].cell_str("KHÁM MẮT > Phân loại"), Some("1"));
    assert_eq!(rows[0].cell_str("Các xét nghiệm khác"), Some("Âm tính"));
    assert!(
        warnings.is_empty(),
        "blank leaf under carried-over sub-group must not fabricate an unmapped 'KHÁM MẮT' warning: {:?}",
        warnings.iter().map(render_en).collect::<Vec<_>>()
    );

    // 3. `resolve_header_row` without `has_id` picks candidate in [1,2,3,4] with MAX matched_cols
    let max_match_path = dir.path().join("no_id_max_match.xlsx");
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        ws.set_name("Dữ liệu").unwrap();
        // Row 2 (idx 1) has 2 incidental matches ("Nghề nghiệp", "Ghi chú")
        ws.write_string(1, 0, "Nghề nghiệp").unwrap();
        ws.write_string(1, 1, "Ghi chú").unwrap();
        // Row 4 (idx 3) has 4 real header matches (identifier column omitted)
        ws.write_string(3, 0, "Họ và tên*").unwrap();
        ws.write_string(3, 1, "Nghề nghiệp").unwrap();
        ws.write_string(3, 2, "Cân nặng").unwrap();
        ws.write_string(3, 3, "Chiều cao").unwrap();
        wb.save(&max_match_path).unwrap();
    }
    let no_id_yaml = r#"
header_row: 1
identifier:
  column: "Mã định danh"
columns:
  "Mã định danh": { target: medicalIdentifierCode, type: str, required: true }
  "Họ và tên*": { target: fullname, type: str }
  "Nghề nghiệp": { target: jobId, type: str }
  "Cân nặng": { target: weight, type: float }
  "Chiều cao": { target: height, type: float }
  "Ghi chú": { target: note, type: str }
"#;
    let no_id_mapping = parse_mapping_str(no_id_yaml, "no_id").unwrap();
    let mut cal_wb = open_workbook_auto(&max_match_path).unwrap();
    let range = cal_wb.worksheet_range("Dữ liệu").unwrap();
    assert_eq!(resolve_header_row(&range, &no_id_mapping), 4);
}

#[test]
fn failed_rows_summary_extracts_citizen_id_variants_with_normalization() {
    let dir = tempdir().unwrap();

    // 1. Canonical health-checkup header with NFD Vietnamese
    let nfd_header =
        "So\u{0302}\u{0301} CCCD/Ma\u{0303} đi\u{0323}nh danh co\u{0302}ng da\u{0302}n*";
    let raw1 = RawRow::from_strings(
        5,
        IndexMap::from([
            (nfd_header.to_string(), "001090012345".to_string()),
            ("Họ và tên*".to_string(), "Nguyễn Văn An".to_string()),
        ]),
    );

    // 2. Spaced variant without '*'
    let raw2 = RawRow::from_strings(
        6,
        IndexMap::from([
            (
                "Số  CCCD / Mã  định danh".to_string(),
                "001188054321".to_string(),
            ),
            ("Họ và tên*".to_string(), "Trần Thị Bình".to_string()),
        ]),
    );

    let failed = vec![
        FailedRowEntry {
            raw_row: &raw1,
            diagnostic: "Lỗi mẫu 1".to_string(),
        },
        FailedRowEntry {
            raw_row: &raw2,
            diagnostic: "Lỗi mẫu 2".to_string(),
        },
    ];

    let out = write_failed_rows_in_dir(dir.path(), &failed)
        .unwrap()
        .unwrap();
    let mut wb = open_workbook_auto(&out).unwrap();
    let summary = wb.worksheet_range("Tóm tắt lỗi").unwrap();
    let text: Vec<String> = summary
        .rows()
        .flat_map(|r| r.iter().map(|c| c.to_string()))
        .collect();
    assert!(
        text.iter().any(|s| s == "001090012345"),
        "expected normalized citizen ID 001090012345 in Tóm tắt lỗi: {text:?}"
    );
    assert!(
        text.iter().any(|s| s == "001188054321"),
        "expected normalized citizen ID 001188054321 in Tóm tắt lỗi: {text:?}"
    );
    assert!(
        !text.iter().any(|s| s.starts_with("Dòng gốc")),
        "must not fall back to generic row label when citizen ID header matches: {text:?}"
    );
}

#[test]
fn root_section_and_general_group_contracts_and_template() {
    assert_eq!(
        serde_json::to_value(FieldSection::Root).unwrap(),
        json!("root")
    );
    assert_eq!(
        serde_json::from_str::<FieldSection>("\"root\"").unwrap(),
        FieldSection::Root
    );
    assert_eq!(
        serde_json::to_value(FieldGroup::General).unwrap(),
        json!("general")
    );
    assert_eq!(
        serde_json::from_str::<FieldGroup>("\"general\"").unwrap(),
        FieldGroup::General
    );

    static ROOT_FIELDS: [FieldMeta; 2] = [
        FieldMeta {
            id: "root.rowKey",
            api_path: "rowKey",
            section: FieldSection::Root,
            group: FieldGroup::General,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Mã dòng",
            label_en: "Row Key",
            hint_vi: "Khóa duy nhất",
            range_label_vi: "",
            examples: [ExampleVal::str("ROW-001"), ExampleVal::str("ROW-002")],
        },
        FieldMeta {
            id: "root.note",
            api_path: "note",
            section: FieldSection::Root,
            group: FieldGroup::General,
            kind: FieldKind::String,
            default_value: FieldDefault::None,
            is_desc: false,
            is_money: false,
            soft_range: None,
            export_source: ExportSource::ListSummary,
            label_vi: "Ghi chú",
            label_en: "Note",
            hint_vi: "Nội dung ghi chú",
            range_label_vi: "",
            examples: [ExampleVal::str("Clean"), ExampleVal::str("Done")],
        },
    ];

    struct GeneralSchema;
    impl RecordSchema for GeneralSchema {
        fn module_id(&self) -> &'static str {
            "general-utility"
        }
        fn fields(&self) -> &'static [FieldMeta] {
            &ROOT_FIELDS
        }
        fn record_info_targets(&self) -> HashSet<&'static str> {
            record_info_targets_from_fields(&ROOT_FIELDS)
        }
        fn patient_detail_targets(&self) -> HashSet<&'static str> {
            patient_detail_targets_from_fields(&ROOT_FIELDS)
        }
        fn field_by_id(&self, id: &str) -> Option<&'static FieldMeta> {
            field_by_id_from_fields(&ROOT_FIELDS, id)
        }
        fn validate_payload(&self, payload: &Value) -> Result<(), NexaError> {
            validate_payload_against_schema(self, payload)
        }
    }

    let schema = GeneralSchema;
    let rec_targets = schema.record_info_targets();
    assert!(rec_targets.contains("rowKey"));
    assert!(rec_targets.contains("note"));
    assert!(schema.patient_detail_targets().is_empty());
    assert_eq!(
        schema.template_section_for("rowKey"),
        TemplateSection::AdminInfo
    );
    assert_eq!(
        schema.template_section_for("root.note"),
        TemplateSection::AdminInfo
    );

    let yaml = r#"
header_row: 1
identifier:
  column: "Mã dòng"
columns:
  "Mã dòng": { target: rowKey, type: str, required: true }
  "Ghi chú": { target: note, type: str }
defaults:
  medicalRecordInfo:
    note: "Mặc định"
  medicalPatientDetailInfo: {}
"#;
    let mapping = parse_mapping_for_schema(yaml, None, &schema, "general").unwrap();
    let dir = tempdir().unwrap();
    let tpl_path = dir.path().join("general_template.xlsx");
    make_template(
        &schema,
        &mapping,
        TemplateMode::Create,
        &tpl_path,
        true,
        false,
    )
    .unwrap();
    let rows = read_rows::<fn(Msg)>(&tpl_path, &mapping, None).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].cell_str("Mã dòng"), Some("ROW-001"));
    assert_eq!(rows[1].cell_str("Ghi chú"), Some("Done"));
}

#[test]
fn invalid_datetime_out_format_returns_err_in_mapping_and_coerce_without_panic() {
    let schema = TestRecordSchema;
    for bad_fmt in ["%Q", "%"] {
        let bad_yaml =
            TEST_BASE_MAPPING_YAML.replace("\"%d/%m/%Y %H:%M:%S\"", &format!("\"{bad_fmt}\""));
        let err = parse_mapping_for_schema(&bad_yaml, None, &schema, "bad-fmt").unwrap_err();
        assert!(
            matches!(err, NexaError::Config(ref msg) if msg.contains("out_format")),
            "expected Config error mentioning out_format for {bad_fmt:?}, got {err:?}"
        );

        let mut cfg =
            parse_mapping_for_schema(TEST_BASE_MAPPING_YAML, None, &schema, "valid").unwrap();
        cfg.columns.get_mut("Ngày khám").unwrap().out_format = bad_fmt.to_string();
        assert!(matches!(
            validate_mapping(&cfg, &schema).unwrap_err(),
            NexaError::Config(_)
        ));

        let spec = ColumnSpec {
            target: "examinationDate".to_string(),
            col_type: ColumnType::Datetime,
            required: true,
            out_format: bad_fmt.to_string(),
            default_time: None,
            options: Vec::new(),
            strict: None,
        };
        let cell = CellValue::String("17/06/2026".to_string());
        let coerce_err = coerce_one(&cell, &spec, None).unwrap_err();
        assert!(
            coerce_err.contains("out_format"),
            "expected out_format error from coerce_one, got {coerce_err}"
        );

        let mut raw = IndexMap::new();
        raw.insert(
            "Mã định danh".to_string(),
            CellValue::String("027148003240".to_string()),
        );
        raw.insert("Ngày khám".to_string(), cell);
        raw.insert(
            "Giờ kết thúc".to_string(),
            CellValue::String("17/06/2026 09:00:00".to_string()),
        );
        let row = RawRow::new(2, raw.keys().cloned().collect(), raw);
        let res = coerce_row(&row, &cfg, &schema);
        assert!(!res.ok());
        assert!(
            res.errors
                .iter()
                .any(|e| e.code == MessageCode::CoerceCannotParse)
        );
    }
}

#[test]
fn failed_rows_xlsx_writes_pre_1900_datetime_as_text_without_error() {
    let dir = tempdir().unwrap();
    let headers = vec!["Mã định danh".to_string(), "Ngày sinh".to_string()];

    let pre_1900 = NaiveDateTime::new(
        NaiveDate::from_ymd_opt(1899, 12, 31).unwrap(),
        NaiveTime::from_hms_opt(8, 30, 0).unwrap(),
    );
    let very_old = NaiveDateTime::new(
        NaiveDate::from_ymd_opt(1850, 5, 20).unwrap(),
        NaiveTime::from_hms_opt(0, 0, 0).unwrap(),
    );

    let mut r1 = IndexMap::new();
    r1.insert("Mã định danh".into(), CellValue::String("001".into()));
    r1.insert("Ngày sinh".into(), CellValue::DateTime(pre_1900));
    let raw1 = RawRow::new(2, headers.clone(), r1);

    let mut r2 = IndexMap::new();
    r2.insert("Mã định danh".into(), CellValue::String("002".into()));
    r2.insert("Ngày sinh".into(), CellValue::DateTime(very_old));
    let raw2 = RawRow::new(3, headers, r2);

    let failed = vec![
        FailedRowEntry {
            raw_row: &raw1,
            diagnostic: "Ngày sinh trước 1900".to_string(),
        },
        FailedRowEntry {
            raw_row: &raw2,
            diagnostic: "Ngày sinh năm 1850".to_string(),
        },
    ];

    let out = write_failed_rows_in_dir(dir.path(), &failed)
        .unwrap()
        .expect("failed_rows.xlsx should be written");

    let mut wb = open_workbook_auto(&out).unwrap();
    let range = wb.worksheet_range("Dữ liệu").unwrap();
    let rows: Vec<Vec<Data>> = range.rows().map(|r| r.to_vec()).collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1][1], Data::String("1899-12-31 08:30:00".to_string()));
    assert_eq!(rows[2][1], Data::String("1850-05-20 00:00:00".to_string()));
}

#[test]
fn csv_sinks_neutralize_formula_prefixes_while_keeping_negative_numbers() {
    use std::borrow::Cow;

    // Direct helper coverage: dangerous formula prefixes get leading `'`.
    for (input, expected) in [
        ("=CMD()", "'=CMD()"),
        ("+1", "'+1"),
        ("@SUM(A1:A2)", "'@SUM(A1:A2)"),
        ("\t=1+1", "'\t=1+1"),
        ("\r=1+1", "'\r=1+1"),
        ("-1+1", "'-1+1"),
        ("-1+cmd|' /C calc'!A0", "'-1+cmd|' /C calc'!A0"),
        ("-inf", "'-inf"),
        ("-NaN", "'-NaN"),
        ("---", "'---"),
    ] {
        let escaped = escape_csv_formula(input);
        assert!(
            matches!(escaped, Cow::Owned(_)),
            "expected owned for {input:?}"
        );
        assert_eq!(escaped.as_ref(), expected);
    }

    // Plain negative finite numbers and normal values stay untouched (borrowed).
    for safe in [
        "",
        "-42.5",
        "-42",
        "-0.001",
        "0",
        "027148003240",
        "Bình thường",
    ] {
        let escaped = escape_csv_formula(safe);
        assert!(
            matches!(escaped, Cow::Borrowed(_)),
            "expected borrowed for {safe:?}"
        );
        assert_eq!(escaped.as_ref(), safe);
    }

    // End-to-end ExportWriter CSV mode coverage.
    let dir = tempdir().unwrap();
    let csv_path = dir.path().join("formula_guard.csv");
    let fields = vec![TEST_FIELDS[0], TEST_FIELDS[4], TEST_FIELDS[9]];
    let mut writer =
        ExportWriter::create(&csv_path, ExportFormat::Csv, fields, Language::En).unwrap();

    let make_row = |id: &str, desc: &str, temp: Value| {
        let mut row = BTreeMap::new();
        row.insert("medicalIdentifierCode".to_string(), json!(id));
        row.insert("heartDesc".to_string(), json!(desc));
        row.insert("temperature".to_string(), temp);
        row
    };

    writer
        .write_row(&make_row("=CMD()", "+1", json!(-42.5)))
        .unwrap();
    writer
        .write_row(&make_row("@SUM(1,2)", "-1+1", json!(-42)))
        .unwrap();
    writer
        .write_row(&make_row("\t=2+2", "\r=3+3", json!("-inf")))
        .unwrap();
    writer
        .write_row(&make_row("-NaN", "---", json!("normal")))
        .unwrap();
    writer.finish().unwrap();

    let csv_bytes = fs::read(&csv_path).unwrap();
    assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));
    let mut rdr = csv::Reader::from_reader(&csv_bytes[3..]);
    let records: Vec<Vec<String>> = rdr
        .records()
        .map(|r| r.unwrap().iter().map(str::to_string).collect())
        .collect();

    assert_eq!(
        records,
        vec![
            vec!["'=CMD()", "'+1", "-42.5"],
            vec!["'@SUM(1,2)", "'-1+1", "-42"],
            vec!["'\t=2+2", "'\r=3+3", "'-inf"],
            vec!["'-NaN", "'---", "normal"],
        ]
    );
}
